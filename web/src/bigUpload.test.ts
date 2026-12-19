import { beforeEach, describe, expect, it, vi } from 'vitest';
import { token } from './api';
import { uploadInPieces } from './bigUpload';

// A stand-in server: answers the /uploads calls and records each piece sent.
function fakeServer(opts: { direct: boolean; failFirstTry?: number; received?: number[] }) {
  const part = 8;
  const state: any = { id: 'u1', status: 'receiving', parts: 3, part_size: part, size: 20, received: opts.received || [] };
  const pieces: { url: string; auth?: string; size: number }[] = [];
  let failed = false;
  const f = vi.fn(async (input: any, init: any = {}) => {
    const url = String(input);
    const method = init.method || 'GET';
    const json = (b: any, status = 200) => new Response(JSON.stringify(b), { status });
    if (url.endsWith('/api/v1/uploads') && method === 'POST') return json(state);
    if (url.endsWith('/api/v1/uploads/u1') && method === 'GET') return json(state);
    if (url.endsWith('/links')) {
      const nums: number[] = JSON.parse(init.body).parts;
      return json({ parts: nums.map((n) => ({ number: n, size: n < 3 ? part : 4,
        url: opts.direct ? `https://storage.example.com/b/k?partNumber=${n}&X-Amz-Signature=x` : `/api/v1/uploads/u1/parts/${n}`,
        send_token: !opts.direct })) });
    }
    if (method === 'PUT') {
      const n = Number(url.match(/partNumber=(\d+)|parts\/(\d+)/)!.slice(1).find(Boolean));
      if (opts.failFirstTry === n && !failed) { failed = true; throw new TypeError('network down'); }
      pieces.push({ url, auth: init.headers?.Authorization, size: (init.body as Blob).size });
      state.received.push(n);
      return new Response('', { status: 200 });
    }
    if (url.endsWith('/complete')) { state.status = 'queued'; return json(state); }
    return json({ error: 'unexpected ' + method + ' ' + url }, 500);
  });
  return { f, pieces, state };
}

const file = () => new File([new Uint8Array(20)], 'batch.zip', { lastModified: 1 });

describe('uploadInPieces', () => {
  beforeEach(() => { localStorage.clear(); token.set('hrs_test'); });

  it('sends every piece to storage without the sign-in, then waits for the reading', async () => {
    const s = fakeServer({ direct: true });
    vi.stubGlobal('fetch', s.f);
    let polls = 0;
    const origGet = s.f.getMockImplementation()!;
    s.f.mockImplementation(async (u: any, i: any) => {
      if (String(u).endsWith('/uploads/u1') && (!i || !i.method || i.method === 'GET') && s.state.status !== 'receiving') {
        polls++; if (polls > 1) { s.state.status = 'done'; s.state.report = { added: 3 }; }
      }
      return origGet(u, i);
    });
    const r = await uploadInPieces('job1', file(), { fetchImpl: s.f as any, sleep: async () => {}, pollEveryMs: 0 });
    expect(r.status).toBe('done');
    expect(s.pieces.map((p) => p.size).sort()).toEqual([4, 8, 8]);
    expect(s.pieces.every((p) => p.url.startsWith('https://storage.example.com') && !p.auth)).toBe(true);
  });

  it('sends the sign-in only to its own server, and retries a dropped piece', async () => {
    const s = fakeServer({ direct: false, failFirstTry: 2 });
    vi.stubGlobal('fetch', s.f);
    s.state.status = 'receiving';
    const done = uploadInPieces('job1', file(), { fetchImpl: s.f as any, sleep: async () => {}, pollEveryMs: 0 });
    await expect(done).resolves.toBeTruthy();
    expect(s.pieces).toHaveLength(3);
    expect(s.pieces.every((p) => p.auth === 'Bearer hrs_test')).toBe(true);
  });

  it('picks up where it stopped', async () => {
    const s = fakeServer({ direct: true, received: [1, 2] });
    vi.stubGlobal('fetch', s.f);
    localStorage.setItem('mhr.upload.job1.batch.zip.20.1', 'u1');
    await uploadInPieces('job1', file(), { fetchImpl: s.f as any, sleep: async () => {}, pollEveryMs: 0 });
    expect(s.pieces).toHaveLength(1);
    expect(s.pieces[0].url).toContain('partNumber=3');
  });
});
