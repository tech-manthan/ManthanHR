import { useState, type FormEvent, type ReactNode } from 'react';
import { Link, useNavigate, useSearchParams } from 'react-router-dom';
import { api, isAppShell, serverAddress, setServerAddress } from '../api';
import { useSession } from '../session';
import { ErrorNote } from '../components/ui';
import { serverAddressProblem } from '../util';

function AuthFrame({ children }: { children: ReactNode }) {
  return (
    <div className="auth">
      <aside className="auth-aside">
        <div className="brand" style={{ padding: 0 }}><img className="logo" src="/mark.svg" alt="" /><span className="name">ManthanHR</span></div>
        <h2>Hire the right people, faster.</h2>
        <p>ManthanHR reads every resume, ranks applicants against your job description and keeps the whole team on one pipeline.</p>
        <ul style={{ paddingLeft: 18, margin: 0 }}>
          <li>Rank every applicant against the job description</li>
          <li>Pull resumes from forms, email and uploads in one place</li>
          <li>Video interviews with an AI note-taker, only with consent</li>
        </ul>
        <p className="small" style={{ color: '#98A2B3' }}>Desktop app for Windows, macOS and Linux, and the same app in your browser.</p>
      </aside>
      <main className="auth-main">{children}</main>
    </div>
  );
}

function ServerLine() {
  if (!isAppShell()) return null;
  return <p className="mu small">Server: {serverAddress() || 'not set'} · <Link to="/server">Change</Link></p>;
}

export function Login() {
  const { signIn } = useSession();
  const nav = useNavigate();
  const [params] = useSearchParams();
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [remember, setRemember] = useState(true);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  // With two-step sign-in on, the password gives a challenge and the code finishes it.
  const [challenge, setChallenge] = useState<string | null>(null);
  const [code, setCode] = useState('');

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true); setErr(null);
    try {
      const r = challenge
        ? await api.publicPost<{ token: string }>('/auth/two-step/verify', { challenge, code })
        : await api.publicPost<{ token?: string; two_step?: boolean; challenge?: string }>('/auth/login', { email, password });
      if (!r.token && 'challenge' in r && r.challenge) { setChallenge(r.challenge); setPassword(''); setBusy(false); return; }
      await signIn(r.token!, remember);
      nav(params.get('next') || '/', { replace: true });
    } catch (e) {
      setErr((e as Error).message);
      setBusy(false);
    }
  };

  return (
    <AuthFrame>
      <form className="auth-form" onSubmit={submit}>
        <div className="col gap4">
          <h1 className="h1">Sign in to ManthanHR</h1>
          <p className="mu">Welcome back. Use your work account.</p>
        </div>
        {challenge ? <>
          <label className="f">Code from your authenticator app<input inputMode="numeric" autoComplete="one-time-code" required autoFocus value={code} onChange={(e) => setCode(e.target.value)} /><span className="hint">Or one of your recovery codes, if you don't have your phone.</span></label>
          <button type="button" className="btn ghost sm" style={{ alignSelf: 'flex-start' }} onClick={() => { setChallenge(null); setCode(''); setErr(null); }}>Start again</button>
        </> : <>
        <label className="f">Work email<input type="email" autoComplete="username" required value={email} onChange={(e) => setEmail(e.target.value)} /></label>
        <label className="f">Password<input type="password" autoComplete="current-password" required value={password} onChange={(e) => setPassword(e.target.value)} /></label>
        </>}
        <label className="check"><input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />Keep me signed in on this device</label>
        <ErrorNote error={err} />
        <button className="btn" disabled={busy}>{busy ? 'Signing in…' : challenge ? 'Check code' : 'Sign in'}</button>
        <p className="mu">New company? <Link to="/signup">Create an account</Link></p>
        <p className="mu small">Forgot your password? Ask your company's ManthanHR admin to set a new one in Roles and audit.</p>
        <ServerLine />
      </form>
    </AuthFrame>
  );
}

export function Signup() {
  const { signIn } = useSession();
  const nav = useNavigate();
  const [f, setF] = useState({ company: '', name: '', email: '', password: '' });
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const set = (k: keyof typeof f) => (e: React.ChangeEvent<HTMLInputElement>) => setF({ ...f, [k]: e.target.value });

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true); setErr(null);
    try {
      const r = await api.publicPost<{ token: string }>('/auth/signup', f);
      await signIn(r.token);
      nav('/setup', { replace: true });
    } catch (e) {
      setErr((e as Error).message);
      setBusy(false);
    }
  };

  return (
    <AuthFrame>
      <form className="auth-form" onSubmit={submit}>
        <div className="col gap4">
          <h1 className="h1">Create your company account</h1>
          <p className="mu">You'll be the owner. You can invite your team next.</p>
        </div>
        <label className="f">Company name<input required value={f.company} onChange={set('company')} /></label>
        <label className="f">Your name<input required autoComplete="name" value={f.name} onChange={set('name')} /></label>
        <label className="f">Work email<input type="email" required autoComplete="email" value={f.email} onChange={set('email')} /></label>
        <label className="f">Password<input type="password" required minLength={10} autoComplete="new-password" value={f.password} onChange={set('password')} /><span className="hint">At least 10 characters.</span></label>
        <ErrorNote error={err} />
        <button className="btn" disabled={busy}>{busy ? 'Creating…' : 'Create account'}</button>
        <p className="mu">Already have an account? <Link to="/login">Sign in</Link></p>
        <ServerLine />
      </form>
    </AuthFrame>
  );
}

/** The desktop and mobile apps ask once where the company's server is. */
export function ServerAddress() {
  const [url, setUrl] = useState(serverAddress() || 'https://');
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true); setErr(null);
    const clean = url.trim().replace(/\/+$/, '');
    const problem = serverAddressProblem(clean);
    if (problem) { setErr(problem); setBusy(false); return; }
    try {
      const r = await fetch(`${clean}/api/v1/health`, { redirect: 'error' });
      if (!r.ok) throw new Error();
      setServerAddress(clean);
      location.hash = '#/login';
      location.reload();
    } catch {
      setErr(`Couldn't reach a ManthanHR server at ${clean}. Check the address with whoever set up your server.`);
      setBusy(false);
    }
  };
  return (
    <AuthFrame>
      <form className="auth-form" onSubmit={submit}>
        <div className="col gap4">
          <h1 className="h1">Connect to your server</h1>
          <p className="mu">Enter the address of your company's ManthanHR server, for example https://hire.yourcompany.com.</p>
        </div>
        <label className="f">Server address<input type="url" required value={url} onChange={(e) => setUrl(e.target.value)} /></label>
        <ErrorNote error={err} />
        <button className="btn" disabled={busy}>{busy ? 'Checking…' : 'Connect'}</button>
      </form>
    </AuthFrame>
  );
}
