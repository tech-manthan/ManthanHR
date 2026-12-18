import { useEffect, useMemo, useState } from 'react';
import { Link, useNavigate, useSearchParams } from 'react-router-dom';
import { api, download, qs } from '../api';
import { useBoot, useSession } from '../session';
import { Avatar, Dialog, Empty, ErrorNote, Loading, PageHead, Score, useAction, useLoad } from '../components/ui';
import UploadBox from '../components/UploadBox';
import type { Candidate, Job, RankedApp } from '../types';
import { fmt, sourceLabel, stageBadge } from '../util';

const POOL = 'pool';

export default function Candidates() {
  const boot = useBoot();
  const { can, flag } = useSession();
  const nav = useNavigate();
  const [params, setParams] = useSearchParams();
  const jobs = useLoad(() => api.get<Job[]>('/jobs'), []);
  const urlQ = params.get('q') || '';
  const jobId = params.get('job') || (urlQ ? POOL : jobs.data?.find((j) => j.status === 'open')?.id || jobs.data?.[0]?.id || POOL);
  const [q, setQ] = useState(urlQ);
  const [stage, setStage] = useState('');
  const [minScore, setMinScore] = useState('');
  const [adding, setAdding] = useState(false);
  const { run, busy } = useAction();
  useEffect(() => setQ(urlQ), [urlQ]);

  const job = jobs.data?.find((j) => j.id === jobId);
  const ranked = useLoad(async () => (jobId && jobId !== POOL && jobs.data ? api.get<RankedApp[]>(`/jobs/${jobId}/applications${qs({ stage, min_score: minScore, q: urlQ })}`) : null), [jobId, stage, minScore, urlQ, !!jobs.data]);
  const pool = useLoad(async () => (jobId === POOL ? api.get<{ total: number; items: Candidate[] }>(`/candidates${qs({ q: urlQ, limit: 100 })}`) : null), [jobId, urlQ]);

  const counts = useMemo(() => {
    const all = ranked.data || [];
    return { all: all.length, high: all.filter((a) => a.score >= 80).length, fresh: all.filter((a) => a.stage === 'New').length };
  }, [ranked.data]);

  const setJob = (id: string) => setParams(id === POOL ? (urlQ ? { q: urlQ, job: POOL } : { job: POOL }) : { job: id, ...(urlQ ? { q: urlQ } : {}) });
  const search = (e: React.FormEvent) => { e.preventDefault(); setParams({ ...(jobId ? { job: jobId } : {}), ...(q.trim() ? { q: q.trim() } : {}) }); };

  if (jobs.loading && !jobs.data) return <main className="page"><Loading /></main>;

  return (
    <main className="page">
      <PageHead title={job ? `Candidates for ${job.title}` : 'All candidates'}
        sub={job ? `${counts.all} applicants, ranked against the job description.` : 'Everyone who has applied to any job, newest first.'}>
        {job && boot.permissions.export && <button className="btn s" disabled={busy} onClick={() => run(() => download(`/jobs/${job.id}/export${qs({ format: flag('export.xlsx') === false ? 'csv' : 'xlsx', stages: stage, min_score: minScore })}`, `${job.title}.xlsx`), 'Downloaded')}>Export to Excel</button>}
        {job && can('recruiter') && <button className="btn" onClick={() => setAdding(true)}>Add candidates</button>}
      </PageHead>

      <div className="row wrap">
        <select className="in" style={{ width: 'auto', maxWidth: 320 }} value={jobId} onChange={(e) => setJob(e.target.value)} aria-label="Job">
          {jobs.data?.map((j) => <option key={j.id} value={j.id}>{j.title}{j.status !== 'open' ? ` (${j.status})` : ''}</option>)}
          <option value={POOL}>All candidates (talent pool)</option>
        </select>
        <form onSubmit={search} className="row grow" style={{ minWidth: 220 }}>
          <input className="in" value={q} onChange={(e) => setQ(e.target.value)} placeholder="Name, email, skill or city" aria-label="Search" />
          <button className="btn s">Search</button>
        </form>
        {can('recruiter') && <button className="btn s" disabled={busy} onClick={() => run(async () => { const r = await api.post<{ merged: number }>('/candidates/merge-duplicates'); ranked.reload(); pool.reload(); return r; }, 'Checked for duplicates: people with the same email or phone are now one profile.')}>Merge duplicates</button>}
      </div>

      {job && (
        <div className="row wrap">
          <div className="seg">
            <button className={!stage && !minScore ? 'on' : ''} onClick={() => { setStage(''); setMinScore(''); }}>All</button>
            <button className={minScore === '80' ? 'on' : ''} onClick={() => setMinScore(minScore === '80' ? '' : '80')}>Score 80 and up</button>
            {boot.stages.map((s) => <button key={s} className={stage === s ? 'on' : ''} onClick={() => setStage(stage === s ? '' : s)}>{s}</button>)}
          </div>
        </div>
      )}

      {jobId === POOL ? <PoolTable data={pool.data} loading={pool.loading} error={pool.error} retry={pool.reload} /> : (
        <section className="card flush">
          <ErrorNote error={ranked.error} retry={ranked.reload} />
          {ranked.loading && !ranked.data ? <Loading /> : !ranked.data?.length ? <Empty>{urlQ || stage || minScore ? 'No one matches these filters.' : 'No applicants yet. Add resumes, or share the job on your careers page.'}</Empty> : (
            <div className="scroll-x"><table className="t stack">
              <thead><tr><th>Candidate</th><th>Match score</th><th>Source</th><th>Location</th><th>Stage</th><th>Applied</th></tr></thead>
              <tbody>{ranked.data.map((a) => {
                const req = (a.score_detail.matched_required?.length || 0) + (a.score_detail.missing_required?.length || 0);
                return (
                  <tr key={a.application_id} className="click" onClick={() => nav(`/candidates/${a.candidate_id}?app=${a.application_id}`)}>
                    <td className="lead"><Link to={`/candidates/${a.candidate_id}?app=${a.application_id}`} className="row gap8" style={{ color: 'var(--text)' }} onClick={(e) => e.stopPropagation()}>
                      <Avatar name={a.name} />
                      <span className="col" style={{ gap: 0 }}><span className="strong">{a.name}{a.open_to_work && <span className="bd g" style={{ marginLeft: 6 }}>Open to work</span>}</span><span className="mu small">{a.email || a.phone || ''}</span></span>
                    </Link></td>
                    <td><span className="row gap8"><Score value={a.score} /><span className="mu small">{req ? `${a.score_detail.matched_required.length} of ${req} skills` : ''}{a.years_experience != null ? `${req ? ', ' : ''}${a.years_experience} yrs` : ''}</span></span></td>
                    <td>{sourceLabel(a.source)}</td>
                    <td>{a.location || '—'}</td>
                    <td><span className={stageBadge(a.stage)}>{a.stage}</span></td>
                    <td className="mu">{fmt.ago(a.applied_at)}</td>
                  </tr>
                );
              })}</tbody>
            </table></div>
          )}
        </section>
      )}
      <p className="mu small">Scores come from the resume text only.{flag('screening.blind_mode') ? ' Blind screening is on, so names and photos are hidden from the score.' : ''} Profile links open the person's own page; ManthanHR never collects data from LinkedIn.</p>
      {adding && job && <Dialog title={`Add candidates to ${job.title}`} onClose={() => setAdding(false)}><UploadBox jobId={job.id} onDone={() => { ranked.reload(); jobs.reload(); }} /></Dialog>}
    </main>
  );
}

function PoolTable({ data, loading, error, retry }: { data: { total: number; items: Candidate[] } | null; loading: boolean; error: string | null; retry: () => void }) {
  return (
    <section className="card flush">
      <ErrorNote error={error} retry={retry} />
      {loading && !data ? <Loading /> : !data?.items.length ? <Empty>No candidates found.</Empty> : (
        <div className="scroll-x"><table className="t stack">
          <thead><tr><th>Candidate</th><th>Skills</th><th>Location</th><th>Added</th></tr></thead>
          <tbody>{data.items.map((c) => (
            <tr key={c.id}>
              <td className="lead"><Link to={`/candidates/${c.id}`} className="row gap8" style={{ color: 'var(--text)' }}><Avatar name={c.name} /><span className="col" style={{ gap: 0 }}><span className="strong">{c.name}</span><span className="mu small">{c.email || c.phone || ''}</span></span></Link></td>
              <td><span className="chips">{(c.skills || []).slice(0, 5).map((s) => <span key={s} className="bd">{s}</span>)}</span></td>
              <td>{c.location || '—'}</td>
              <td className="mu">{fmt.date(c.created_at)}</td>
            </tr>
          ))}</tbody>
        </table></div>
      )}
      {data && data.total > data.items.length && <p className="mu small" style={{ padding: 16 }}>Showing {data.items.length} of {data.total}. Search to narrow the list.</p>}
    </section>
  );
}
