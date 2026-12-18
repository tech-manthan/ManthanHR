import { api } from '../api';
import { useSession } from '../session';
import { PageHead, useLoad } from '../components/ui';
import type { Job, User } from '../types';

export default function Billing() {
  const { boot, flag } = useSession();
  const jobs = useLoad(() => api.get<Job[]>('/jobs'), []);
  const users = useLoad(() => api.get<User[]>('/users'), []);
  const openJobs = (jobs.data || []).filter((j) => j.status !== 'closed').length;
  const activeUsers = (users.data || []).filter((u) => u.active).length;
  const rows: [string, number, number | undefined][] = [
    ['Open jobs', openJobs, flag<number>('limits.max_jobs')],
    ['Team members', activeUsers, flag<number>('limits.max_users')],
  ];
  return (
    <main className="page">
      <PageHead title="Plan and usage" sub="What your company's plan includes and how much of it you use." />
      <section className="card col gap16">
        <div className="row"><span className="grow"><span className="mu small">Current plan</span><div className="h2" style={{ textTransform: 'capitalize' }}>{boot?.org.plan || 'Self-hosted'}</div></span></div>
        {rows.map(([label, used, max]) => (
          <div key={label} className="col" style={{ gap: 6 }}>
            <div className="row"><span className="grow">{label}</span><span className="strong">{used}{max ? ` of ${max}` : ''}</span></div>
            {max ? <div className="bar"><span style={{ width: `${Math.min(100, (used / max) * 100)}%` }} /></div> : <span className="mu small">No limit</span>}
          </div>
        ))}
        <div className="row wrap gap8">
          {['interviews.live', 'ai.agents', 'interviews.recording', 'export.xlsx'].map((k) => <span key={k} className={flag(k) ? 'bd g' : 'bd'}>{k}: {flag(k) ? 'included' : 'not included'}</span>)}
        </div>
        <div className="note">ManthanHR takes no payments in the app yet. To change your plan, ask whoever runs your ManthanHR server.</div>
      </section>
    </main>
  );
}
