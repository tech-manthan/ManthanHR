// Employee referrals: your own link, referring a friend, and (for admins)
// every referral with its bonus.
import { useState } from 'react';
import { api } from '../api';
import { useSession } from '../session';
import { CopyButton, Empty, ErrorNote, Loading, PageHead, useAction, useLoad } from '../components/ui';
import { fmt } from '../util';
import { rupees } from './Reports';
import type { Job } from '../types';

interface Ref { id: string; candidate: string; job: string | null; stage: string | null; how: string; bonus_amount: number; bonus_status: string; bonus_due_on: string | null; referred_by: string | null; created_at: string }
const BONUS: Record<string, string> = { none: '', waiting: 'Bonus waiting', due: 'Bonus due', paid: 'Bonus paid', not_due: 'No bonus' };

export default function Referrals() {
  const { can } = useSession();
  const me = useLoad(() => api.get<{ code: string; careers_link: string; bonus_amount: number; bonus_after_days: number; referrals: Ref[] }>('/referrals/me'), []);
  const all = useLoad(async () => (can('admin') ? (await api.get<{ referrals: Ref[] }>('/referrals')).referrals : []), []);
  const jobs = useLoad(() => api.get<Job[]>('/jobs').catch(() => []), []);
  const { run, busy } = useAction();
  if (me.loading && !me.data) return <main className="page"><Loading /></main>;
  if (!me.data) return <main className="page"><ErrorNote error={me.error} retry={me.reload} /></main>;
  const d = me.data;
  return (
    <main className="page">
      <PageHead title="Referrals" sub={d.bonus_amount > 0 ? `Refer people you know. A hire earns a ${rupees(d.bonus_amount)} bonus, due ${d.bonus_after_days} days after they join.` : 'Refer people you know for open jobs.'} />
      <section className="card col gap8">
        <h2 className="h3">Your referral link</h2>
        <p className="mu small">Share it with friends. When someone new applies through it, the referral is yours.</p>
        <div className="row wrap"><span className="code grow">{d.careers_link}</span><CopyButton text={d.careers_link} /></div>
      </section>
      <ReferFriend jobs={(jobs.data || []).filter((j) => j.status === 'open')} onDone={me.reload} />
      <section className="card col gap8">
        <h2 className="h3">Your referrals</h2>
        {!d.referrals.length ? <Empty>None yet.</Empty> : <List rows={d.referrals} />}
      </section>
      {can('admin') && (
        <section className="card col gap8">
          <h2 className="h3">Everyone's referrals</h2>
          <p className="mu small">ManthanHR records bonuses; pay them through payroll and mark them paid here.</p>
          {!all.data?.length ? <Empty>None yet.</Empty> : (
            <div className="list">{all.data.map((r) => (
              <div key={r.id} className="row wrap">
                <span className="grow">{r.candidate} <span className="mu small">{[r.job, r.stage, r.referred_by ? `by ${r.referred_by}` : null, BONUS[r.bonus_status], r.bonus_due_on ? `due ${fmt.date(r.bonus_due_on)}` : null].filter(Boolean).join(' · ')}</span></span>
                {(r.bonus_status === 'due' || r.bonus_status === 'waiting') && <button className="btn s sm" disabled={busy} onClick={() => run(async () => { await api.post(`/referrals/${r.id}/paid`); all.reload(); }, 'Marked paid')}>Mark paid</button>}
                {r.bonus_status !== 'paid' && r.bonus_status !== 'not_due' && <button className="btn link sm" disabled={busy} onClick={() => run(async () => { await api.post(`/referrals/${r.id}/not-due`); all.reload(); })}>No bonus</button>}
              </div>
            ))}</div>
          )}
        </section>
      )}
    </main>
  );
}

function List({ rows }: { rows: Ref[] }) {
  return <div className="list">{rows.map((r) => <div key={r.id} className="row"><span className="grow">{r.candidate} <span className="mu small">{[r.job, r.stage, BONUS[r.bonus_status]].filter(Boolean).join(' · ')}</span></span><span className="mu small">{fmt.date(r.created_at)}</span></div>)}</div>;
}

function ReferFriend({ jobs, onDone }: { jobs: Job[]; onDone: () => void }) {
  const [f, setF] = useState({ job_id: '', name: '', email: '', phone: '' });
  const [file, setFile] = useState<File | null>(null);
  const [agreed, setAgreed] = useState(false);
  const [msg, setMsg] = useState<string | null>(null);
  const { run, busy } = useAction();
  if (!jobs.length) return null;
  return (
    <section className="card col gap8">
      <h2 className="h3">Refer a friend</h2>
      <form className="col gap8" onSubmit={(e) => { e.preventDefault(); run(async () => {
        const fd = new FormData(); Object.entries(f).forEach(([k, v]) => fd.append(k, v)); if (agreed) fd.append('candidate_agreed', 'true'); if (file) fd.append('resume', file);
        const r = await api.post<{ message: string }>('/referrals/refer', fd); setMsg(r.message); setF({ job_id: f.job_id, name: '', email: '', phone: '' }); setFile(null); setAgreed(false); onDone();
      }); }}>
        <select className="in" required value={f.job_id} onChange={(e) => setF({ ...f, job_id: e.target.value })} aria-label="Job"><option value="">Pick the job</option>{jobs.map((j) => <option key={j.id} value={j.id}>{j.title}</option>)}</select>
        <div className="row wrap">
          <input className="in grow" required placeholder="Friend's name" value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} aria-label="Friend's name" />
          <input className="in grow" type="email" placeholder="Email" value={f.email} onChange={(e) => setF({ ...f, email: e.target.value })} aria-label="Email" />
          <input className="in grow" type="tel" placeholder="Phone" value={f.phone} onChange={(e) => setF({ ...f, phone: e.target.value })} aria-label="Phone" />
        </div>
        <input type="file" required accept=".pdf,.docx,.doc,.rtf,.txt,.png,.jpg,.jpeg,.webp" onChange={(e) => setFile(e.target.files?.[0] || null)} aria-label="Resume" />
        <label className="check"><input type="checkbox" checked={agreed} onChange={(e) => setAgreed(e.target.checked)} />My friend agreed to be referred and to share their resume</label>
        <button className="btn s" style={{ alignSelf: 'flex-start' }} disabled={busy || !agreed}>Refer</button>
        {msg && <p className="small">{msg}</p>}
      </form>
    </section>
  );
}
