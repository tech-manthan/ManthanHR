import { useEffect, useState } from 'react';
import { Link, useSearchParams } from 'react-router-dom';
import { api } from '../api';
import { useBoot } from '../session';
import { Avatar, Empty, ErrorNote, Loading, PageHead, Score, useLoad, useToast } from '../components/ui';
import type { Job, RankedApp } from '../types';
import { sourceLabel } from '../util';

export default function Pipeline() {
  const boot = useBoot();
  const toast = useToast();
  const [params, setParams] = useSearchParams();
  const jobs = useLoad(() => api.get<Job[]>('/jobs'), []);
  const jobId = params.get('job') || jobs.data?.find((j) => j.status === 'open')?.id || jobs.data?.[0]?.id || '';
  const apps = useLoad(async () => (jobId ? api.get<RankedApp[]>(`/jobs/${jobId}/applications`) : []), [jobId]);
  const [cards, setCards] = useState<RankedApp[]>([]);
  const [over, setOver] = useState<string | null>(null);
  useEffect(() => setCards(apps.data || []), [apps.data]);
  const canMove = boot.permissions.move_candidates;

  const move = async (appId: string, stage: string) => {
    const before = cards;
    const card = cards.find((c) => c.application_id === appId);
    if (!card || card.stage === stage) return;
    setCards(cards.map((c) => (c.application_id === appId ? { ...c, stage } : c)));
    try {
      await api.put(`/applications/${appId}/stage`, { stage, note: '' });
      toast(`${card.name} moved to ${stage}`);
    } catch (e) {
      setCards(before);
      toast((e as Error).message, 'err');
    }
  };

  if (jobs.loading && !jobs.data) return <main className="page"><Loading /></main>;
  const job = jobs.data?.find((j) => j.id === jobId);

  return (
    <main className="page" style={{ maxWidth: 'none' }}>
      <PageHead title={job ? `Pipeline · ${job.title}` : 'Pipeline'} sub={canMove ? 'Drag cards between stages, or use the menu on a card.' : 'Your role can look but not move candidates.'}>
        <select className="in" style={{ width: 'auto' }} value={jobId} onChange={(e) => setParams({ job: e.target.value })} aria-label="Job">
          {jobs.data?.map((j) => <option key={j.id} value={j.id}>{j.title}</option>)}
        </select>
      </PageHead>
      <ErrorNote error={jobs.error || apps.error} retry={apps.reload} />
      {!jobId ? <Empty>Add a job to see its pipeline.</Empty> : apps.loading && !apps.data ? <Loading /> : (
        <div className="board">
          {boot.stages.map((stage) => {
            const list = cards.filter((c) => c.stage === stage).sort((a, b) => b.score - a.score);
            return (
              <section key={stage} className={`lane${over === stage ? ' over' : ''}`} aria-label={stage}
                onDragOver={(e) => { if (canMove) { e.preventDefault(); setOver(stage); } }}
                onDragLeave={() => setOver(null)}
                onDrop={(e) => { e.preventDefault(); setOver(null); move(e.dataTransfer.getData('text/plain'), stage); }}>
                <div className="lane-head"><span>{stage}</span><span className="bd">{list.length}</span></div>
                {list.map((c) => (
                  <article key={c.application_id} className="kcard" draggable={canMove} onDragStart={(e) => e.dataTransfer.setData('text/plain', c.application_id)}>
                    <div className="row gap8">
                      <Avatar name={c.name} size="sm" />
                      <Link to={`/candidates/${c.candidate_id}?app=${c.application_id}`} className="strong grow" style={{ color: 'var(--text)' }}>{c.name}</Link>
                      <Score value={c.score} />
                    </div>
                    <span className="mu small">{[c.location, c.years_experience != null ? `${c.years_experience} yrs` : null].filter(Boolean).join(' · ') || c.email}</span>
                    <div className="row gap8">
                      <span className="bd">{sourceLabel(c.source)}</span>
                      <span className="grow" />
                      {canMove && (
                        <select className="in" style={{ width: 'auto', padding: '2px 6px', fontSize: 12 }} value={c.stage} onChange={(e) => move(c.application_id, e.target.value)} aria-label={`Move ${c.name}`}>
                          {boot.stages.map((s) => <option key={s}>{s}</option>)}
                        </select>
                      )}
                    </div>
                  </article>
                ))}
              </section>
            );
          })}
        </div>
      )}
    </main>
  );
}
