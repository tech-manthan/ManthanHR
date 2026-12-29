// Settings for the business side: the company's brand (logo, careers
// address) and the link to its HR system.
import { useState } from 'react';
import { api, request } from '../api';
import { useSession } from '../session';
import { ErrorNote, Toggle, useAction, useLoad } from './ui';
import { fmt } from '../util';

export function BrandingSettings() {
  const b = useLoad(() => api.get<{ feature_on: boolean; logo_url: string | null; careers_domain: string | null; hide_powered_by: boolean; server_host: string | null }>('/branding'), []);
  const [domain, setDomain] = useState<string | null>(null);
  const { run, busy } = useAction();
  if (!b.data) return b.error ? <ErrorNote error={b.error} /> : null;
  const d = b.data;
  return (
    <section className="card col gap8" style={{ maxWidth: 720 }}>
      <h2 className="h3">Your brand</h2>
      {!d.feature_on ? <p className="mu small">Your own logo, careers address and a careers page without the ManthanHR name come with the Enterprise plan.</p> : <>
        <div className="row wrap gap8">
          {d.logo_url && <img src={d.logo_url} alt="Your logo" style={{ height: 40, maxWidth: 160, objectFit: 'contain' }} />}
          <label className="btn s sm">Upload logo<input type="file" accept="image/png,image/jpeg,image/webp" hidden onChange={(e) => {
            const f = e.target.files?.[0]; if (!f) return;
            const fd = new FormData(); fd.append('logo', f);
            run(async () => { await request('POST', '/branding/logo', fd); b.reload(); }, 'Logo saved');
          }} /></label>
          <span className="mu small">PNG, JPEG or WebP, under 512 KB.</span>
        </div>
        <label className="f">Careers address<input placeholder="careers.yourcompany.com" value={domain ?? d.careers_domain ?? ''} onChange={(e) => setDomain(e.target.value)} />
          <span className="hint">Point this name at {d.server_host || 'this server'} with a CNAME record at your domain provider. The server's operator gives it a certificate.</span></label>
        <div className="row"><Toggle label="Hide the ManthanHR name" on={d.hide_powered_by} disabled={busy} onChange={(v) => run(async () => { await api.put('/branding', { hide_powered_by: v }); b.reload(); })} /><span>Hide "Hiring with ManthanHR" on your careers pages</span></div>
        <button className="btn s" style={{ alignSelf: 'flex-start' }} disabled={busy || domain === null} onClick={() => run(async () => { await api.put('/branding', { careers_domain: domain }); setDomain(null); b.reload(); }, 'Saved')}>Save address</button>
      </>}
    </section>
  );
}

export function HrisSettings() {
  const { flag } = useSession();
  const h = useLoad(() => api.get<{ feature_on: boolean; connected: boolean; provider: string | null; endpoint: string | null; last_sync_at: string | null; sent: { status: string; count: number }[] }>('/hris'), []);
  const [f, setF] = useState({ provider: 'keka', endpoint: '', api_key: '' });
  const { run, busy } = useAction();
  if (flag('integrations.hris') === false || !h.data) return null;
  const d = h.data;
  return (
    <section className="card col gap8" style={{ maxWidth: 720 }}>
      <h2 className="h3">HR system</h2>
      <p className="mu small">{d.connected ? `Connected: ${d.provider} at ${d.endpoint}.${d.last_sync_at ? ` Departments and managers brought in ${fmt.dateTime(d.last_sync_at)}.` : ''}${d.sent.length ? ` Hand-overs: ${d.sent.map((s) => `${s.count} ${s.status}`).join(', ')}.` : ''}` : 'When someone is moved to Hired, ManthanHR can send them to Keka, Zoho People or Darwinbox so their employee record starts there. You need API access from your HR system; a small adapter (such as an n8n workflow) passes the request on.'}</p>
      <div className="row wrap">
        <select className="in" style={{ width: 'auto' }} value={f.provider} onChange={(e) => setF({ ...f, provider: e.target.value })} aria-label="HR system"><option value="keka">Keka</option><option value="zoho_people">Zoho People</option><option value="darwinbox">Darwinbox</option><option value="webhook">Webhook</option></select>
        <input className="in grow" placeholder="https:// address" value={f.endpoint} onChange={(e) => setF({ ...f, endpoint: e.target.value })} aria-label="Address" />
        <input className="in" type="password" autoComplete="off" placeholder="Key" value={f.api_key} onChange={(e) => setF({ ...f, api_key: e.target.value })} aria-label="Key" />
        <button className="btn s" disabled={busy || !f.endpoint} onClick={() => run(async () => { await api.put('/hris', f); h.reload(); }, 'Connected')}>Connect</button>
        {d.connected && <button className="btn s" disabled={busy} onClick={() => run(async () => { await api.post('/hris/sync'); h.reload(); }, 'Brought in departments and managers')}>Bring in departments</button>}
        {d.connected && <button className="btn link" disabled={busy} onClick={() => run(async () => { await api.del('/hris'); h.reload(); }, 'Disconnected')}>Disconnect</button>}
      </div>
    </section>
  );
}
