// Renders every screen against a real ManthanHR server and fails on any error
// message a screen shows. Runs only when E2E_URL is set, for example:
//   E2E_URL=http://127.0.0.1:18080 npx vitest run src/e2e.test.tsx
import { createRoot, Root } from 'react-dom/client';
import { act } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeAll, describe, expect, it } from 'vitest';
import App from './App';
import { SessionProvider } from './session';
import { ToastProvider } from './components/ui';

const env: Record<string, string | undefined> = (globalThis as any).process?.env ?? {};
const URL = env.E2E_URL;
const run = URL ? describe : describe.skip;
(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;

async function call(method: string, path: string, tok?: string, body?: unknown) {
  const isForm = body instanceof FormData;
  if (env.E2E_DEBUG) console.log('->', method, path);
  const r = await fetch(`${URL}/api/v1${path}`, {
    method,
    headers: { ...(tok ? { Authorization: `Bearer ${tok}` } : {}), ...(body && !isForm ? { 'Content-Type': 'application/json' } : {}) },
    body: body ? (isForm ? body : JSON.stringify(body)) : undefined,
  });
  const text = await r.text();
  if (env.E2E_DEBUG) console.log(method, path, r.status);
  if (!r.ok) throw new Error(`${method} ${path} -> ${r.status} ${text}`);
  return text ? JSON.parse(text) : null;
}

const seed: Record<string, string> = {};
let root: Root | null = null;
let host: HTMLDivElement | null = null;

async function show(path: string, want?: RegExp) {
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root!.render(
      <MemoryRouter initialEntries={[path]}>
        <SessionProvider><ToastProvider><App /></ToastProvider></SessionProvider>
      </MemoryRouter>,
    );
  });
  // Wait for data to load: no spinner text left, or 6 seconds.
  for (let i = 0; i < 60; i++) {
    await act(async () => { await new Promise((r) => setTimeout(r, 100)); });
    const t = host.textContent || '';
    if (t.length > 40 && !/Loading|Opening ManthanHR/.test(t) && (!want || want.test(t))) break;
  }
  return host;
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = null; host = null;
});

run('every screen against a real server', () => {
  beforeAll(async () => {
    const email = `e2e-${Date.now()}@example.com`;
    const s = await call('POST', '/auth/signup', undefined, { company: 'Acme Test', name: 'Riya Owner', email, password: 'correct-horse-battery' });
    seed.token = s.token; seed.slug = s.slug;
    await call('PATCH', '/org', s.token, { setup_complete: true, about: 'We build things.' });
    const job = await call('POST', '/jobs', s.token, {
      title: 'Backend Engineer', description: 'We need a Rust backend engineer with PostgreSQL and Docker. 3+ years.',
      required_skills: ['rust', 'postgresql'], nice_skills: ['docker'], min_years: 3, location: 'Pune', remote: true, status: 'open', on_careers_page: true,
    });
    seed.job = job.id;
    // jsdom's FormData can't go through Node's fetch, so build the upload by hand.
    const b = 'e2eboundary';
    const resume = 'Asha Rao\nasha.rao@example.com\n+91 98765 43210\nPune\n5 years of experience with Rust, PostgreSQL and Docker.';
    const body = `--${b}\r\nContent-Disposition: form-data; name="files"; filename="asha.txt"\r\nContent-Type: text/plain\r\n\r\n${resume}\r\n--${b}--\r\n`;
    const up = await fetch(`${URL}/api/v1/jobs/${job.id}/upload`, { method: 'POST', headers: { Authorization: `Bearer ${s.token}`, 'Content-Type': `multipart/form-data; boundary=${b}` }, body });
    expect(up.ok, await up.clone().text()).toBe(true);
    const apps = await call('GET', `/jobs/${job.id}/applications`, s.token);
    seed.app = apps[0].application_id; seed.cand = apps[0].candidate_id;
    const iv = await call('POST', '/interviews', s.token, { application_id: seed.app, title: 'First chat', starts_at: new Date(Date.now() + 86400000).toISOString(), duration_min: 30, mode: 'phone' });
    seed.iv = iv.id ?? iv.interview?.id;
    const guest = (iv.invites || []).find((x: any) => x.role === 'candidate') || iv.invites?.[0];
    seed.guest = guest ? String(guest.link).split('/interview/')[1] : '';
    localStorage.setItem('manthanhr.server', URL!);
    localStorage.setItem('manthanhr.token', s.token);
    for (const f of ['agency.portal', 'outreach.whatsapp', 'jobs.multiposting', 'offers.letters', 'referrals.program']) await call('PUT', `/flags/${f}`, s.token, { value: true });
    await call('POST', '/offer-templates', s.token, { name: 'Standard', body: 'Dear {{candidate_name}}, we offer you {{job_title}} at Rs {{ctc}}.' });
    const off = await call('POST', `/applications/${seed.app}/offers`, s.token, { letter: 'Dear {{candidate_name}}, welcome aboard.' });
    await call('PUT', '/flags/approvals.offers', s.token, { value: false });
    const sent = await call('POST', `/offers/${off.id}/send`, s.token);
    seed.offerToken = String(sent.link).split('#')[1];
    await call('PUT', '/flags/integrations.hris', s.token, { value: true });
    for (const f of ['candidates.self_service', 'interviews.self_booking', 'assessments.tests', 'checks.references', 'checks.background']) await call('PUT', `/flags/${f}`, s.token, { value: true });
    seed.meToken = String((await call('POST', `/candidates/${seed.cand}/self-service-link`, s.token)).link).split('#')[1];
    const when = new Date(Date.now() + 3 * 86400000).toISOString();
    seed.bookToken = String((await call('POST', `/applications/${seed.app}/booking`, s.token, { slots: [when], mode: 'phone', duration_min: 30 })).link).split('#')[1];
    const test = await call('POST', '/assessments', s.token, { name: 'Backend basics', questions: [{ id: 'q1', kind: 'choice', text: 'Which is a database?', options: ['PostgreSQL', 'React'], answer: [0], points: 1 }] });
    seed.testToken = String((await call('POST', `/applications/${seed.app}/assessments`, s.token, { assessment_id: test.id })).link).split('#')[1];
    seed.refToken = String((await call('POST', `/applications/${seed.app}/references`, s.token, { referee_name: 'Mona Shah', candidate_agreed: true })).link).split('#')[1];
    await call('POST', '/public/me/request', undefined, { token: seed.meToken, kind: 'export' });
    const ag = await call('POST', '/agencies', s.token, { name: 'TalentBridge' });
    await call('PUT', `/agencies/${ag.id}/jobs`, s.token, { job_ids: [job.id] });
    const inv = await call('POST', `/agencies/${ag.id}/users`, s.token, { email: `tara-${Date.now()}@agency.example`, name: 'Tara' });
    const j = await call('POST', '/agency/join', undefined, { token: String(inv.invite_url).split('#')[1], password: 'a long agency password' });
    sessionStorage.setItem('manthanhr.agencyToken', j.token);
    await call('PUT', '/careers-page', s.token, {
      blocks: [{ type: 'heading', text: 'Why Acme' }, { type: 'stats', items: [{ value: '40', label: 'people' }] }, { type: 'jobs', title: 'Open roles' }],
      questions: [{ id: 'notice', label: 'Notice period', kind: 'choice', options: ['Now', '30 days'], required: true }],
    });
  }, 30000);

  const screens: [string, () => string, RegExp][] = [
    ['dashboard', () => '/', /Top matches|Open jobs/i],
    ['jobs', () => '/jobs', /Backend Engineer/],
    ['job', () => `/jobs/${seed.job}`, /Backend Engineer/],
    ['candidates', () => `/candidates?job=${seed.job}`, /Asha Rao/],
    ['candidate', () => `/candidates/${seed.cand}`, /Asha Rao/],
    ['pipeline', () => '/pipeline', /New|Shortlisted/],
    ['interviews', () => '/interviews', /First chat|Interviews/],
    ['interview', () => `/interviews/${seed.iv}`, /First chat/],
    ['intake', () => '/intake', /careers page/i],
    ['agents', () => '/agents', /AI agents/],
    ['flags', () => '/flags', /pipeline\.stages/],
    ['roles', () => '/roles', /Riya Owner/],
    ['billing', () => '/billing', /Open jobs/],
    ['settings', () => '/settings', /Change your password/],
    ['settings for WhatsApp and job boards', () => '/settings', /WhatsApp Business[\s\S]*Job boards/],
    ['talent search', () => '/talent', /Talent search/],
    ['agencies', () => '/agencies', /TalentBridge/],
    ['agency sign-in', () => '/agency/login', /Agency sign-in/],
    ['agency portal', () => '/agency', /Jobs from Acme Test[\s\S]*Backend Engineer/],
    ['reports', () => '/reports', /Funnel[\s\S]*Where people come from/],
    ['referrals', () => '/referrals', /Your referral link/],
    ['approvals', () => '/approvals', /Approvals/],
    ['offer on the candidate page', () => `/candidates/${seed.cand}`, /Offer letter[\s\S]*welcome aboard/],
    ['settings for offers', () => '/settings', /Offer letters[\s\S]*E-signature service[\s\S]*Background checks/],
    ['tests', () => '/tests', /Backend basics/],
    ['settings for brand and HR system', () => '/settings', /Your brand[\s\S]*HR system/],
    ['job with HR fields', () => `/jobs/${seed.job}`, /Department[\s\S]*Hiring manager/],
    ['careers page builder', () => '/careers-page', /Blocks[\s\S]*Heading[\s\S]*Numbers[\s\S]*Questions on the apply form/],
    ['careers page with blocks', () => `/careers/${seed.slug}`, /Why Acme[\s\S]*40[\s\S]*Open roles[\s\S]*Backend Engineer/],
    ['apply form with questions', () => `/careers/${seed.slug}/jobs/${seed.job}`, /Notice period/],
    ['settings for the calendar and two-step', () => '/settings', /Two-step sign-in/],
    ['candidate requests', () => '/data-requests', /A copy of their data/],
    ['candidate page extras', () => `/candidates/${seed.cand}`, /Let them pick a time[\s\S]*Tests[\s\S]*References and checks[\s\S]*Their own page/],
    ['setup', () => '/setup', /company/i],
    ['careers', () => `/careers/${seed.slug}`, /Backend Engineer/],
    ['careers job', () => `/careers/${seed.slug}/jobs/${seed.job}`, /Apply for this role/],
    ['guest join', () => `/interview/${seed.guest}`, /Join|interview/i],
  ];

  for (const [name, path, want] of screens) {
    it(`shows ${name}`, async () => {
      const el = await show(path(), want);
      const alerts = [...el.querySelectorAll('[role=alert]')].map((a) => a.textContent);
      expect(alerts, `${name} shows an error`).toEqual([]);
      expect(el.textContent).toMatch(want);
    }, 15000);
  }

  it('shows the candidate their offer from the private link', async () => {
    window.location.hash = seed.offerToken;
    const el = await show('/offer', /welcome aboard/);
    expect(el.textContent).toMatch(/Your offer from Acme Test[\s\S]*Accept offer/);
  }, 15000);

  for (const [name, path, key, want] of [
    ['their own page', '/me', 'meToken', /where things stand[\s\S]*Backend Engineer/],
    ['picking a time', '/book', 'bookToken', /Pick a time for/],
    ['a test', '/test', 'testToken', /Backend basics[\s\S]*Start/],
    ['a reference form', '/reference', 'refToken', /A reference for Asha Rao/],
  ] as [string, string, string, RegExp][]) {
    it(`shows ${name} from its private link`, async () => {
      window.location.hash = seed[key];
      const el = await show(path, want);
      expect([...el.querySelectorAll('[role=alert]')].map((a) => a.textContent)).toEqual([]);
      expect(el.textContent).toMatch(want);
    }, 15000);
  }

  it('shows the careers page in Hindi when the person picks it', async () => {
    localStorage.setItem('manthanhr.lang', 'hi');
    try {
      const el = await show(`/careers/${seed.slug}`, /काम करें/);
      expect(el.textContent).toMatch(/Acme Test में काम करें[\s\S]*पद देखें/);
      expect(el.querySelector('select[aria-label="भाषा"]')).toBeTruthy();
    } finally { localStorage.removeItem('manthanhr.lang'); }
  }, 15000);

  it('offers two-step sign-in in settings', async () => {
    const el = await show('/settings', /Two-step sign-in/);
    expect(el.textContent).toMatch(/Two-step sign-in[\s\S]*Set up two-step sign-in/);
  }, 15000);

  it('signs out to the sign-in page without a token', async () => {
    localStorage.removeItem('manthanhr.token');
    const el = await show('/jobs');
    expect(el.textContent).toMatch(/Sign in/i);
    localStorage.setItem('manthanhr.token', seed.token);
  }, 15000);

  it('sends a big resume in pieces and the server reads it in the background', async () => {
    const { uploadInPieces } = await import('./bigUpload');
    const head = 'Kiran Pieces\nkiran.pieces@example.com\n+91 98765 43210\nPune\n\nBackend engineer, 6 years, Rust, PostgreSQL, Docker.\n';
    const filler = 'Built and ran payment services. '.repeat(Math.ceil((9 * 1024 * 1024) / 32));
    const f = new File([head + filler], 'kiran.txt', { type: 'text/plain', lastModified: Date.now() });
    const seen: number[] = [];
    // jsdom's Blob can't be streamed by Node's fetch (browsers can), so the test reads each piece first.
    const read = (b: Blob) => new Promise<ArrayBuffer>((ok) => { const r = new FileReader(); r.onload = () => ok(r.result as ArrayBuffer); r.readAsArrayBuffer(b); });
    const fetchImpl = (async (u: any, i: any) => fetch(u, { ...i, body: i?.body instanceof Blob ? new Uint8Array(await read(i.body)) : i?.body })) as typeof fetch;
    const s = await uploadInPieces(seed.job, f, { onProgress: (p) => seen.push(p.sent), pollEveryMs: 300, fetchImpl });
    expect(s.status).toBe('done');
    expect(s.parts).toBe(2);
    expect(s.report.added + s.report.merged).toBe(1);
    expect(Math.max(...seen)).toBe(f.size);
  }, 60000);

  it('uploads an interview recording, turns it into streams and plays it with a signed link', async () => {
    // Node's own modules (this test runs in Node, not a browser).
    const node = (m: string): Promise<any> => import(/* @vite-ignore */ m);
    const { execFileSync } = await node('node:child_process');
    const { readFileSync, mkdtempSync } = await node('node:fs');
    const { join } = await node('node:path');
    const { tmpdir } = await node('node:os');
    await call('PUT', '/flags/interviews.recording', seed.token, { value: true });
    const iv = await call('POST', '/interviews', seed.token, { application_id: seed.app, title: 'Recorded chat', starts_at: new Date(Date.now() + 3600000).toISOString(), duration_min: 30, mode: 'phone', record: true });
    const id = iv.interview.id;
    const guest = String(iv.invites.find((x: any) => x.role === 'candidate').link).split('/interview/')[1];
    await call('POST', `/public/interviews/${guest}/consent`, undefined, { agree: true });
    await call('POST', `/interviews/${id}/consent`, seed.token, { agree: true });
    const dir = mkdtempSync(join(tmpdir(), 'mhr-'));
    const out = join(dir, 'call.mp4');
    execFileSync('ffmpeg', ['-v', 'error', '-y', '-f', 'lavfi', '-i', 'testsrc=size=640x360:rate=15', '-f', 'lavfi', '-i', 'sine=frequency=330', '-t', '20',
      '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-shortest', out]);
    const f = new File([readFileSync(out)], 'call.mp4', { type: 'video/mp4', lastModified: Date.now() });
    const read = (b: Blob) => new Promise<ArrayBuffer>((ok) => { const r = new FileReader(); r.onload = () => ok(r.result as ArrayBuffer); r.readAsArrayBuffer(b); });
    const fetchImpl = (async (u: any, i: any) => fetch(u, { ...i, body: i?.body instanceof Blob ? new Uint8Array(await read(i.body)) : i?.body })) as typeof fetch;
    const { uploadInPieces } = await import('./bigUpload');
    const s = await uploadInPieces({ interview_id: id }, f, { pollEveryMs: 300, fetchImpl });
    expect(s.recording_id).toBeTruthy();
    let recs: any[] = [];
    for (let i = 0; i < 120; i++) {
      recs = await call('GET', `/interviews/${id}/recordings`, seed.token);
      if (recs[0]?.status === 'ready' || recs[0]?.status === 'failed') break;
      await new Promise((r) => setTimeout(r, 500));
    }
    expect(recs[0].status, JSON.stringify(recs[0])).toBe('ready');
    expect(recs[0].qualities).toEqual(['360p', 'audio']);

    // The screen lists it with Play, and Play opens a player.
    const el = await show(`/interviews/${id}`);
    for (let i = 0; i < 50 && !/Uploaded recording/.test(el.textContent || ''); i++) {
      await act(async () => { await new Promise((r) => setTimeout(r, 100)); });
    }
    expect(el.textContent).toMatch(/Uploaded recording/);
    const play = [...el.querySelectorAll('button')].find((b) => b.textContent === 'Play')!;
    expect(play).toBeTruthy();
    await act(async () => { play.click(); await new Promise((r) => setTimeout(r, 800)); });
    expect(el.querySelector('video')).toBeTruthy();

    // The link the player got is a working, signed HLS stream.
    const link = await call('GET', `/recordings/${recs[0].id}/play`, seed.token);
    const master = await (await fetch(`${URL}${link.url}`)).text();
    expect(master).toMatch(/#EXT-X-STREAM-INF/);
    expect(master).toMatch(/360p\/index\.m3u8/);
    const index = await (await fetch(`${URL}${link.url.replace('master.m3u8', '360p/index.m3u8')}`)).text();
    expect(index).toMatch(/#EXT-X-ENDLIST/);
    const bad = await fetch(`${URL}${link.url.replace(/media\/./, 'media/X')}`);
    expect(bad.status).toBe(403);
  }, 120000);
});
