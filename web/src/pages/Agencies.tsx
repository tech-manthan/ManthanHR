// Recruitment agencies: who they are, which jobs they see, and whom they
// put forward. Agencies sign in to their own portal at /agency.
import { useState } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api';
import { useSession } from '../session';
import { CopyButton, Dialog, Empty, ErrorNote, Loading, PageHead, Toggle, useAction, useLoad } from '../components/ui';
import { fmt } from '../util';
import type { Job } from '../types';

interface AgencyUser { id: string; email: string; name: string; active: boolean; joined: boolean }
interface Agency { id: string; name: string; contact_email: string; fee_terms: string; ownership_days: number; active: boolean; submissions: number; job_ids: string[]; users: AgencyUser[] }
interface Submission { candidate_id: string; name: string; job: string | null; stage: string | null; submitted_by: string | null; claimed_at: string; owned_until: string }

export default function Agencies() {
  const { can } = useSession();
  const l = useLoad(() => api.get<{ feature_on: boolean; agencies: Agency[] }>('/agencies'), []);
  const jobs = useLoad(() => api.get<Job[]>('/jobs'), []);
  const [adding, setAdding] = useState(false);
  const [open, setOpen] = useState<string | null>(null);
  if (l.loading && !l.data) return <main className="page"><Loading /></main>;
  if (!l.data) return <main className="page"><ErrorNote error={l.error} retry={l.reload} /></main>;
  const portal = `${window.location.origin}/agency/login`;
  return (
    <main className="page">
      <PageHead title="Agencies" sub="Share jobs with recruitment agencies and see whom they put forward.">
        {can('admin') && l.data.feature_on && <button className="btn" onClick={() => setAdding(true)}>Add agency</button>}
      </PageHead>
      {!l.data.feature_on && <div className="note">Turn on "agency.portal" in Feature flags to let agencies sign in.</div>}
      {l.data.feature_on && <p className="mu small">Agencies sign in at <span className="code">{portal}</span> with your company's address name.</p>}
      {l.data.agencies.length === 0 ? <Empty>No agencies yet.</Empty> : l.data.agencies.map((a) => (
        <AgencyCard key={a.id} a={a} jobs={jobs.data || []} expanded={open === a.id} onToggle={() => setOpen(open === a.id ? null : a.id)} onChange={l.reload} />
      ))}
      {adding && <AddAgency onClose={() => setAdding(false)} onDone={() => { setAdding(false); l.reload(); }} />}
    </main>
  );
}

function AddAgency({ onClose, onDone }: { onClose: () => void; onDone: () => void }) {
  const [f, setF] = useState({ name: '', contact_email: '', fee_terms: '', ownership_days: 90 });
  const { run, busy } = useAction();
  return (
    <Dialog title="Add an agency" onClose={onClose} footer={<button className="btn" disabled={busy || !f.name.trim()} onClick={() => run(async () => { await api.post('/agencies', f); onDone(); }, 'Agency added')}>Add agency</button>}>
      <label className="f">Agency name<input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} /></label>
      <label className="f">Contact email<input type="email" value={f.contact_email} onChange={(e) => setF({ ...f, contact_email: e.target.value })} /></label>
      <label className="f">Fee terms (for your records)<input value={f.fee_terms} onChange={(e) => setF({ ...f, fee_terms: e.target.value })} placeholder="8.33% of first-year CTC" /></label>
      <label className="f">Days an agency owns a new candidate<input type="number" min={0} max={730} value={f.ownership_days} onChange={(e) => setF({ ...f, ownership_days: Number(e.target.value) })} /></label>
    </Dialog>
  );
}

function AgencyCard({ a, jobs, expanded, onToggle, onChange }: { a: Agency; jobs: Job[]; expanded: boolean; onToggle: () => void; onChange: () => void }) {
  const { can } = useSession();
  const { run, busy } = useAction();
  const [shared, setShared] = useState<string[]>(a.job_ids);
  const [inv, setInv] = useState({ email: '', name: '' });
  const [link, setLink] = useState<string | null>(null);
  const subs = useLoad(async () => (expanded ? (await api.get<{ submissions: Submission[] }>(`/agencies/${a.id}/submissions`)).submissions : []), [expanded, a.id]);
  const openJobs = jobs.filter((j) => j.status === 'open');
  return (
    <section className="card col gap16">
      <div className="row wrap">
        <span className="grow col" style={{ gap: 2 }}>
          <span className="strong">{a.name}{!a.active && <span className="bd" style={{ marginLeft: 8 }}>Switched off</span>}</span>
          <span className="mu small">{[a.contact_email, a.fee_terms, `owns new candidates for ${a.ownership_days} days`, `${a.submissions} put forward`].filter(Boolean).join(' · ')}</span>
        </span>
        {can('admin') && <Toggle label="Agency can sign in" on={a.active} disabled={busy} onChange={(v) => run(async () => { await api.patch(`/agencies/${a.id}`, { active: v }); onChange(); })} />}
        <button className="btn s sm" onClick={onToggle}>{expanded ? 'Close' : 'Open'}</button>
      </div>
      {expanded && <>
        <div className="col gap8">
          <span className="ov">Jobs this agency sees</span>
          {openJobs.length === 0 ? <span className="mu small">No open jobs.</span> : openJobs.map((j) => (
            <label key={j.id} className="check"><input type="checkbox" disabled={!can('recruiter')} checked={shared.includes(j.id)} onChange={(e) => setShared(e.target.checked ? [...shared, j.id] : shared.filter((x) => x !== j.id))} />{j.title}</label>
          ))}
          {can('recruiter') && <button className="btn s sm" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={() => run(async () => { await api.put(`/agencies/${a.id}/jobs`, { job_ids: shared }); onChange(); }, 'Shared jobs saved')}>Save shared jobs</button>}
        </div>
        <div className="col gap8">
          <span className="ov">People at the agency</span>
          {a.users.map((u) => (
            <div key={u.id} className="row wrap">
              <span className="grow">{u.name} <span className="mu small">{u.email}{!u.active ? ' · removed' : u.joined ? '' : ' · invited'}</span></span>
              {can('admin') && u.active && <button className="btn link sm" disabled={busy} onClick={() => run(async () => { await api.del(`/agencies/${a.id}/users/${u.id}`); onChange(); }, 'Removed')}>Remove</button>}
            </div>
          ))}
          {can('admin') && (
            <form className="row wrap" onSubmit={(e) => { e.preventDefault(); run(async () => { const r = await api.post<{ invite_url: string }>(`/agencies/${a.id}/users`, inv); setLink(r.invite_url); setInv({ email: '', name: '' }); onChange(); }); }}>
              <input className="in grow" placeholder="Name" value={inv.name} onChange={(e) => setInv({ ...inv, name: e.target.value })} aria-label="Name" />
              <input className="in grow" type="email" placeholder="Email" value={inv.email} onChange={(e) => setInv({ ...inv, email: e.target.value })} aria-label="Email" />
              <button className="btn s sm" disabled={busy || !inv.email || !inv.name}>Make invite link</button>
            </form>
          )}
          {link && <div className="note small col gap8"><span>Send this link to them yourself. It works once, for 7 days, and isn't shown again.</span><div className="row wrap"><span className="code grow">{link}</span><CopyButton text={link} /></div></div>}
        </div>
        <div className="col gap8">
          <span className="ov">Put forward</span>
          {!subs.data?.length ? <span className="mu small">No one yet.</span> : (
            <div className="list">{subs.data.map((s) => (
              <Link key={s.candidate_id + s.claimed_at} to={`/candidates/${s.candidate_id}`} className="row wrap" style={{ color: 'var(--text)' }}>
                <span className="grow">{s.name} <span className="mu small">{[s.job, s.stage, s.submitted_by ? `by ${s.submitted_by}` : null, `on ${fmt.date(s.claimed_at)}`, `theirs until ${fmt.date(s.owned_until)}`].filter(Boolean).join(' · ')}</span></span>
              </Link>
            ))}</div>
          )}
        </div>
        {can('admin') && <button className="btn link sm" style={{ alignSelf: 'flex-start', color: 'var(--red)' }} disabled={busy}
          onClick={() => { if (window.confirm(`Delete ${a.name}? Their record of whom they put forward goes too.`)) run(async () => { await api.del(`/agencies/${a.id}`); onChange(); }, 'Deleted'); }}>Delete agency</button>}
      </>}
    </section>
  );
}
