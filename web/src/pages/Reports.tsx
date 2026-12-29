// Hiring reports: the funnel, time to hire, sources, cost per hire, where
// people are turned down, and how much interviewing each person does.
import { useState } from 'react';
import { api, qs } from '../api';
import { Empty, ErrorNote, Loading, PageHead, useAction, useLoad } from '../components/ui';
import { fmt } from '../util';
import type { Job } from '../types';

interface Report {
  days: number; applicants: number; hires: number;
  time_to_hire_days: { median: number | null; average: number | null };
  funnel: { stage: string; reached: number }[];
  by_source: { source: string; applicants: number; moved_forward: number; interviewed: number; hired: number; average_score: number | null; cost: number; cost_per_hire: number | null }[];
  costs: { total: number; per_hire: number | null };
  turned_down_at: { stage: string | null; count: number }[];
  interviewers: { user_id: string; name: string; interviews: number; scorecards: number; scorecards_missing: number }[];
  offers: { made: number; accepted: number; acceptance_rate: number | null };
}
interface Cost { id: string; source: string; job_id: string | null; amount: number; currency: string; note: string; spent_on: string }

export const rupees = (paise: number | null | undefined) => (paise == null ? '–' : `₹${Math.round(paise / 100).toLocaleString('en-IN')}`);
const SOURCE: Record<string, string> = { careers_page: 'Careers page', upload: 'Manual upload', import: 'Spreadsheet import', imap: 'Email', gmail: 'Gmail', outlook: 'Outlook', whatsapp: 'WhatsApp', agency: 'Agencies', referral: 'Referrals', form: 'Forms' };
export const sourceName = (s: string) => SOURCE[s] || (s.startsWith('job_board:') ? `Job board: ${s.slice(10)}` : s);

export default function Reports() {
  const [days, setDays] = useState(90);
  const [job, setJob] = useState('');
  const jobs = useLoad(() => api.get<Job[]>('/jobs'), []);
  const r = useLoad(() => api.get<Report>(`/analytics${qs({ days, job_id: job || undefined })}`), [days, job]);
  const d = r.data;
  const top = d ? Math.max(1, ...d.funnel.map((f) => f.reached)) : 1;
  return (
    <main className="page">
      <PageHead title="Reports" sub="How hiring is going, from what is already in ManthanHR.">
        <select className="in" style={{ width: 'auto' }} value={days} onChange={(e) => setDays(Number(e.target.value))} aria-label="Period">
          <option value={30}>Last 30 days</option><option value={90}>Last 90 days</option><option value={180}>Last 6 months</option><option value={365}>Last year</option>
        </select>
        <select className="in" style={{ width: 'auto' }} value={job} onChange={(e) => setJob(e.target.value)} aria-label="Job">
          <option value="">All jobs</option>{(jobs.data || []).map((j) => <option key={j.id} value={j.id}>{j.title}</option>)}
        </select>
      </PageHead>
      {r.loading && !d ? <Loading /> : !d ? <ErrorNote error={r.error} retry={r.reload} /> : <>
        <section className="row wrap gap16">
          <Stat label="Applicants" value={d.applicants} />
          <Stat label="Hires" value={d.hires} />
          <Stat label="Days to hire (median)" value={d.time_to_hire_days.median ?? '–'} />
          <Stat label="Cost per hire" value={rupees(d.costs.per_hire)} />
          <Stat label="Offers accepted" value={d.offers.acceptance_rate == null ? '–' : `${d.offers.acceptance_rate}%`} />
        </section>
        <section className="card col gap8">
          <h2 className="h3">Funnel</h2>
          {d.funnel.map((f) => (
            <div key={f.stage} className="row" style={{ gap: 12 }}>
              <span style={{ width: 110 }}>{f.stage}</span>
              <span className="bar grow"><span style={{ width: `${(f.reached / top) * 100}%` }} /></span>
              <span className="strong" style={{ width: 40, textAlign: 'right' }}>{f.reached}</span>
            </div>
          ))}
        </section>
        <section className="card col gap8">
          <h2 className="h3">Where people come from</h2>
          {!d.by_source.length ? <Empty>No applicants in this period.</Empty> : (
            <div style={{ overflowX: 'auto' }}><table className="tbl">
              <thead><tr><th>Source</th><th>Applicants</th><th>Moved forward</th><th>Interviewed</th><th>Hired</th><th>Average score</th><th>Spent</th><th>Per hire</th></tr></thead>
              <tbody>{d.by_source.map((s) => (
                <tr key={s.source}><td>{sourceName(s.source)}</td><td>{s.applicants}</td><td>{s.moved_forward}</td><td>{s.interviewed}</td><td>{s.hired}</td><td>{s.average_score ?? '–'}</td><td>{s.cost ? rupees(s.cost) : '–'}</td><td>{rupees(s.cost_per_hire)}</td></tr>
              ))}</tbody>
            </table></div>
          )}
        </section>
        <div className="row wrap gap16" style={{ alignItems: 'flex-start' }}>
          <section className="card col gap8 grow">
            <h2 className="h3">Turned down at</h2>
            {!d.turned_down_at.length ? <Empty>No one turned down in this period.</Empty> : d.turned_down_at.map((t) => <div key={t.stage || '-'} className="row"><span className="grow">{t.stage || 'Before any stage'}</span><span className="strong">{t.count}</span></div>)}
          </section>
          <section className="card col gap8 grow">
            <h2 className="h3">Interviewers</h2>
            {!d.interviewers.length ? <Empty>No interviews in this period.</Empty> : d.interviewers.map((i) => (
              <div key={i.user_id} className="row"><span className="grow">{i.name}</span><span className="mu small">{i.interviews} interviews · {i.scorecards} scorecards{i.scorecards_missing ? ` · ${i.scorecards_missing} missing` : ''}</span></div>
            ))}
          </section>
        </div>
        <Costs onChange={r.reload} jobs={jobs.data || []} />
      </>}
    </main>
  );
}

function Stat({ label, value }: { label: string; value: string | number }) {
  return <div className="card col" style={{ gap: 4, minWidth: 150, flex: '1 1 150px' }}><span className="mu small">{label}</span><span className="h2">{value}</span></div>;
}

function Costs({ onChange, jobs }: { onChange: () => void; jobs: Job[] }) {
  const l = useLoad(() => api.get<{ costs: Cost[] }>('/hiring-costs'), []);
  const [f, setF] = useState({ source: 'naukri', amount: '', spent_on: new Date().toISOString().slice(0, 10), note: '', job_id: '' });
  const { run, busy } = useAction();
  return (
    <section className="card col gap8">
      <h2 className="h3">What hiring cost</h2>
      <p className="mu small">Add what you spent on job boards, agencies or ads, so the reports can show cost per hire. Use the same source names as above, such as job_board:naukri, agency or referral.</p>
      <form className="row wrap" onSubmit={(e) => { e.preventDefault(); run(async () => { await api.post('/hiring-costs', { ...f, amount: Math.round(Number(f.amount) * 100), job_id: f.job_id || null }); setF({ ...f, amount: '', note: '' }); l.reload(); onChange(); }, 'Added'); }}>
        <input className="in" aria-label="Source" value={f.source} onChange={(e) => setF({ ...f, source: e.target.value })} style={{ width: 160 }} />
        <input className="in" aria-label="Amount in rupees" type="number" min={0} step="0.01" placeholder="Amount (₹)" value={f.amount} onChange={(e) => setF({ ...f, amount: e.target.value })} style={{ width: 140 }} />
        <input className="in" aria-label="Date" type="date" value={f.spent_on} onChange={(e) => setF({ ...f, spent_on: e.target.value })} style={{ width: 160 }} />
        <select className="in" aria-label="Job" value={f.job_id} onChange={(e) => setF({ ...f, job_id: e.target.value })} style={{ width: 'auto' }}><option value="">Any job</option>{jobs.map((j) => <option key={j.id} value={j.id}>{j.title}</option>)}</select>
        <input className="in grow" aria-label="Note" placeholder="Note" value={f.note} onChange={(e) => setF({ ...f, note: e.target.value })} />
        <button className="btn s" disabled={busy || !f.amount}>Add</button>
      </form>
      {(l.data?.costs || []).slice(0, 20).map((c) => (
        <div key={c.id} className="row"><span className="grow">{sourceName(c.source)} <span className="mu small">{fmt.date(c.spent_on)}{c.note ? ` · ${c.note}` : ''}</span></span><span className="strong">{rupees(c.amount)}</span>
          <button className="btn link sm" disabled={busy} onClick={() => run(async () => { await api.del(`/hiring-costs/${c.id}`); l.reload(); onChange(); })}>Remove</button></div>
      ))}
    </section>
  );
}
