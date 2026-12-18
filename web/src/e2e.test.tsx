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

async function show(path: string) {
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
    if (t.length > 40 && !/Loading|Opening ManthanHR/.test(t)) break;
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
    ['setup', () => '/setup', /company/i],
    ['careers', () => `/careers/${seed.slug}`, /Backend Engineer/],
    ['careers job', () => `/careers/${seed.slug}/jobs/${seed.job}`, /Apply for this role/],
    ['guest join', () => `/interview/${seed.guest}`, /Join|interview/i],
  ];

  for (const [name, path, want] of screens) {
    it(`shows ${name}`, async () => {
      const el = await show(path());
      const alerts = [...el.querySelectorAll('[role=alert]')].map((a) => a.textContent);
      expect(alerts, `${name} shows an error`).toEqual([]);
      expect(el.textContent).toMatch(want);
    }, 15000);
  }

  it('signs out to the sign-in page without a token', async () => {
    localStorage.removeItem('manthanhr.token');
    const el = await show('/jobs');
    expect(el.textContent).toMatch(/Sign in/i);
    localStorage.setItem('manthanhr.token', seed.token);
  }, 15000);
});
