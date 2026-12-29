// The agency portal: agencies sign in here, see the jobs a company shared
// with them, put candidates forward and follow where each one stands.
// It keeps its own sign-in, apart from the company's.
import { useEffect, useState, type FormEvent } from 'react';
import { Link, useNavigate, useSearchParams } from 'react-router-dom';
import { request } from '../api';
import { Empty, ErrorNote, Loading, useLoad } from '../components/ui';
import { fmt } from '../util';

const KEY = 'manthanhr.agencyToken';
const store = { get: () => sessionStorage.getItem(KEY), set: (t: string) => sessionStorage.setItem(KEY, t), clear: () => sessionStorage.removeItem(KEY) };
const call = <T,>(method: string, path: string, body?: any) => request<T>(method, path, body, { auth: false, bearer: store.get() || undefined });

function Frame({ children, title }: { children: React.ReactNode; title?: string }) {
  return (
    <div className="public">
      <header className="row" style={{ padding: '16px 24px' }}><img className="logo" src="/mark.svg" alt="" width={28} /><span className="strong">ManthanHR</span><span className="grow" /><span className="mu small">{title || 'Agency portal'}</span></header>
      <main className="page" style={{ maxWidth: 920, margin: '0 auto' }}>{children}</main>
    </div>
  );
}

export function AgencyLogin() {
  const nav = useNavigate();
  const [p] = useSearchParams();
  const [f, setF] = useState({ company: p.get('company') || '', email: '', password: '' });
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const go = async (e: FormEvent) => {
    e.preventDefault(); setBusy(true); setErr(null);
    try { const r = await request<{ token: string }>('POST', '/agency/login', f, { auth: false }); store.set(r.token); nav('/agency'); }
    catch (x) { setErr((x as Error).message); } finally { setBusy(false); }
  };
  return (
    <Frame>
      <form className="card col gap16" style={{ maxWidth: 420, margin: '40px auto' }} onSubmit={go}>
        <h1 className="h2">Agency sign-in</h1>
        <label className="f">Company<input required value={f.company} onChange={(e) => setF({ ...f, company: e.target.value })} placeholder="the name in the company's careers link" /></label>
        <label className="f">Email<input required type="email" autoComplete="username" value={f.email} onChange={(e) => setF({ ...f, email: e.target.value })} /></label>
        <label className="f">Password<input required type="password" autoComplete="current-password" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} /></label>
        <ErrorNote error={err} />
        <button className="btn" disabled={busy}>{busy ? 'Signing in…' : 'Sign in'}</button>
      </form>
    </Frame>
  );
}

export function AgencyJoin() {
  const nav = useNavigate();
  // The invite token is in the part after #, which browsers never send to a server.
  const [tok] = useState(() => window.location.hash.slice(1));
  const [f, setF] = useState({ name: '', password: '', again: '' });
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => { if (tok) history.replaceState(null, '', window.location.pathname + window.location.search); }, [tok]);
  const go = async (e: FormEvent) => {
    e.preventDefault(); setErr(null);
    if (f.password !== f.again) { setErr("The two passwords don't match."); return; }
    setBusy(true);
    try { const r = await request<{ token: string }>('POST', '/agency/join', { token: tok, password: f.password, name: f.name || null }, { auth: false }); store.set(r.token); nav('/agency'); }
    catch (x) { setErr((x as Error).message); } finally { setBusy(false); }
  };
  if (!tok) return <Frame><ErrorNote error="This invite link is incomplete. Open the whole link the company sent you." /></Frame>;
  return (
    <Frame>
      <form className="card col gap16" style={{ maxWidth: 420, margin: '40px auto' }} onSubmit={go}>
        <h1 className="h2">Join the agency portal</h1>
        <label className="f">Your name (optional)<input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} /></label>
        <label className="f">Choose a password<input required type="password" autoComplete="new-password" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} /><span className="hint">At least 10 characters.</span></label>
        <label className="f">Password again<input required type="password" autoComplete="new-password" value={f.again} onChange={(e) => setF({ ...f, again: e.target.value })} /></label>
        <ErrorNote error={err} />
        <button className="btn" disabled={busy}>{busy ? 'Joining…' : 'Join'}</button>
      </form>
    </Frame>
  );
}

interface Me { name: string; email: string; agency: string; company: string }
interface AJob { id: string; title: string; description: string; location: string | null; remote: boolean; employment_type: string; min_years: number | null; skills: string[] }
interface ASub { name: string; job: string | null; status: string; submitted_at: string; owned_until: string }

export function AgencyHome() {
  const nav = useNavigate();
  const me = useLoad(() => call<Me>('GET', '/agency/me'), []);
  const jobs = useLoad(() => call<{ jobs: AJob[] }>('GET', '/agency/jobs'), []);
  const subs = useLoad(() => call<{ submissions: ASub[] }>('GET', '/agency/submissions'), []);
  const [job, setJob] = useState<AJob | null>(null);
  if (!store.get()) return <Frame><p>Please <Link to="/agency/login">sign in</Link>.</p></Frame>;
  if (me.loading && !me.data) return <Frame><Loading /></Frame>;
  if (!me.data) return <Frame><ErrorNote error={me.error} /><p><Link to="/agency/login" onClick={() => store.clear()}>Sign in again</Link></p></Frame>;
  const out = async () => { try { await call('POST', '/agency/logout'); } catch { /* signed out anyway */ } store.clear(); nav('/agency/login'); };
  return (
    <Frame title={`${me.data.agency} for ${me.data.company}`}>
      <div className="row wrap"><h1 className="h2 grow">Jobs from {me.data.company}</h1><span className="mu small">{me.data.name}</span><button className="btn s sm" onClick={out}>Sign out</button></div>
      {!jobs.data?.jobs.length ? <Empty>No jobs shared with you right now.</Empty> : (
        <div className="list card">{jobs.data.jobs.map((j) => (
          <div key={j.id} className="row wrap">
            <span className="grow col" style={{ gap: 2 }}><span className="strong">{j.title}</span><span className="mu small">{[j.location, j.remote ? 'Remote' : null, j.employment_type, j.min_years ? `${j.min_years}+ years` : null, j.skills.slice(0, 6).join(', ')].filter(Boolean).join(' · ')}</span></span>
            <button className="btn sm" onClick={() => setJob(j)}>Put someone forward</button>
          </div>
        ))}</div>
      )}
      {job && <Submit job={job} onClose={() => setJob(null)} onDone={() => subs.reload()} />}
      <h2 className="h3" style={{ marginTop: 24 }}>Your submissions</h2>
      {!subs.data?.submissions.length ? <Empty>No one put forward yet.</Empty> : (
        <div className="list card">{subs.data.submissions.map((s, i) => (
          <div key={i} className="row wrap"><span className="grow">{s.name} <span className="mu small">{s.job} · {fmt.date(s.submitted_at)} · yours until {fmt.date(s.owned_until)}</span></span><span className="bd">{s.status}</span></div>
        ))}</div>
      )}
    </Frame>
  );
}

function Submit({ job, onClose, onDone }: { job: AJob; onClose: () => void; onDone: () => void }) {
  const [f, setF] = useState({ name: '', email: '', phone: '' });
  const [file, setFile] = useState<File | null>(null);
  const [agreed, setAgreed] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const go = async (e: FormEvent) => {
    e.preventDefault(); setErr(null);
    if (!file) { setErr('Attach the resume.'); return; }
    const fd = new FormData();
    Object.entries(f).forEach(([k, v]) => fd.append(k, v));
    if (agreed) fd.append('candidate_agreed', 'true');
    fd.append('resume', file);
    setBusy(true);
    try { const r = await call<{ message: string }>('POST', `/agency/jobs/${job.id}/submit`, fd); setDone(r.message); onDone(); }
    catch (x) { setErr((x as Error).message); } finally { setBusy(false); }
  };
  return (
    <section className="card col gap16">
      <div className="row"><h2 className="h3 grow">Put someone forward for {job.title}</h2><button className="btn link sm" onClick={onClose}>Close</button></div>
      {done ? <p>{done}</p> : (
        <form className="col gap8" onSubmit={go}>
          <label className="f">Candidate's name<input required value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} /></label>
          <div className="row wrap">
            <label className="f grow">Email<input type="email" value={f.email} onChange={(e) => setF({ ...f, email: e.target.value })} /></label>
            <label className="f grow">Phone<input type="tel" value={f.phone} onChange={(e) => setF({ ...f, phone: e.target.value })} /></label>
          </div>
          <label className="f">Resume<input required type="file" accept=".pdf,.docx,.doc,.rtf,.txt,.png,.jpg,.jpeg,.webp" onChange={(e) => setFile(e.target.files?.[0] || null)} /></label>
          <label className="check"><input type="checkbox" checked={agreed} onChange={(e) => setAgreed(e.target.checked)} />The candidate agreed to be put forward for this job</label>
          <ErrorNote error={err} />
          <button className="btn" style={{ alignSelf: 'flex-start' }} disabled={busy || !agreed}>{busy ? 'Sending…' : 'Send'}</button>
        </form>
      )}
    </section>
  );
}
