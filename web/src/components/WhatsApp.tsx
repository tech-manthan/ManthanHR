// WhatsApp, through the company's own WhatsApp Business number. HR sends
// each message by pressing Send; nothing goes on its own.
import { useState } from 'react';
import { api } from '../api';
import { CopyButton, ErrorNote, useAction, useLoad } from './ui';
import { fmt } from '../util';

interface Msg { id: string; direction: 'in' | 'out'; kind: string; body: string; status: string; error: string | null; at: string }
interface Thread { feature_on: boolean; connected: boolean; number: string | null; opt_in: boolean; opt_in_at: string | null; opt_in_how: string | null; reply_window_open: boolean; messages: Msg[] }

export function WhatsAppPanel({ candidateId }: { candidateId: string }) {
  const t = useLoad(() => api.get<Thread>(`/candidates/${candidateId}/whatsapp`), [candidateId]);
  const [how, setHow] = useState('');
  const [tpl, setTpl] = useState({ name: '', language: 'en', params: '' });
  const [text, setText] = useState('');
  const { run, busy } = useAction();
  if (!t.data) return t.error ? <section className="card"><ErrorNote error={t.error} /></section> : null;
  const d = t.data;
  if (!d.feature_on) return null;
  const sendTpl = () => run(async () => {
    await api.post(`/candidates/${candidateId}/whatsapp`, { template: { name: tpl.name.trim(), language: tpl.language.trim(), params: tpl.params ? tpl.params.split('|').map((p) => p.trim()) : [] } });
    t.reload();
  }, 'Sent on WhatsApp');
  return (
    <section className="card col gap16">
      <h2 className="h3">WhatsApp</h2>
      {!d.connected ? <p className="mu">An admin connects your WhatsApp Business number in Settings.</p>
        : !d.number ? <p className="mu">This person has no phone number WhatsApp can use.</p> : <>
        <p className="mu small">
          {d.opt_in ? `Agreed to WhatsApp messages${d.opt_in_how ? `: ${d.opt_in_how}` : ''}${d.opt_in_at ? ` (${fmt.date(d.opt_in_at)})` : ''}.` : "Hasn't agreed to WhatsApp messages yet."}
          {d.reply_window_open ? ' They wrote in the last 24 hours, so you can reply in your own words.' : ''}
        </p>
        {!d.opt_in && (
          <div className="col gap8">
            <label className="f">How did they agree?<input value={how} onChange={(e) => setHow(e.target.value)} placeholder="Said yes on the phone on 3 Jan" /></label>
            <button className="btn s sm" style={{ alignSelf: 'flex-start' }} disabled={busy || !how.trim()} onClick={() => run(async () => { await api.put(`/candidates/${candidateId}/whatsapp/consent`, { opt_in: true, how }); setHow(''); t.reload(); }, 'Recorded')}>Record agreement</button>
          </div>
        )}
        {d.opt_in && (
          <div className="col gap8">
            <span className="ov">Send an approved template</span>
            <div className="row wrap">
              <label className="f grow">Template name<input value={tpl.name} onChange={(e) => setTpl({ ...tpl, name: e.target.value })} placeholder="interview_invite" /></label>
              <label className="f" style={{ width: 90 }}>Language<input value={tpl.language} onChange={(e) => setTpl({ ...tpl, language: e.target.value })} /></label>
            </div>
            <label className="f">Fill-ins, in order, split by |<input value={tpl.params} onChange={(e) => setTpl({ ...tpl, params: e.target.value })} placeholder="Ravi | Monday 11 AM" /></label>
            <div className="row wrap gap8">
              <button className="btn sm" disabled={busy || !tpl.name.trim()} onClick={sendTpl}>Send template</button>
              <button className="btn link sm" disabled={busy} onClick={() => run(async () => { await api.put(`/candidates/${candidateId}/whatsapp/consent`, { opt_in: false, how: 'turned off by HR' }); t.reload(); }, 'WhatsApp messages turned off for this person')}>They no longer agree</button>
            </div>
          </div>
        )}
        {d.reply_window_open && (
          <div className="col gap8">
            <label className="f">Reply<textarea rows={3} value={text} onChange={(e) => setText(e.target.value)} /></label>
            <button className="btn sm" style={{ alignSelf: 'flex-start' }} disabled={busy || !text.trim()} onClick={() => run(async () => { await api.post(`/candidates/${candidateId}/whatsapp`, { text }); setText(''); t.reload(); }, 'Sent on WhatsApp')}>Send reply</button>
          </div>
        )}
      </>}
      {d.messages.length > 0 && (
        <div className="timeline">{d.messages.map((m) => (
          <div key={m.id}><span>{m.direction === 'in' ? 'They wrote: ' : 'You sent: '}{m.body}</span><span className="mu small">{fmt.dateTime(m.at)} · {m.status}{m.error ? ` · ${m.error}` : ''}</span></div>
        ))}</div>
      )}
    </section>
  );
}

interface Account { feature_on: boolean; connected: boolean; phone_number_id: string | null; display_number: string | null; job_id: string | null; enabled: boolean | null; webhook_url: string }

/** Settings: the company's WhatsApp Business number. */
export function WhatsAppSettings() {
  const a = useLoad(() => api.get<Account>('/whatsapp/account'), []);
  const jobs = useLoad(() => api.get<{ id: string; title: string; status: string }[]>('/jobs').catch(() => []), []);
  const [f, setF] = useState<{ phone_number_id: string; display_number: string; access_token: string; app_secret: string; job_id: string } | null>(null);
  const [shown, setShown] = useState<string | null>(null);
  const { run, busy } = useAction();
  if (!a.data) return a.error ? <ErrorNote error={a.error} /> : null;
  const d = a.data;
  const form = f || { phone_number_id: d.phone_number_id || '', display_number: d.display_number || '', access_token: '', app_secret: '', job_id: d.job_id || '' };
  const save = (newToken = false) => run(async () => {
    const r = await api.put<{ verify_token: string | null }>('/whatsapp/account', { ...form, job_id: form.job_id || null, access_token: form.access_token || null, app_secret: form.app_secret || null, new_verify_token: newToken });
    if (r.verify_token) setShown(r.verify_token);
    setF(null); a.reload();
  }, 'Saved');
  const list = Array.isArray(jobs.data) ? jobs.data : (jobs.data as any)?.jobs || [];
  return (
    <section className="card col gap16" style={{ maxWidth: 720 }}>
      <h2 className="h3">WhatsApp</h2>
      {!d.feature_on ? <p className="mu">Turn on "outreach.whatsapp" in Feature flags to message candidates on WhatsApp and take resumes sent to your number.</p> : <>
        <p className="mu">Use your own WhatsApp Business number, from Meta's WhatsApp Business Platform (developers.facebook.com, WhatsApp, API setup). Meta may charge for template messages on your Meta account.</p>
        <div className="row wrap">
          <label className="f grow">Phone number id<input value={form.phone_number_id} onChange={(e) => setF({ ...form, phone_number_id: e.target.value })} /></label>
          <label className="f grow">Number people see<input value={form.display_number} onChange={(e) => setF({ ...form, display_number: e.target.value })} placeholder="+91 98765 43210" /></label>
        </div>
        <label className="f">Access token<input type="password" autoComplete="off" value={form.access_token} onChange={(e) => setF({ ...form, access_token: e.target.value })} placeholder={d.connected ? 'Saved. Type a new one to change it.' : ''} /></label>
        <label className="f">App secret<input type="password" autoComplete="off" value={form.app_secret} onChange={(e) => setF({ ...form, app_secret: e.target.value })} placeholder={d.connected ? 'Saved. Type a new one to change it.' : ''} /><span className="hint">Used to check that messages really come from Meta.</span></label>
        <label className="f">Resumes sent on WhatsApp go to<select className="in" value={form.job_id} onChange={(e) => setF({ ...form, job_id: e.target.value })}>
          <option value="">The talent pool (no job)</option>
          {list.map((j: any) => <option key={j.id} value={j.id}>{j.title}</option>)}
        </select></label>
        <div className="row wrap gap8">
          <button className="btn" disabled={busy} onClick={() => save()}>{d.connected ? 'Save' : 'Connect WhatsApp'}</button>
          {d.connected && <button className="btn s" disabled={busy} onClick={() => save(true)}>New verify token</button>}
          {d.connected && <button className="btn link" disabled={busy} onClick={() => run(async () => { await api.del('/whatsapp/account'); a.reload(); }, 'Disconnected')}>Disconnect</button>}
        </div>
        <div className="note small col gap8">
          <span>In Meta's console, set the webhook address to this, and subscribe to "messages":</span>
          <div className="row wrap"><span className="code grow">{d.webhook_url}</span><CopyButton text={d.webhook_url} /></div>
          {shown && <><span>Verify token (shown only now):</span><div className="row wrap"><span className="code grow">{shown}</span><CopyButton text={shown} /></div></>}
        </div>
      </>}
    </section>
  );
}
