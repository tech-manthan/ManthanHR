import { Link } from 'react-router-dom';
import { api } from '../api';
import { useBoot, useSession } from '../session';
import { WaitingOnMe } from '../components/Approvals';
import { Avatar, Empty, ErrorNote, Loading, PageHead, Score, useLoad } from '../components/ui';
import type { Interview, IntakeLog, Job, RankedApp } from '../types';
import { fmt, sameDay, sourceLabel, stageBadge } from '../util';

interface Data { jobs: Job[]; apps: (RankedApp & { job_title: string; job_id: string })[]; interviews: Interview[]; log: IntakeLog[] }

export default function Dashboard() {
  const boot = useBoot();
  const { can, flag } = useSession();
  const { data, error, loading, reload } = useLoad<Data>(async () => {
    const jobs = await api.get<Job[]>('/jobs');
    const open = jobs.filter((j) => j.status === 'open').slice(0, 12);
    const lists = await Promise.all(open.map((j) => api.get<RankedApp[]>(`/jobs/${j.id}/applications`).then((a) => a.map((x) => ({ ...x, job_title: j.title, job_id: j.id })))));
    const interviews = flag('interviews.scheduling') === false ? [] : await api.get<Interview[]>('/interviews').catch(() => []);
    const log = can('recruiter') ? await api.get<IntakeLog[]>('/intake/log?limit=8').catch(() => []) : [];
    return { jobs, apps: lists.flat(), interviews, log };
  }, []);

  const hour = new Date().getHours();
  const hello = hour < 12 ? 'Good morning' : hour < 17 ? 'Good afternoon' : 'Good evening';
  const first = boot.user.name.split(' ')[0];

  if (loading && !data) return <div className="page"><Loading /></div>;
  if (!data) return <div className="page"><ErrorNote error={error} retry={reload} /></div>;

  const now = new Date();
  const weekAgo = Date.now() - 7 * 86400000;
  const openJobs = data.jobs.filter((j) => j.status === 'open').length;
  const newApplicants = data.apps.filter((a) => new Date(a.applied_at).getTime() > weekAgo).length;
  const upcoming = data.interviews.filter((i) => i.status === 'scheduled' && new Date(i.starts_at).getTime() > Date.now() - i.duration_min * 60000)
    .sort((a, b) => a.starts_at.localeCompare(b.starts_at));
  const today = upcoming.filter((i) => sameDay(new Date(i.starts_at), now));
  const weekEnd = Date.now() + 7 * 86400000;
  const thisWeek = upcoming.filter((i) => new Date(i.starts_at).getTime() < weekEnd);
  const hired = data.apps.filter((a) => a.stage === 'Hired').length;
  const top = [...data.apps].filter((a) => a.stage !== 'Rejected' && a.stage !== 'Hired').sort((a, b) => b.score - a.score).slice(0, 6);
  const bySource = Object.entries(data.apps.reduce<Record<string, number>>((m, a) => { m[a.source] = (m[a.source] || 0) + 1; return m; }, {})).sort((a, b) => b[1] - a[1]).slice(0, 7);
  const maxSource = Math.max(1, ...bySource.map(([, n]) => n));

  return (
    <main className="page">
      <PageHead title={`${hello}, ${first}`} sub={`Here is where hiring stands today at ${boot.org.name}.`}>
        {can('recruiter') && <Link className="btn" to="/jobs?new=1">New job</Link>}
      </PageHead>
      <WaitingOnMe />

      {data.jobs.length === 0 && (
        <div className="note row wrap"><span className="grow">Add your first job, then upload resumes or share your careers page. ManthanHR ranks every applicant against the job.</span>{can('recruiter') && <Link className="btn sm" to="/jobs?new=1">Add a job</Link>}</div>
      )}

      <div className="grid-stats">
        <div className="card stat"><span className="mu strong small">Open jobs</span><span className="n">{openJobs}</span><span className="mu small">{data.jobs.length - openJobs} closed or paused</span></div>
        <div className="card stat"><span className="mu strong small">New applicants</span><span className="n">{newApplicants}</span><span className="mu small">last 7 days, {data.apps.length} in all</span></div>
        <div className="card stat"><span className="mu strong small">Interviews this week</span><span className="n">{thisWeek.length}</span><span className="row gap8 small mu"><span className="bd b">{today.length} today</span>{thisWeek.filter((i) => i.agent_profile_id).length} with AI notes</span></div>
        <div className="card stat"><span className="mu strong small">Hired</span><span className="n">{hired}</span><span className="mu small">across open jobs</span></div>
      </div>

      <div className="split">
        <section className="main card col gap16">
          <div className="row"><h2 className="h3 grow">Applicants by source</h2><span className="bd">Open jobs</span></div>
          {bySource.length === 0 ? <Empty>No applicants yet.</Empty> : (
            <div className="col gap8" role="img" aria-label={`Applicants by source: ${bySource.map(([s, n]) => `${sourceLabel(s)} ${n}`).join(', ')}`}>
              {bySource.map(([s, n], i) => (
                <div key={s} className="row gap8">
                  <span style={{ width: 120, flex: 'none' }} className="small">{sourceLabel(s)}</span>
                  <span className="grow" style={{ background: '#F2F4F7', borderRadius: 6, height: 18 }}><span style={{ display: 'block', height: '100%', width: `${(n / maxSource) * 100}%`, background: i < 4 ? '#4F46E5' : '#818CF8', borderRadius: 6 }} /></span>
                  <span className="strong small" style={{ width: 36, textAlign: 'right' }}>{n}</span>
                </div>
              ))}
            </div>
          )}
        </section>
        <section className="side card col gap16">
          <div className="row"><h2 className="h3 grow">Today's interviews</h2><Link to="/interviews" className="strong">View all</Link></div>
          {today.length === 0 ? <p className="mu">No interviews today.</p> : today.map((i, n) => (
            <div key={i.id} className="row">
              <span className="strong" style={{ width: 64, color: '#475467' }}>{fmt.time(i.starts_at)}</span>
              <Link to={`/interviews/${i.id}`} className="grow col" style={{ gap: 0, color: 'var(--text)' }}><span className="strong">{i.title}</span><span className="mu small">{i.duration_min} min{i.agent_profile_id ? ' · AI notes on' : ''}</span></Link>
              {i.mode === 'video' && <Link className={`btn sm${n ? ' s' : ''}`} to={`/interviews/${i.id}/room`}>Join</Link>}
            </div>
          ))}
        </section>
      </div>

      <div className="split">
        <section className="main card flush">
          <div className="card-head"><h2 className="h3">Top matches</h2><Link to="/candidates" className="strong">Open candidates</Link></div>
          {top.length === 0 ? <Empty>Top matches appear once resumes come in.</Empty> : (
            <div className="scroll-x"><table className="t stack">
              <thead><tr><th>Candidate</th><th>Job</th><th>Score</th><th>Stage</th></tr></thead>
              <tbody>{top.map((a) => (
                <tr key={a.application_id}>
                  <td className="lead"><Link to={`/candidates/${a.candidate_id}`} className="row gap8" style={{ color: 'var(--text)' }}><Avatar name={a.name} /><span className="col" style={{ gap: 0 }}><span className="strong">{a.name}</span><span className="mu small">{a.location || a.email}</span></span></Link></td>
                  <td>{a.job_title}</td><td><Score value={a.score} /></td><td><span className={stageBadge(a.stage)}>{a.stage}</span></td>
                </tr>
              ))}</tbody>
            </table></div>
          )}
        </section>
        <section className="side card col gap16">
          <h2 className="h3">Recent activity</h2>
          {data.log.length === 0 ? <p className="mu">Nothing new yet.</p> : (
            <div className="timeline">
              {data.log.map((l) => (
                <div key={l.id}><span>{l.outcome === 'added' ? 'New applicant' : l.outcome === 'merged' ? 'Matched an existing person' : l.outcome === 'failed' ? 'Couldn\u2019t read a resume' : l.outcome}: {l.item}</span><span className="mu small">{sourceLabel(l.source)} · {fmt.ago(l.at)}</span></div>
              ))}
            </div>
          )}
        </section>
      </div>
    </main>
  );
}
