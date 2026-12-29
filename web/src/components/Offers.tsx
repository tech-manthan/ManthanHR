// Offer letters for one application: draft from a template, approval,
// Send (to the e-signature service, or a private link HR sends on) and the
// candidate's answer.
import { useState } from 'react';
import { api } from '../api';
import { useSession } from '../session';
import { CopyButton, Empty, ErrorNote, useAction, useLoad } from './ui';
import { ApprovalChain } from './Approvals';
import { fmt } from '../util';

interface Offer { id: string; fields: Record<string, string>; letter: string; status: string; blanks: string[]; with_esign: boolean; response_note: string | null; responded_at: string | null; created_at: string }
interface Tpl { id: string; name: string; body: string; blanks: string[] }

const WORD: Record<string, string> = { draft: 'Draft', pending_approval: 'Waiting for approval', approved: 'Approved, ready to send', sent: 'Sent', accepted: 'Accepted', signed: 'Signed', declined: 'Declined', withdrawn: 'Withdrawn' };

export function OfferPanel({ appId }: { appId: string }) {
  const { can } = useSession();
  const l = useLoad(() => api.get<{ feature_on: boolean; needs_approval: boolean; offers: Offer[] }>(`/applications/${appId}/offers`), [appId]);
  const t = useLoad(() => api.get<{ templates: Tpl[] }>('/offer-templates').catch(() => ({ templates: [] })), []);
  const [tpl, setTpl] = useState('');
  const [fields, setFields] = useState<Record<string, string>>({});
  const [link, setLink] = useState<string | null>(null);
  const { run, busy } = useAction();
  if (!l.data) return l.error ? <ErrorNote error={l.error} /> : null;
  if (!l.data.feature_on || !can('recruiter')) return null;
  const chosen = t.data?.templates.find((x) => x.id === tpl);
  const auto = new Set(['candidate_name', 'first_name', 'job_title', 'company', 'location', 'date']);
  return (
    <section className="card col gap16">
      <h2 className="h3">Offer letter</h2>
      {l.data.offers.length === 0 && <Empty>No offer yet.</Empty>}
      {l.data.offers.map((o) => (
        <div key={o.id} className="col gap8" style={{ borderTop: '1px solid var(--line2)', paddingTop: 12 }}>
          <span className="strong">{WORD[o.status] || o.status} <span className="mu small">· {fmt.date(o.created_at)}{o.response_note ? ` · ${o.response_note}` : ''}</span></span>
          <div className="pre note small" style={{ maxHeight: 220, overflow: 'auto' }}>{o.letter}</div>
          {o.blanks.length > 0 && o.status === 'draft' && <FillBlanks offer={o} onDone={l.reload} />}
          {(o.status === 'draft' || o.status === 'pending_approval') && l.data!.needs_approval && <ApprovalChain kind="offer" subjectId={o.id} onChange={l.reload} />}
          <div className="row wrap gap8">
            {(o.status === 'approved' || (o.status === 'draft' && !l.data!.needs_approval)) && (
              <button className="btn sm" disabled={busy || o.blanks.length > 0} onClick={() => run(async () => { const r = await api.post<{ link?: string }>(`/offers/${o.id}/send`); if (r.link) setLink(r.link); l.reload(); }, 'Offer sent')}>Send offer</button>
            )}
            {!['accepted', 'signed', 'declined', 'withdrawn'].includes(o.status) && <button className="btn link sm" disabled={busy} onClick={() => run(async () => { await api.post(`/offers/${o.id}/withdraw`); l.reload(); }, 'Withdrawn')}>Withdraw</button>}
          </div>
        </div>
      ))}
      {link && <div className="note small col gap8"><span>Send this private link to the candidate yourself. They can read the letter and accept or decline it there, for 30 days.</span><div className="row wrap"><span className="code grow">{link}</span><CopyButton text={link} /></div></div>}
      {!l.data.offers.some((o) => !['declined', 'withdrawn'].includes(o.status)) && (
        <div className="col gap8">
          {!t.data?.templates.length ? <p className="mu small">An admin adds offer templates in Settings.</p> : <>
            <select className="in" value={tpl} onChange={(e) => { setTpl(e.target.value); setFields({}); }} aria-label="Offer template">
              <option value="">Pick a template</option>{t.data.templates.map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
            </select>
            {chosen && chosen.blanks.filter((b) => !auto.has(b)).map((b) => (
              <label key={b} className="f">{b.replace(/_/g, ' ')}<input value={fields[b] || ''} onChange={(e) => setFields({ ...fields, [b]: e.target.value })} /></label>
            ))}
            <button className="btn s sm" style={{ alignSelf: 'flex-start' }} disabled={busy || !tpl}
              onClick={() => run(async () => { await api.post(`/applications/${appId}/offers`, { template_id: tpl, fields }); setTpl(''); l.reload(); }, 'Offer drafted')}>Draft offer</button>
          </>}
        </div>
      )}
    </section>
  );
}

function FillBlanks({ offer, onDone }: { offer: Offer; onDone: () => void }) {
  const [f, setF] = useState<Record<string, string>>({});
  const { run, busy } = useAction();
  return (
    <div className="col gap8">
      <span className="small">Fill in the blanks:</span>
      {offer.blanks.map((b) => <label key={b} className="f">{b.replace(/_/g, ' ')}<input value={f[b] || ''} onChange={(e) => setF({ ...f, [b]: e.target.value })} /></label>)}
      <button className="btn s sm" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={() => run(async () => { await api.patch(`/offers/${offer.id}`, { fields: f }); onDone(); }, 'Saved')}>Save</button>
    </div>
  );
}

/** Settings: offer templates and the e-signature service. */
export function OfferSettings() {
  const { flag } = useSession();
  const t = useLoad(() => api.get<{ templates: Tpl[] }>('/offer-templates'), []);
  const e = useLoad(() => api.get<{ connected: boolean; provider: string | null; endpoint: string | null; callback_url: string }>('/esign'), []);
  const [f, setF] = useState({ name: '', body: 'Dear {{candidate_name}},\n\nWe are pleased to offer you the role of {{job_title}} at {{company}}, with a yearly CTC of ₹{{ctc}}, starting on {{joining_date}}.\n\nPlease accept by {{reply_by}}.\n\nRegards,\n{{signatory}}' });
  const [es, setEs] = useState({ provider: 'leegality', endpoint: '', api_key: '' });
  const [secret, setSecret] = useState<string | null>(null);
  const { run, busy } = useAction();
  if (flag('offers.letters') === false) return null;
  return (
    <section className="card col gap16" style={{ maxWidth: 720 }}>
      <h2 className="h3">Offer letters</h2>
      {(t.data?.templates || []).map((x) => (
        <div key={x.id} className="row"><span className="grow">{x.name} <span className="mu small">blanks: {x.blanks.join(', ') || 'none'}</span></span>
          <button className="btn link sm" disabled={busy} onClick={() => run(async () => { await api.del(`/offer-templates/${x.id}`); t.reload(); }, 'Removed')}>Remove</button></div>
      ))}
      <label className="f">Template name<input value={f.name} onChange={(ev) => setF({ ...f, name: ev.target.value })} placeholder="Standard offer" /></label>
      <label className="f">Letter<textarea rows={9} value={f.body} onChange={(ev) => setF({ ...f, body: ev.target.value })} /><span className="hint">Blanks look like {'{{ctc}}'}. candidate_name, first_name, job_title, company, location and date fill themselves.</span></label>
      <button className="btn s" style={{ alignSelf: 'flex-start' }} disabled={busy || !f.name.trim()} onClick={() => run(async () => { await api.post('/offer-templates', f); setF({ ...f, name: '' }); t.reload(); }, 'Template saved')}>Save template</button>
      <h3 className="h3">E-signature service</h3>
      <p className="mu small">{e.data?.connected ? `Connected: ${e.data.provider} at ${e.data.endpoint}.` : 'Not connected. Without one, the app makes a private link where the candidate accepts by typing their name.'} Leegality and DocuSign each need your own account; ManthanHR sends one simple request that a small adapter (such as an n8n workflow) passes to the service.</p>
      <div className="row wrap">
        <select className="in" style={{ width: 'auto' }} value={es.provider} onChange={(ev) => setEs({ ...es, provider: ev.target.value })} aria-label="Service"><option value="leegality">Leegality</option><option value="docusign">DocuSign</option><option value="webhook">Webhook</option></select>
        <input className="in grow" placeholder="https:// address" value={es.endpoint} onChange={(ev) => setEs({ ...es, endpoint: ev.target.value })} aria-label="Address" />
        <input className="in" type="password" autoComplete="off" placeholder="Key" value={es.api_key} onChange={(ev) => setEs({ ...es, api_key: ev.target.value })} aria-label="Key" />
        <button className="btn s" disabled={busy || !es.endpoint} onClick={() => run(async () => { const r = await api.put<{ callback_secret: string }>('/esign', es); setSecret(r.callback_secret); e.reload(); }, 'Connected')}>Connect</button>
        {e.data?.connected && <button className="btn link" disabled={busy} onClick={() => run(async () => { await api.del('/esign'); e.reload(); }, 'Disconnected')}>Disconnect</button>}
      </div>
      {secret && e.data && <div className="note small col gap8"><span>The service (or adapter) reports back to this address, signing each call with this secret (shown only now):</span><div className="row wrap"><span className="code grow">{e.data.callback_url}</span><CopyButton text={e.data.callback_url} /></div><div className="row wrap"><span className="code grow">{secret}</span><CopyButton text={secret} /></div></div>}
    </section>
  );
}
