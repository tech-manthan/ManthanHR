// Two-step sign-in: set it up with an authenticator app, keep the recovery
// codes, turn it off. Also the screen people see when their company
// requires it and they haven't set it up yet.
import { useEffect, useState } from 'react';
import QRCode from 'qrcode';
import { api } from '../api';
import { useSession } from '../session';
import { ErrorNote, useLoad } from './ui';

interface Status { available: boolean; required: boolean; on: boolean; recovery_codes_left: number }

function Setup({ onDone }: { onDone: () => void }) {
  const [s, setS] = useState<{ secret: string; otpauth_url: string } | null>(null);
  const [qr, setQr] = useState<string | null>(null);
  const [code, setCode] = useState('');
  const [codes, setCodes] = useState<string[] | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => { if (s) QRCode.toDataURL(s.otpauth_url, { margin: 1, width: 200 }).then(setQr).catch(() => setQr(null)); }, [s]);
  const start = async () => { setErr(null); try { setS(await api.post('/auth/two-step/setup', {})); } catch (e) { setErr((e as Error).message); } };
  const confirm = async () => { setErr(null); try { setCodes((await api.post<{ recovery_codes: string[] }>('/auth/two-step/confirm', { code })).recovery_codes); } catch (e) { setErr((e as Error).message); } };
  if (codes) return (
    <div className="col gap8">
      <p className="strong">Two-step sign-in is on.</p>
      <p className="small">Keep these recovery codes somewhere safe, away from your phone. Each one works once if you lose the phone. They won't be shown again.</p>
      <pre className="card" style={{ columns: 2 }}>{codes.join('\n')}</pre>
      <button className="btn" style={{ alignSelf: 'flex-start' }} onClick={onDone}>I've saved them</button>
    </div>
  );
  if (!s) return <div className="col gap8"><ErrorNote error={err} /><button className="btn s" style={{ alignSelf: 'flex-start' }} onClick={start}>Set up two-step sign-in</button></div>;
  return (
    <div className="col gap8">
      <p className="small">Scan this with an authenticator app (Google Authenticator, Microsoft Authenticator, 1Password and the like), or type the key into it.</p>
      {qr && <img src={qr} alt="QR code for your authenticator app" width={200} height={200} />}
      <code className="small" style={{ wordBreak: 'break-all' }}>{s.secret.match(/.{1,4}/g)?.join(' ')}</code>
      <label className="f">The 6-digit code the app shows<input inputMode="numeric" autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} /></label>
      <ErrorNote error={err} />
      <button className="btn" style={{ alignSelf: 'flex-start' }} disabled={code.replace(/\D/g, '').length !== 6} onClick={confirm}>Turn on</button>
    </div>
  );
}

export function TwoStepSettings() {
  const st = useLoad(() => api.get<Status>('/auth/two-step'), []);
  const [off, setOff] = useState({ password: '', code: '' });
  const [err, setErr] = useState<string | null>(null);
  if (!st.data || !st.data.available) return null;
  const d = st.data;
  const turnOff = async () => { setErr(null); try { await api.post('/auth/two-step/off', off); setOff({ password: '', code: '' }); st.reload(); } catch (e) { setErr((e as Error).message); } };
  return (
    <section className="card col gap8">
      <h2 className="h3">Two-step sign-in</h2>
      {!d.on ? <Setup onDone={st.reload} /> : <>
        <p className="small">On. Signing in asks for a code from your authenticator app. {d.recovery_codes_left} recovery {d.recovery_codes_left === 1 ? 'code' : 'codes'} left.</p>
        {d.required ? <p className="mu small">Your company requires it, so it stays on. If you lose your phone and recovery codes, an admin can reset it from Team.</p> : <>
          <div className="row gap8 wrap">
            <input className="in" type="password" placeholder="Password" aria-label="Password" value={off.password} onChange={(e) => setOff({ ...off, password: e.target.value })} />
            <input className="in" placeholder="Code or recovery code" aria-label="Code" value={off.code} onChange={(e) => setOff({ ...off, code: e.target.value })} />
            <button className="btn s sm" disabled={!off.password || !off.code} onClick={turnOff}>Turn off</button>
          </div>
          <ErrorNote error={err} />
        </>}
      </>}
    </section>
  );
}

/** Shown instead of the app when the company requires two-step sign-in. */
export function TwoStepRequired() {
  const { refresh, signOut } = useSession();
  return (
    <main className="page" style={{ maxWidth: 560, margin: '0 auto' }}>
      <h1 className="h2">Set up two-step sign-in</h1>
      <p>Your company asks everyone to sign in with a code from an authenticator app as well as the password. It takes a minute.</p>
      <section className="card"><Setup onDone={refresh} /></section>
      <button className="btn ghost sm" onClick={signOut}>Sign out</button>
    </main>
  );
}
