import { useState } from 'react';
import { api, token } from '../api';
import { useSession } from '../session';
import { ErrorNote, PageHead, useLoad } from '../components/ui';
import { WhatsAppSettings } from '../components/WhatsApp';
import { BoardAccounts } from '../components/JobBoards';
import { OfferSettings } from '../components/Offers';
import { BgvSettings } from '../components/CandidateExtras';
import { BrandingSettings, HrisSettings } from '../components/Business';
import { TwoStepSettings } from '../components/TwoStep';
import { CalendarSettings } from '../components/Calendar';
import type { Org } from '../types';

export default function Settings() {
  const { boot, can, refresh } = useSession();
  return (
    <main className="page">
      <PageHead title="Settings" sub={boot ? `Signed in as ${boot.user.name} (${boot.user.email})` : undefined} />
      <Password />
      <TwoStepSettings />
      <CalendarSettings />
      {can('admin') && <Company onSaved={refresh} />}
      {can('admin') && <WhatsAppSettings />}
      {can('admin') && <BoardAccounts />}
      {can('admin') && <OfferSettings />}
      {can('admin') && <BgvSettings />}
      {can('admin') && <BrandingSettings />}
      {can('admin') && <HrisSettings />}
    </main>
  );
}

function Password() {
  const [f, setF] = useState({ current: '', next: '', again: '' });
  const [err, setErr] = useState<string | null>(null);
  const [ok, setOk] = useState(false);
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setErr(null); setOk(false);
    if (f.next !== f.again) { setErr("The two new passwords don't match."); return; }
    setBusy(true);
    try {
      const remember = !!localStorage.getItem('manthanhr.token');
      const r = await api.post<{ token: string }>('/auth/password', { current: f.current, new: f.next });
      if (r?.token) token.set(r.token, remember);
      setOk(true); setF({ current: '', next: '', again: '' }); }
    catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };
  return (
    <section className="card col gap16" style={{ maxWidth: 520 }}>
      <h2 className="h3">Change your password</h2>
      <label className="f">Current password<input type="password" autoComplete="current-password" value={f.current} onChange={(e) => setF({ ...f, current: e.target.value })} /></label>
      <label className="f">New password<input type="password" autoComplete="new-password" value={f.next} onChange={(e) => setF({ ...f, next: e.target.value })} /><span className="hint">At least 10 characters.</span></label>
      <label className="f">New password again<input type="password" autoComplete="new-password" value={f.again} onChange={(e) => setF({ ...f, again: e.target.value })} /></label>
      <ErrorNote error={err} />
      {ok && <div className="note ok">Your password is changed. Other devices are signed out.</div>}
      <button className="btn" style={{ alignSelf: 'flex-start' }} disabled={busy || !f.current || !f.next} onClick={save}>{busy ? 'Saving…' : 'Change password'}</button>
    </section>
  );
}

function Company({ onSaved }: { onSaved: () => void }) {
  const org = useLoad(() => api.get<Org>('/org'), []);
  const [f, setF] = useState<Partial<Org> | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [ok, setOk] = useState(false);
  const [busy, setBusy] = useState(false);
  const v = f || org.data;
  if (!v) return <ErrorNote error={org.error} retry={org.reload} />;
  const set = (k: keyof Org, val: unknown) => { setOk(false); setF({ ...v, [k]: val }); };
  const save = async () => {
    setBusy(true); setErr(null); setOk(false);
    try {
      await api.patch('/org', { name: v.name, privacy_email: v.privacy_email, retention_days: Number(v.retention_days), consent_text: v.consent_text, brand_color: v.brand_color, about: v.about });
      setOk(true); org.reload(); onSaved();
    } catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };
  return (
    <section className="card col gap16" style={{ maxWidth: 720 }}>
      <h2 className="h3">Company</h2>
      <label className="f">Company name<input value={v.name || ''} onChange={(e) => set('name', e.target.value)} /></label>
      <label className="f">About the company<textarea rows={3} value={v.about || ''} onChange={(e) => set('about', e.target.value)} /><span className="hint">Shown on your careers page.</span></label>
      <div className="row wrap">
        <label className="f grow">Brand colour<span className="row gap8"><input type="color" value={v.brand_color || '#4F46E5'} onChange={(e) => set('brand_color', e.target.value)} style={{ width: 48, padding: 2 }} /><input value={v.brand_color || ''} onChange={(e) => set('brand_color', e.target.value)} /></span></label>
        <label className="f grow">Privacy contact email<input type="email" value={v.privacy_email || ''} onChange={(e) => set('privacy_email', e.target.value)} /></label>
      </div>
      <label className="f">Keep candidate data for (days)<input type="number" min={30} value={v.retention_days ?? 365} onChange={(e) => set('retention_days', e.target.value)} style={{ maxWidth: 160 }} /><span className="hint">Between 30 and 3650 days. Automatic erasing after this time comes in a later version.</span></label>
      <label className="f">Privacy note applicants agree to<textarea rows={4} value={v.consent_text || ''} onChange={(e) => set('consent_text', e.target.value)} /></label>
      <ErrorNote error={err} />
      {ok && <div className="note ok">Saved.</div>}
      <button className="btn" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={save}>{busy ? 'Saving…' : 'Save company settings'}</button>
    </section>
  );
}
