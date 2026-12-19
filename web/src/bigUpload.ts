// Large files go up in 8 MB pieces. Each piece goes straight to storage
// (S3-style) or to the server (local disk), is retried if the connection
// drops, and an interrupted upload picks up where it stopped, even after the
// app is closed and opened again.

import { ApiError, api, serverAddress, token } from './api';

export interface PieceLink { number: number; size: number; url: string; send_token: boolean }
export interface UploadState {
  id: string; status: string; parts: number; part_size: number; size: number;
  received: number[]; report?: any; error?: string | null;
}
export interface Progress { sent: number; total: number; stage: 'sending' | 'reading' | 'done' }

export interface Options {
  onProgress?: (p: Progress) => void;
  /** For tests. */
  fetchImpl?: typeof fetch;
  sleep?: (ms: number) => Promise<void>;
  parallel?: number;
  pollEveryMs?: number;
}

/** Files above this size, and every ZIP, go up in pieces. */
export const PIECES_FROM = 8 * 1024 * 1024;
export const needsPieces = (f: { name: string; size: number }) => f.size > PIECES_FROM || /\.zip$/i.test(f.name);

/** What the file is for: resumes for a job, or an interview's recording. */
export type Target = string | { job_id: string } | { interview_id: string };
const targetBody = (t: Target) => (typeof t === 'string' ? { job_id: t } : t);
const targetId = (t: Target) => { const b = targetBody(t) as Record<string, string>; return b.job_id || b.interview_id; };

const memoryKey = (t: Target, f: File) => `mhr.upload.${targetId(t)}.${f.name}.${f.size}.${f.lastModified}`;

function remembered(key: string): string | null {
  try { return localStorage.getItem(key); } catch { return null; }
}
function remember(key: string, id: string | null) {
  try { if (id) localStorage.setItem(key, id); else localStorage.removeItem(key); } catch { /* private mode */ }
}

export async function uploadInPieces(target: Target, file: File, opts: Options = {}): Promise<UploadState & { recording_id?: string }> {
  const doFetch = opts.fetchImpl || fetch.bind(globalThis);
  const sleep = opts.sleep || ((ms: number) => new Promise((r) => setTimeout(r, ms)));
  const parallel = opts.parallel || 3;
  const key = memoryKey(target, file);

  // Pick up an unfinished upload of the same file, if there is one.
  let up: UploadState | null = null;
  const old = remembered(key);
  if (old) {
    try {
      const s = await api.get<UploadState>(`/uploads/${old}`);
      if (s.status === 'receiving') up = s;
    } catch { /* gone or not ours: start again */ }
  }
  if (!up) {
    up = await api.post<UploadState>('/uploads', { ...targetBody(target), filename: file.name, size: file.size });
    remember(key, up.id);
  }
  const u = up;
  const done = new Set(u.received || []);
  let sent = [...done].reduce((n, p) => n + Math.min(u.part_size, u.size - (p - 1) * u.part_size), 0);
  opts.onProgress?.({ sent, total: u.size, stage: 'sending' });

  const todo = Array.from({ length: u.parts }, (_, i) => i + 1).filter((n) => !done.has(n));
  const links = new Map<number, PieceLink>();
  const fetchLinks = async (nums: number[]) => {
    for (let i = 0; i < nums.length; i += 50) {
      const r = await api.post<{ parts: PieceLink[] }>(`/uploads/${u.id}/links`, { parts: nums.slice(i, i + 50) });
      r.parts.forEach((l) => links.set(l.number, l));
    }
  };
  await fetchLinks(todo.slice(0, 50));

  const sendOne = async (n: number) => {
    for (let attempt = 0; ; attempt++) {
      if (!links.has(n)) {
        // Ask for this piece's link and the next ones together.
        const at = todo.indexOf(n);
        await fetchLinks(todo.slice(at, at + 50).filter((m) => m === n || !links.has(m)));
      }
      const link = links.get(n)!;
      const start = (n - 1) * u.part_size;
      const blob = file.slice(start, start + link.size);
      const url = link.url.startsWith('/') ? `${serverAddress()}${link.url}` : link.url;
      const headers: Record<string, string> = {};
      // A storage link carries its own permission; the sign-in only goes to our server.
      if (link.send_token) { const t = token.get(); if (t) headers.Authorization = `Bearer ${t}`; }
      let ok = false;
      let status = 0;
      try {
        const res = await doFetch(url, { method: 'PUT', body: blob, headers });
        ok = res.ok; status = res.status;
      } catch { /* network drop: try again */ }
      if (ok) {
        sent += link.size;
        opts.onProgress?.({ sent, total: u.size, stage: 'sending' });
        return;
      }
      if (status === 401) throw new ApiError(401, 'unauthorized', 'Your sign-in ended. Sign in again and drop the file once more; it will carry on where it stopped.');
      // An expired or refused storage link: ask for a fresh one.
      if (status === 403 || status === 400) links.delete(n);
      if (attempt >= 5) throw new ApiError(status, 'upload_failed', `Piece ${n} of ${file.name} wouldn't go through. Check your connection and try again; it will carry on where it stopped.`);
      await sleep(Math.min(16000, 500 * 2 ** attempt));
    }
  };

  // A few pieces at a time.
  let next = 0;
  const lane = async () => {
    while (next < todo.length) {
      const n = todo[next++];
      await sendOne(n);
    }
  };
  await Promise.all(Array.from({ length: Math.min(parallel, todo.length || 1) }, lane));

  let s = await api.post<UploadState & { recording_id?: string }>(`/uploads/${u.id}/complete`);
  remember(key, null);
  opts.onProgress?.({ sent: u.size, total: u.size, stage: 'reading' });
  // The server reads it in the background; wait for the result.
  const every = opts.pollEveryMs ?? 2000;
  for (let i = 0; i < 1800 && (s.status === 'queued' || s.status === 'reading'); i++) {
    await sleep(every);
    s = { ...s, ...(await api.get<UploadState>(`/uploads/${u.id}`)) };
  }
  opts.onProgress?.({ sent: u.size, total: u.size, stage: 'done' });
  if (s.status === 'failed') throw new ApiError(0, 'upload_failed', s.error || `${file.name} couldn't be read.`);
  return s;
}
