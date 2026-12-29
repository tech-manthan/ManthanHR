import { useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router-dom';
import { api } from '../api';
import { useSession } from '../session';
import UploadBox from '../components/UploadBox';
import { Confirm, CopyButton, Dialog, Empty, ErrorNote, Loading, PageHead, Toggle, useAction, useLoad } from '../components/ui';
import type { IntakeKey, IntakeLog, Job } from '../types';
import { fmt, sourceLabel } from '../util';

interface Source { id: string; kind: string; name: string; config: Record<string, any>; job_id: string | null; enabled: boolean; last_run_at: string | null; last_status: string | null }

export default function Intake() {
  const { boot, can, flag } = useSession();
  const jobs = useLoad(() => api.get<Job[]>('/jobs'), []);
  const keys = useLoad(() => api.get<IntakeKey[]>('/intake/keys'), []);
  const sources = useLoad(() => api.get<Source[]>('/intake/sources'), []);
  const log = useLoad(() => api.get<IntakeLog[]>('/intake/log?limit=50'), []);
  const [uploadJob, setUploadJob] = useState('');
  const [newKey, setNewKey] = useState(false);
  const [newImap, setNewImap] = useState(false);
  const [mailSignin, setMailSignin] = useState<'gmail' | 'outlook' | null>(null);
  const providers = useLoad(() => (can('admin') ? api.get<{ gmail: boolean; outlook: boolean }>('/intake/mail-signin/providers') : Promise.resolve({ gmail: false, outlook: false })).catch(() => ({ gmail: false, outlook: false })), []);
  const [params] = useSearchParams();
  const pendingSignin = params.get('mail_signin');
  const signinError = params.get('mail_signin_error');
  const [revoke, setRevoke] = useState<IntakeKey | null>(null);
  const [remove, setRemove] = useState<Source | null>(null);
  const { run, busy } = useAction();
  const admin = can('admin');
  const jobName = (id: string | null) => (id ? jobs.data?.find((j) => j.id === id)?.title || 'A job' : 'Any job');
  const open = (jobs.data || []).filter((j) => j.status !== 'closed');

  return (
    <main className="page">
      <PageHead title="Intake sources" sub="Every place applicants come from. Each one lands in the same ranked list." />

      <section className="card col gap16">
        <h2 className="h3">Upload resumes or a sheet</h2>
        <label className="f" style={{ maxWidth: 360 }}>Add them to<select value={uploadJob} onChange={(e) => setUploadJob(e.target.value)}>
          <option value="">Pick a job</option>{open.map((j) => <option key={j.id} value={j.id}>{j.title}</option>)}
        </select></label>
        {uploadJob ? <UploadBox jobId={uploadJob} onDone={log.reload} /> : <p className="mu">Pick a job first. PDF, Word and text resumes, or an Excel or CSV export from Naukri, Indeed or a form, all work.</p>}
      </section>

      <section className="card col gap16">
        <h2 className="h3">Your careers page</h2>
        {flag('intake.careers_page') === false ? <p className="mu">The careers page is off. An admin can turn on intake.careers_page in Feature flags.</p> : <>
          <p className="mu">Share this link. People apply on it and agree to your privacy note first. Only jobs marked “Show on careers page” appear.</p>
          <div className="row wrap"><code className="code grow">{boot?.careers_url}</code><CopyButton text={boot?.careers_url || ''} /><a className="btn s sm" href={boot?.careers_url} target="_blank" rel="noreferrer">Open</a></div>
        </>}
      </section>

      <section className="card col gap16">
        <div className="row"><h2 className="h3 grow">Form and tool keys</h2>{admin && <button className="btn s sm" onClick={() => setNewKey(true)}>New key</button>}</div>
        <p className="mu">Google Forms, Microsoft Forms, Typeform, Jotform, Tally and n8n send applicants here with a key. The setup steps for each are in docs/integrations in the project.</p>
        <ErrorNote error={keys.error} />
        {keys.loading && !keys.data ? <Loading /> : !keys.data?.length ? <Empty>No keys yet.</Empty> : (
          <div className="scroll-x"><table className="t stack">
            <thead><tr><th>Name</th><th>Source</th><th>Job</th><th>Last used</th><th></th></tr></thead>
            <tbody>{keys.data.map((k) => (
              <tr key={k.id}>
                <td className="lead"><span className="strong">{k.name}</span><div className="mu small"><code>{k.key_prefix}…</code></div></td>
                <td>{sourceLabel(k.source_label)}</td><td>{jobName(k.job_id)}</td>
                <td className="small">{k.revoked_at ? <span className="bd r">Turned off</span> : k.last_used_at ? fmt.ago(k.last_used_at) : 'Never'}</td>
                <td>{admin && !k.revoked_at && <button className="btn s sm" onClick={() => setRevoke(k)}>Turn off</button>}</td>
              </tr>
            ))}</tbody>
          </table></div>
        )}
      </section>

      <section className="card col gap16">
        <div className="row"><h2 className="h3 grow">Email inboxes</h2>{admin && flag('intake.imap') !== false && <span className="row gap8">
          {providers.data?.gmail && <button className="btn sm" onClick={() => setMailSignin('gmail')}>Connect Gmail</button>}
          {providers.data?.outlook && <button className="btn sm" onClick={() => setMailSignin('outlook')}>Connect Outlook</button>}
          <button className="btn s sm" onClick={() => setNewImap(true)}>{providers.data?.gmail || providers.data?.outlook ? 'Other inbox' : 'Connect an inbox'}</button>
        </span>}</div>
        <p className="mu">ManthanHR checks a jobs inbox, such as careers@yourcompany.com, and reads the resumes attached to new mail. Gmail and Outlook connect by signing in, and ManthanHR can only read mail, never send, change or delete it. Any other inbox uses an app password from your mail provider.</p>
        {signinError && <p className="small" role="status" style={{ color: 'var(--red)' }}>{SIGNIN_ERRORS[signinError] || 'The sign-in didn’t finish. Please try again.'}</p>}
        <ErrorNote error={sources.error} />
        {sources.loading && !sources.data ? <Loading /> : !sources.data?.length ? <Empty>No inboxes connected.</Empty> : (
          <div className="list">{sources.data.map((s) => (
            <div key={s.id} className="row wrap">
              <span className="grow col" style={{ gap: 2 }}>
                <span className="strong">{s.name}</span>
                <span className="mu small">{s.kind === 'imap' ? `${s.config.username} on ${s.config.host}` : `${s.kind === 'gmail' ? 'Gmail' : 'Outlook'}: ${s.config.email}${s.config.folder ? `, ${s.config.folder}` : ''}`} · {jobName(s.job_id)} · {s.last_run_at ? `Checked ${fmt.ago(s.last_run_at)}${s.last_status ? `: ${s.last_status}` : ''}` : 'Not checked yet'}</span>
              </span>
              {admin && <>
                <Toggle label="Inbox on" on={s.enabled} onChange={(v) => run(async () => { await api.patch(`/intake/sources/${s.id}`, { enabled: v }); sources.reload(); })} />
                <button className="btn s sm" disabled={busy || !s.enabled} onClick={() => run(async () => { const r = await api.post<any>(`/intake/sources/${s.id}/run`); sources.reload(); log.reload(); return r; }, 'Checked the inbox')}>Check now</button>
                <button className="btn s sm" onClick={() => setRemove(s)}>Remove</button>
              </>}
            </div>
          ))}</div>
        )}
      </section>

      <section className="card col gap16">
        <div className="row"><h2 className="h3 grow">What came in</h2><button className="btn link sm" onClick={log.reload}>Refresh</button></div>
        <ErrorNote error={log.error} />
        {!log.data?.length ? <Empty>Nothing has come in yet.</Empty> : (
          <div className="scroll-x"><table className="t stack">
            <thead><tr><th>When</th><th>From</th><th>Item</th><th>Result</th></tr></thead>
            <tbody>{log.data.map((l) => (
              <tr key={l.id}>
                <td className="small lead">{fmt.dateTime(l.at)}</td><td>{sourceLabel(l.source)}</td>
                <td className="small">{l.item}</td>
                <td><span className={l.outcome === 'added' ? 'bd g' : l.outcome === 'duplicate' ? 'bd y' : l.outcome === 'error' ? 'bd r' : 'bd'}>{l.outcome}</span> <span className="small mu">{l.message}</span></td>
              </tr>
            ))}</tbody>
          </table></div>
        )}
      </section>

      {newKey && <NewKey jobs={open} onClose={() => setNewKey(false)} onSaved={keys.reload} />}
      {newImap && <NewImap jobs={open} onClose={() => setNewImap(false)} onSaved={sources.reload} />}
      {revoke && <Confirm title={`Turn off ${revoke.name}?`} yes="Turn off" danger onClose={() => setRevoke(null)} body={<p>Forms that use this key stop sending applicants. You can make a new key any time.</p>} onYes={async () => { await api.del(`/intake/keys/${revoke.id}`); keys.reload(); }} />}
      {mailSignin && <MailSigninDialog provider={mailSignin} jobs={open} onClose={() => setMailSignin(null)} />}
      {admin && pendingSignin && <FinishMailSignin id={pendingSignin} jobName={jobName} onDone={sources.reload} />}
      {remove && <Confirm title={`Remove ${remove.name}?`} yes="Remove" danger onClose={() => setRemove(null)} body={<p>ManthanHR stops checking this inbox. Applicants already added stay.</p>} onYes={async () => { await api.del(`/intake/sources/${remove.id}`); sources.reload(); }} />}
    </main>
  );
}

const SOURCES: [string, string][] = [['google_forms', 'Google Forms'], ['microsoft_forms', 'Microsoft Forms'], ['typeform', 'Typeform'], ['jotform', 'Jotform'], ['tally', 'Tally'], ['n8n', 'n8n'], ['other', 'Something else']];

function NewKey({ jobs, onClose, onSaved }: { jobs: Job[]; onClose: () => void; onSaved: () => void }) {
  const [f, setF] = useState({ name: '', job_id: '', source: 'google_forms' });
  const [made, setMade] = useState<{ key: string; url: string } | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true); setErr(null);
    try { const r = await api.post<{ key: string; url: string }>('/intake/keys', { name: f.name || SOURCES.find((s) => s[0] === f.source)?.[1], job_id: f.job_id || null, source: f.source }); setMade(r); onSaved(); }
    catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };
  return (
    <Dialog title="New form key" onClose={onClose} footer={made ? <button className="btn" onClick={onClose}>Done</button> : <><button className="btn s" onClick={onClose}>Cancel</button><button className="btn" disabled={busy} onClick={save}>{busy ? 'Making…' : 'Make key'}</button></>}>
      {made ? (
        <div className="col">
          <div className="note warn">Copy the key now. ManthanHR shows it only once.</div>
          <label className="f">Key<div className="row"><code className="code grow">{made.key}</code><CopyButton text={made.key} /></div></label>
          <label className="f">Send to<div className="row"><code className="code grow">{made.url}</code><CopyButton text={made.url} /></div></label>
          <p className="mu small">The steps for your form are in docs/integrations in the project.</p>
        </div>
      ) : (
        <div className="col">
          <label className="f">Where it comes from<select value={f.source} onChange={(e) => setF({ ...f, source: e.target.value })}>{SOURCES.map(([k, l]) => <option key={k} value={k}>{l}</option>)}</select></label>
          <label className="f">Name<input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} placeholder="For example, Backend job form" /></label>
          <label className="f">Add applicants to<select value={f.job_id} onChange={(e) => setF({ ...f, job_id: e.target.value })}><option value="">The job the form names</option>{jobs.map((j) => <option key={j.id} value={j.id}>{j.title}</option>)}</select></label>
          <ErrorNote error={err} />
        </div>
      )}
    </Dialog>
  );
}

function NewImap({ jobs, onClose, onSaved }: { jobs: Job[]; onClose: () => void; onSaved: () => void }) {
  const [f, setF] = useState({ name: 'Careers inbox', host: '', port: '993', username: '', password: '', mailbox: 'INBOX', job_id: '' });
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true); setErr(null);
    try { await api.post('/intake/sources/imap', { ...f, port: Number(f.port) || 993, job_id: f.job_id || null }); onSaved(); onClose(); }
    catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };
  return (
    <Dialog title="Connect an inbox" onClose={onClose} footer={<><button className="btn s" onClick={onClose}>Cancel</button><button className="btn" disabled={busy} onClick={save}>{busy ? 'Connecting…' : 'Connect'}</button></>}>
      <div className="col">
        <label className="f">Name<input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} /></label>
        <div className="row wrap">
          <label className="f grow">Mail server<input value={f.host} onChange={(e) => setF({ ...f, host: e.target.value })} placeholder="imap.gmail.com" /></label>
          <label className="f" style={{ width: 100 }}>Port<input value={f.port} onChange={(e) => setF({ ...f, port: e.target.value })} /></label>
        </div>
        <label className="f">Email address<input value={f.username} onChange={(e) => setF({ ...f, username: e.target.value })} placeholder="careers@yourcompany.com" /></label>
        <label className="f">App password<input type="password" autoComplete="off" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} /><span className="hint">Make an app password in your mail account settings. It is stored encrypted.</span></label>
        <label className="f">Folder<input value={f.mailbox} onChange={(e) => setF({ ...f, mailbox: e.target.value })} /></label>
        <label className="f">Add applicants to<select value={f.job_id} onChange={(e) => setF({ ...f, job_id: e.target.value })}><option value="">Pick a job</option>{jobs.map((j) => <option key={j.id} value={j.id}>{j.title}</option>)}</select></label>
        <ErrorNote error={err} />
      </div>
    </Dialog>
  );
}

const SIGNIN_ERRORS: Record<string, string> = {
  expired: 'That sign-in link had expired or was already used. Press Connect again.',
  refused: 'Access wasn\u2019t given, so nothing was connected.',
  failed: 'Google or Microsoft didn\u2019t finish the sign-in. Please try again.',
  missing: 'The sign-in came back without what was needed. Please try again.',
};

function MailSigninDialog({ provider, jobs, onClose }: { provider: 'gmail' | 'outlook'; jobs: Job[]; onClose: () => void }) {
  const label = provider === 'gmail' ? 'Gmail' : 'Outlook';
  const [f, setF] = useState({ name: `${label} careers inbox`, folder: '', job_id: '' });
  const { run, busy } = useAction();
  const go = () => run(async () => {
    const r = await api.post<{ url: string }>(`/intake/mail-signin/${provider}/start`, { ...f, job_id: f.job_id || null });
    window.location.assign(r.url);
  });
  return (
    <Dialog title={`Connect ${label}`} onClose={onClose} footer={<><button className="btn s" onClick={onClose}>Cancel</button><button className="btn" disabled={busy} onClick={go}>Sign in with {provider === 'gmail' ? 'Google' : 'Microsoft'}</button></>}>
      <div className="col gap12">
        <p className="mu">You’ll sign in with {provider === 'gmail' ? 'Google' : 'Microsoft'} and allow ManthanHR to read this mailbox. It can’t send, change or delete anything, and you can disconnect it here at any time.</p>
        <label className="f">Name<input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} /></label>
        <label className="f">{provider === 'gmail' ? 'Label to read (empty reads all mail)' : 'Folder to read (empty reads the inbox)'}<input value={f.folder} onChange={(e) => setF({ ...f, folder: e.target.value })} placeholder={provider === 'gmail' ? 'Careers' : 'Applicants'} /></label>
        <label className="f">Add applicants to<select value={f.job_id} onChange={(e) => setF({ ...f, job_id: e.target.value })}><option value="">Any job (match by subject)</option>{jobs.map((j) => <option key={j.id} value={j.id}>{j.title}</option>)}</select></label>
      </div>
    </Dialog>
  );
}

/** After signing in, the same admin confirms which mailbox to connect. */
function FinishMailSignin({ id, jobName, onDone }: { id: string; jobName: (id: string | null) => string; onDone: () => void }) {
  const nav = useNavigate();
  const info = useLoad(() => api.get<{ provider: string; account_email: string; name: string; job_id: string | null; folder: string }>(`/intake/mail-signin/${id}`), [id]);
  const { run, busy } = useAction();
  const close = () => nav('/intake', { replace: true });
  return (
    <Dialog title="Connect this mailbox?" onClose={close} footer={<><button className="btn s" onClick={close}>Cancel</button><button className="btn" disabled={busy || !info.data} onClick={() => run(async () => { await api.post(`/intake/mail-signin/${id}/finish`); onDone(); close(); }, 'Mailbox connected')}>Connect</button></>}>
      {info.error ? <ErrorNote error={info.error} /> : !info.data ? <Loading /> : (
        <p>ManthanHR will read new mail with attachments in <span className="strong">{info.data.account_email}</span>{info.data.folder ? ` (${info.data.folder})` : ''} and add applicants to {jobName(info.data.job_id)}.</p>
      )}
    </Dialog>
  );
}
