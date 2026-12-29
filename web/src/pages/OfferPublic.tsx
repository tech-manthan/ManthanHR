// The candidate's view of an offer letter, from the private link HR sent.
import { useEffect, useState } from 'react';
import { request } from '../api';
import { ErrorNote, Loading } from '../components/ui';
import { LangSwitch, useT } from '../i18n';

export default function OfferPublic() {
  const { t } = useT();
  // The token is after #, which browsers never send to a server.
  const [token] = useState(() => window.location.hash.slice(1));
  const [d, setD] = useState<{ company: string; brand_color: string; letter: string; status: string } | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [name, setName] = useState('');
  const [note, setNote] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (!token) { setErr(t('link_incomplete')); return; }
    history.replaceState(null, '', window.location.pathname);
    request('POST', '/public/offer', { token }, { auth: false }).then(setD).catch((e) => setErr(e.message));
  }, [token]);
  const answer = async (accept: boolean) => {
    setBusy(true); setErr(null);
    try { const r = await request<{ status: string }>('POST', '/public/offer/respond', { token, accept, full_name: name, note }, { auth: false }); setD(d && { ...d, status: r.status }); }
    catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };
  if (!d) return <div className="public"><main className="page" style={{ maxWidth: 760, margin: '0 auto' }}>{err ? <ErrorNote error={err} /> : <Loading />}</main></div>;
  return (
    <div className="public">
      <main className="page" style={{ maxWidth: 760, margin: '0 auto' }}>
        <div className="row"><h1 className="h2 grow" style={{ color: d.brand_color }}>{t('offer_from', { company: d.company })}</h1><LangSwitch /></div>
        <div className="card pre">{d.letter}</div>
        {d.status === 'sent' ? (
          <section className="card col gap8">
            <label className="f">{t('type_name')}<input value={name} onChange={(e) => setName(e.target.value)} autoComplete="name" /></label>
            <label className="f">{t('note_optional')}<textarea rows={2} value={note} onChange={(e) => setNote(e.target.value)} /></label>
            <ErrorNote error={err} />
            <div className="row gap8">
              <button className="btn" disabled={busy || name.trim().length < 2} onClick={() => answer(true)}>{t('accept_offer')}</button>
              <button className="btn s" disabled={busy} onClick={() => answer(false)}>{t('decline')}</button>
            </div>
          </section>
        ) : <p className="card">{t(d.status === 'accepted' || d.status === 'signed' ? 'offer_accepted' : d.status === 'declined' ? 'offer_declined' : 'offer_closed')}</p>}
      </main>
    </div>
  );
}
