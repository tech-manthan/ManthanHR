import { useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api';
import { useSession } from '../session';
import { Dialog, Empty, ErrorNote, Loading, PageHead, useLoad } from '../components/ui';
import ScheduleDialog from '../components/ScheduleDialog';
import type { Interview, Job, RankedApp } from '../types';
import { fmt, sameDay } from '../util';

const modeLabel: Record<string, string> = { video: 'Video', phone: 'Phone', in_person: 'In person' };

export default function Interviews() {
  const { can } = useSession();
  const [weekStart, setWeekStart] = useState(() => { const d = new Date(); d.setHours(0, 0, 0, 0); d.setDate(d.getDate() - ((d.getDay() + 6) % 7)); return d; });
  const list = useLoad(() => api.get<Interview[]>(`/interviews?from=${new Date(Date.now() - 30 * 86400000).toISOString()}&to=${new Date(Date.now() + 120 * 86400000).toISOString()}`), []);
  const [picking, setPicking] = useState(false);
  const [booking, setBooking] = useState<{ app: RankedApp; job: Job } | null>(null);

  const days = useMemo(() => Array.from({ length: 7 }, (_, i) => { const d = new Date(weekStart); d.setDate(d.getDate() + i); return d; }), [weekStart]);
  const all = (list.data || []).filter((i) => i.status !== 'cancelled');
  const today = all.filter((i) => sameDay(new Date(i.starts_at), new Date()));
  const upcoming = all.filter((i) => new Date(i.starts_at).getTime() > Date.now() - i.duration_min * 60000).slice(0, 12);
  const shift = (n: number) => { const d = new Date(weekStart); d.setDate(d.getDate() + n * 7); setWeekStart(d); };

  return (
    <main className="page">
      <PageHead title="Interviews" sub={`Week of ${fmt.date(weekStart.toISOString())} · times in ${Intl.DateTimeFormat().resolvedOptions().timeZone}`}>
        <button className="btn s sm" onClick={() => shift(-1)} aria-label="Previous week">←</button>
        <button className="btn s sm" onClick={() => shift(1)} aria-label="Next week">→</button>
        {can('recruiter') && <button className="btn" onClick={() => setPicking(true)}>Schedule interview</button>}
      </PageHead>
      <ErrorNote error={list.error} retry={list.reload} />
      {list.loading && !list.data ? <Loading /> : (
        <div className="split">
          <section className="main card flush hide-mobile">
            <div style={{ display: 'grid', gridTemplateColumns: 'repeat(7, minmax(110px, 1fr))', overflowX: 'auto' }}>
              {days.map((d) => {
                const items = all.filter((i) => sameDay(new Date(i.starts_at), d));
                const isToday = sameDay(d, new Date());
                return (
                  <div key={d.toISOString()} style={{ borderRight: '1px solid var(--line2)', minHeight: 360 }}>
                    <div style={{ padding: '10px 12px', borderBottom: '1px solid var(--line)', background: isToday ? 'var(--primary-soft)' : '#F9FAFB', fontWeight: 600, fontSize: 12 }}>
                      {d.toLocaleDateString(undefined, { weekday: 'short', day: 'numeric' })}
                    </div>
                    <div className="col gap8" style={{ padding: 8 }}>
                      {items.map((i) => (
                        <Link key={i.id} to={`/interviews/${i.id}`} style={{ background: i.agent_profile_id ? '#EEF2FF' : '#F0FDFA', borderRadius: 8, padding: 8, color: 'var(--text)', fontSize: 12, lineHeight: '16px' }}>
                          <span className="strong">{fmt.time(i.starts_at)}</span> · {i.duration_min} min<br />{i.title}
                        </Link>
                      ))}
                    </div>
                  </div>
                );
              })}
            </div>
          </section>
          <aside className="side col gap20">
            <section className="card col gap16">
              <h2 className="h3">Today</h2>
              {today.length === 0 ? <p className="mu">No interviews today.</p> : today.map((i) => <Row key={i.id} iv={i} />)}
            </section>
            <section className="card col gap16">
              <h2 className="h3">Coming up</h2>
              {upcoming.length === 0 ? <Empty>Nothing booked.</Empty> : upcoming.map((i) => <Row key={i.id} iv={i} showDate />)}
            </section>
          </aside>
        </div>
      )}
      {picking && <PickApplicant onClose={() => setPicking(false)} onPick={(app, job) => { setPicking(false); setBooking({ app, job }); }} />}
      {booking && <ScheduleDialog applicationId={booking.app.application_id} candidateName={booking.app.name} jobTitle={booking.job.title} onClose={() => setBooking(null)} onBooked={list.reload} />}
    </main>
  );
}

function Row({ iv, showDate }: { iv: Interview; showDate?: boolean }) {
  const live = iv.mode === 'video' && Math.abs(new Date(iv.starts_at).getTime() - Date.now()) < 30 * 60000;
  return (
    <div className="row">
      <span className="strong" style={{ width: showDate ? 96 : 64, color: '#475467', fontSize: 13 }}>{showDate ? fmt.dateTime(iv.starts_at) : fmt.time(iv.starts_at)}</span>
      <Link to={`/interviews/${iv.id}`} className="grow col" style={{ gap: 0, color: 'var(--text)', minWidth: 0 }}>
        <span className="strong" style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{iv.title}</span>
        <span className="mu small">{modeLabel[iv.mode] || iv.mode} · {iv.duration_min} min{iv.agent_profile_id ? ' · AI notes' : ''}</span>
      </Link>
      {iv.mode === 'video' && <Link className={`btn sm${live ? '' : ' s'}`} to={`/interviews/${iv.id}/room`}>Join</Link>}
    </div>
  );
}

function PickApplicant({ onClose, onPick }: { onClose: () => void; onPick: (a: RankedApp, j: Job) => void }) {
  const jobs = useLoad(() => api.get<Job[]>('/jobs'), []);
  const [jobId, setJobId] = useState('');
  const [q, setQ] = useState('');
  const job = jobs.data?.find((j) => j.id === jobId) || jobs.data?.[0];
  const apps = useLoad(async () => (job ? api.get<RankedApp[]>(`/jobs/${job.id}/applications`) : []), [job?.id]);
  const shown = (apps.data || []).filter((a) => !q || a.name.toLowerCase().includes(q.toLowerCase())).slice(0, 30);
  return (
    <Dialog title="Who is the interview with?" onClose={onClose}>
      <div className="row wrap">
        <select className="in" style={{ width: 'auto' }} value={job?.id || ''} onChange={(e) => setJobId(e.target.value)} aria-label="Job">{jobs.data?.map((j) => <option key={j.id} value={j.id}>{j.title}</option>)}</select>
        <input className="in grow" value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search by name" aria-label="Search" />
      </div>
      {apps.loading && !apps.data ? <Loading /> : shown.length === 0 ? <Empty>No applicants for this job yet.</Empty> : (
        <div className="list">{shown.map((a) => (
          <button key={a.application_id} className="row" style={{ background: 'none', border: 0, textAlign: 'left', cursor: 'pointer', width: '100%' }} onClick={() => job && onPick(a, job)}>
            <span className="grow col" style={{ gap: 0 }}><span className="strong">{a.name}</span><span className="mu small">{a.stage} · score {Math.round(a.score)}</span></span><span className="btn s sm">Pick</span>
          </button>
        ))}</div>
      )}
    </Dialog>
  );
}
