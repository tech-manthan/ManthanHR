// A small client for the ManthanHR server API (/api/v1).
// The web build talks to the server that serves it. The desktop and mobile
// builds ask for the server address once and keep it on the device.

const TOKEN_KEY = 'manthanhr.token';
const SERVER_KEY = 'manthanhr.server';

export class ApiError extends Error {
  status: number;
  code: string;
  constructor(status: number, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

export function isAppShell(): boolean {
  // Tauri (desktop and mobile) pages are not served by the ManthanHR server.
  const w = window as any;
  return !!(w.__TAURI_INTERNALS__ || w.__TAURI__) || location.protocol === 'tauri:' || location.hostname === 'tauri.localhost';
}

export function serverAddress(): string {
  const saved = localStorage.getItem(SERVER_KEY);
  if (saved) return saved.replace(/\/+$/, '');
  const env = (import.meta as any).env?.VITE_API_URL as string | undefined;
  return (env || '').replace(/\/+$/, '');
}

export function setServerAddress(url: string) {
  const u = url.trim().replace(/\/+$/, '');
  if (u) localStorage.setItem(SERVER_KEY, u);
  else localStorage.removeItem(SERVER_KEY);
}

export function needsServerAddress(): boolean {
  return isAppShell() && !serverAddress();
}

export const token = {
  get: () => localStorage.getItem(TOKEN_KEY) || sessionStorage.getItem(TOKEN_KEY),
  set: (t: string, remember = true) => {
    token.clear();
    (remember ? localStorage : sessionStorage).setItem(TOKEN_KEY, t);
  },
  clear: () => {
    localStorage.removeItem(TOKEN_KEY);
    sessionStorage.removeItem(TOKEN_KEY);
  },
};

let onUnauthorized: (() => void) | null = null;
export function setUnauthorizedHandler(fn: () => void) {
  onUnauthorized = fn;
}

export function apiUrl(path: string): string {
  return `${serverAddress()}/api/v1${path}`;
}

type Body = Record<string, unknown> | unknown[] | FormData | undefined;

export async function request<T = any>(method: string, path: string, body?: Body, opts: { auth?: boolean; bearer?: string } = {}): Promise<T> {
  const headers: Record<string, string> = {};
  // An agency portal session carries its own token and never the company one.
  const t = opts.bearer ?? token.get();
  if (t && (opts.auth !== false || opts.bearer)) headers.Authorization = `Bearer ${t}`;
  let payload: BodyInit | undefined;
  if (body instanceof FormData) payload = body;
  else if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    payload = JSON.stringify(body);
  }
  let res: Response;
  try {
    res = await fetch(apiUrl(path), { method, headers, body: payload });
  } catch {
    throw new ApiError(0, 'network', "Can't reach the ManthanHR server. Check your connection or the server address.");
  }
  const text = await res.text();
  let data: any = null;
  if (text) {
    try { data = JSON.parse(text); } catch { data = text; }
  }
  if (!res.ok) {
    if (res.status === 401 && opts.auth !== false && !opts.bearer && t) onUnauthorized?.();
    const msg = (data && typeof data === 'object' && data.error) || `The server answered ${res.status}.`;
    throw new ApiError(res.status, (data && data.code) || 'error', msg);
  }
  return data as T;
}

export const api = {
  get: <T = any>(p: string) => request<T>('GET', p),
  post: <T = any>(p: string, b?: Body) => request<T>('POST', p, b ?? {}),
  put: <T = any>(p: string, b?: Body) => request<T>('PUT', p, b ?? {}),
  patch: <T = any>(p: string, b?: Body) => request<T>('PATCH', p, b ?? {}),
  del: <T = any>(p: string) => request<T>('DELETE', p),
  publicGet: <T = any>(p: string) => request<T>('GET', p, undefined, { auth: false }),
  publicPost: <T = any>(p: string, b?: Body) => request<T>('POST', p, b ?? {}, { auth: false }),
};

export function qs(params: Record<string, string | number | boolean | undefined | null>): string {
  const u = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null && v !== '') u.set(k, String(v));
  const s = u.toString();
  return s ? `?${s}` : '';
}

/** Download a file that needs the sign-in token, such as an export or a resume. */
export async function download(path: string, fallbackName: string) {
  const t = token.get();
  const res = await fetch(apiUrl(path), { headers: t ? { Authorization: `Bearer ${t}` } : {} });
  if (!res.ok) {
    let msg = `The server answered ${res.status}.`;
    try { msg = (await res.json()).error || msg; } catch { /* not json */ }
    throw new ApiError(res.status, 'error', msg);
  }
  const cd = res.headers.get('Content-Disposition') || '';
  const m = /filename\*?=(?:UTF-8'')?"?([^";]+)"?/i.exec(cd);
  const name = m ? decodeURIComponent(m[1]) : fallbackName;
  const blob = await res.blob();
  if (isAppShell() && tauriInvoke()) {
    // The desktop app saves through its own dialog; its window can't follow download links.
    const bytes = Array.from(new Uint8Array(await blob.arrayBuffer()));
    await tauriInvoke()!('save_file', { name, bytes });
    return;
  }
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(a.href), 4000);
}

type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
function tauriInvoke(): Invoke | null {
  const w = window as any;
  return w.__TAURI_INTERNALS__?.invoke || w.__TAURI__?.core?.invoke || null;
}

/** In the desktop app, open outside links (profiles, email, WhatsApp) in the
 * person's own browser or mail app instead of inside the app window. */
export function routeOutsideLinks() {
  const invoke = tauriInvoke();
  if (!invoke) return;
  document.addEventListener('click', (e) => {
    const a = (e.target as HTMLElement | null)?.closest?.('a[href]') as HTMLAnchorElement | null;
    if (!a) return;
    const href = a.href;
    const outside = href.startsWith('mailto:') || ((href.startsWith('http://') || href.startsWith('https://')) && new URL(href).origin !== location.origin);
    if (!outside) return;
    e.preventDefault();
    invoke('open_link', { url: href }).catch(() => {});
  }, true);
}
