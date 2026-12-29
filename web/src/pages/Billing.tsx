import { api } from '../api';
import { useSession } from '../session';
import { ErrorNote, PageHead, useAction, useLoad } from '../components/ui';
import { fmt } from '../util';
import type { Job, User } from '../types';

interface Overview {
  plan: string; self_hosted_licence: boolean; providers: { razorpay: boolean; stripe: boolean };
  catalogue: { plan: string; name: string; inr_month: number; usd_month: number; razorpay: boolean; stripe: boolean }[];
  subscription: { provider: string; plan: string; status: string; current_period_end: string | null } | null;
}
interface Licence { state: 'none' | 'valid' | 'expired' | 'invalid'; licensee?: string; plan?: string; expires?: string; days_left?: number; why?: string; required?: boolean }

const money = (n: number, cur: 'INR' | 'USD') => (cur === 'INR' ? `₹${(n / 100).toLocaleString('en-IN')}` : `$${(n / 100).toLocaleString('en-US')}`);

export default function Billing() {
  const { boot, flag, can } = useSession();
  const jobs = useLoad(() => api.get<Job[]>('/jobs'), []);
  const users = useLoad(() => api.get<User[]>('/users'), []);
  const o = useLoad(() => api.get<Overview>('/billing'), []);
  const lic = useLoad(() => api.get<Licence>('/licence'), []);
  const { run, busy } = useAction();
  const openJobs = (jobs.data || []).filter((j) => j.status !== 'closed').length;
  const activeUsers = (users.data || []).filter((u) => u.active).length;
  const rows: [string, number, number | undefined][] = [
    ['Open jobs', openJobs, flag<number>('limits.max_jobs')],
    ['Team members', activeUsers, flag<number>('limits.max_users')],
  ];
  const pay = (plan: string, provider: string) => run(async () => { const r = await api.post<{ url: string }>('/billing/checkout', { plan, provider }); window.location.assign(r.url); });
  const sub = o.data?.subscription;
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
          {['interviews.live', 'ai.agents', 'interviews.recording', 'export.xlsx', 'branding.white_label'].map((k) => <span key={k} className={flag(k) ? 'bd g' : 'bd'}>{k}: {flag(k) ? 'included' : 'not included'}</span>)}
        </div>
      </section>
      <ErrorNote error={o.error} />
      {lic.data && lic.data.state !== 'none' && (
        <section className="card col gap8">
          <h2 className="h3">Licence</h2>
          {lic.data.state === 'valid' && <p>Licensed to {lic.data.licensee} for the {lic.data.plan} plan until {fmt.date(lic.data.expires)}{(lic.data.days_left ?? 99) <= 30 ? `, ${lic.data.days_left} days left. Ask your ManthanHR seller to renew it.` : '.'}</p>}
          {lic.data.state === 'expired' && <p>The licence for {lic.data.licensee} ended on {fmt.date(lic.data.expires)}. Ask your ManthanHR seller for a new one.</p>}
          {lic.data.state === 'invalid' && <p>The licence on this server can't be read: {lic.data.why}.</p>}
        </section>
      )}
      {o.data && !o.data.self_hosted_licence && (o.data.providers.razorpay || o.data.providers.stripe) && (
        <section className="card col gap8">
          <h2 className="h3">Change plan</h2>
          {sub && <p className="small">Subscription: {sub.plan} through {sub.provider}, {sub.status}{sub.current_period_end ? `, paid until ${fmt.date(sub.current_period_end)}` : ''}.</p>}
          {o.data.catalogue.map((p) => (
            <div key={p.plan} className="row wrap">
              <span className="grow"><span className="strong">{p.name}</span> <span className="mu small">{money(p.inr_month, 'INR')} or {money(p.usd_month, 'USD')} a month</span></span>
              {can('owner') && o.data!.providers.razorpay && p.razorpay && <button className="btn sm" disabled={busy} onClick={() => pay(p.plan, 'razorpay')}>Pay with Razorpay</button>}
              {can('owner') && o.data!.providers.stripe && p.stripe && <button className="btn s sm" disabled={busy} onClick={() => pay(p.plan, 'stripe')}>Pay by card (Stripe)</button>}
            </div>
          ))}
          {!can('owner') && <p className="mu small">Only the company's owner can change the plan.</p>}
          {can('owner') && sub && (sub.status === 'active' || sub.status === 'past_due') && <button className="btn link sm" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={() => run(async () => { await api.post('/billing/cancel'); o.reload(); }, 'Your plan stays until the end of the period you paid for.')}>Cancel subscription</button>}
          <p className="mu small">You pay on Razorpay's or Stripe's own page; ManthanHR never sees your card.</p>
        </section>
      )}
    </main>
  );
}
