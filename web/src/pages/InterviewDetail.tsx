import { useState } from 'react';
import { Link, useParams } from 'react-router-dom';
import { api, download } from '../api';
import { useBoot, useSession } from '../session';
import { Avatar, CopyButton, ErrorNote, Loading, useAction, useLoad } from '../components/ui';
import type { Interview, Participant } from '../types';
import { fmt } from '../util';
import Recordings from '../components/Recordings';

interface Detail { interview: Interview; participants: Participant[]; recording_allowed: boolean }
interface Criterion { key: string; label: string; weight: number }
const RECS: [string, string][] = [['strong_yes', 'Strong yes'], ['yes', 'Yes'], ['no', 'No'], ['strong_no', 'Strong no']];

export default function InterviewDetail() {
  const { id } = useParams();
  const boot = useBoot();
  const { can } = useSession();
  const { run, busy } = useAction();
  const d = useLoad(() => api.get<Detail>(`/interviews/${id}`), [id]);
  const notes = useLoad(() => api.get<{ kind: string; body: string; at: string }[]>(`/interviews/${id}/notes`).catch(() => []), [id]);
  const cards = useLoad(() => api.get<any>(`/interviews/${id}/scorecards`).catch(() => null), [id]);
  const templates = useLoad(() => api.get<{ id: string; name: string; criteria: Criterion[] }[]>('/scorecard-templates').catch(() => []), []);
  const [links, setLinks] = useState<Record<string, string>>({});
  const [ratings, setRatings] = useState<Record<string, number>>({});
  const [rec, setRec] = useState('');
  const [text, setText] = useState('');

  if (d.loading && !d.data) return <main className="page"><Loading /></main>;
  if (!d.data) return <main className="page"><ErrorNote error={d.error} retry={d.reload} /></main>;
  const { interview: iv, participants } = d.data;
  const criteria = templates.data?.find((t) => t.id === iv.scorecard_template)?.criteria || [];
  const amIn = participants.some((p) => p.user_id === boot.user.id);
  const consentAsked = iv.record || iv.transcribe;

  const setStatus = (status: string) => run(async () => { await api.patch(`/interviews/${iv.id}`, { status }); d.reload(); }, status === 'cancelled' ? 'Interview cancelled' : 'Marked as done');
  const submit = () => run(async () => { await api.put(`/interviews/${iv.id}/scorecard`, { ratings, recommendation: rec, notes: text }); cards.reload(); }, 'Scorecard saved');

  return (
    <main className="page">
      <nav className="mu"><Link to="/interviews">Interviews</Link> / {iv.title}</nav>
      <section className="card col gap16">
        <div className="row wrap">
          <div className="grow col gap4">
            <h1 className="h1">{iv.title}</h1>
            <span className="mu">{fmt.dateTime(iv.starts_at)} · {iv.duration_min} min · {iv.mode === 'video' ? 'Video call' : iv.mode === 'phone' ? 'Phone' : 'In person'}{iv.location ? ` · ${iv.location}` : ''}</span>
            <span className="row wrap gap8">
              <span className={iv.status === 'scheduled' ? 'bd b' : iv.status === 'done' ? 'bd g' : 'bd r'}>{iv.status}</span>
              {iv.agent_profile_id && <span className="bd t">AI note-taker</span>}
              {iv.record && <span className="bd">Recording asked</span>}
              {iv.transcribe && <span className="bd">Transcript asked</span>}
            </span>
          </div>
          <button className="btn s" disabled={busy} onClick={() => run(() => download(`/interviews/${iv.id}/calendar.ics`, 'interview.ics'))}>Add to calendar</button>
          {iv.mode === 'video' && iv.status === 'scheduled' && amIn && <Link className="btn" to={`/interviews/${iv.id}/room`}>Join call</Link>}
        </div>
        {can('recruiter') && iv.status === 'scheduled' && (
          <div className="row wrap"><button className="btn s sm" onClick={() => setStatus('done')}>Mark as done</button><button className="btn s sm" onClick={() => setStatus('cancelled')}>Cancel interview</button></div>
        )}
      </section>

      <div className="split">
        <div className="main col gap20">
          <section className="card col gap16">
            <h2 className="h3">People</h2>
            <div className="list">{participants.map((p) => (
              <div key={p.id} className="col gap8">
                <div className="row wrap">
                  <Avatar name={p.name} size="sm" />
                  <span className="grow col" style={{ gap: 0 }}><span className="strong">{p.name}</span><span className="mu small">{p.role} · {p.email}</span></span>
                  {consentAsked && <span className={p.consent === true ? 'bd g' : p.consent === false ? 'bd r' : 'bd y'}>{p.consent === true ? 'Agreed' : p.consent === false ? 'Said no' : 'Not answered'}</span>}
                  {p.joined_at && <span className="bd">Joined {fmt.time(p.joined_at)}</span>}
                  {can('recruiter') && iv.status === 'scheduled' && !p.user_id && (
                    <button className="btn s sm" disabled={busy} onClick={() => run(async () => { const r = await api.post<{ link: string }>(`/interviews/${iv.id}/participants/${p.id}/link`); setLinks({ ...links, [p.id]: r.link }); }, 'New link made. The old one no longer works.')}>New join link</button>
                  )}
                </div>
                {links[p.id] && <div className="row"><span className="code grow">{links[p.id]}</span><CopyButton text={links[p.id]} /></div>}
              </div>
            ))}</div>
            {consentAsked && <p className="mu small">Nothing is recorded or transcribed unless everyone has agreed.</p>}
          </section>

          {iv.record && boot.flags?.['interviews.recording'] !== false && (
            <Recordings interviewId={iv.id} live={iv.mode === 'video' && iv.status === 'scheduled'} allowed={d.data.recording_allowed} amIn={amIn} />
          )}

          <section className="card col gap16">
            <h2 className="h3">AI notes</h2>
            {notes.data && notes.data.length ? notes.data.map((n, i) => (
              <div key={i} className="col gap4"><span className="ov">{n.kind === 'summary' ? 'Summary' : 'Transcript'} · {fmt.dateTime(n.at)}</span><div className={n.kind === 'summary' ? 'note' : 'pre'} style={{ whiteSpace: 'pre-wrap' }}>{n.body}</div></div>
            )) : <p className="mu">{iv.agent_profile_id ? 'Notes appear here after the call, if everyone agreed.' : 'No AI agent was in this call.'}</p>}
          </section>
        </div>

        <aside className="side col gap20">
          {amIn && boot.user.role !== 'viewer' && (
            <section className="card col gap16">
              <h2 className="h3">Your scorecard</h2>
              {criteria.map((c) => (
                <div key={c.key} className="col gap4"><span className="strong small">{c.label}</span>
                  <div className="seg">{[1, 2, 3, 4, 5].map((n) => <button key={n} className={ratings[c.key] === n ? 'on' : ''} onClick={() => setRatings({ ...ratings, [c.key]: n })}>{n}</button>)}</div>
                </div>
              ))}
              <div className="col gap4"><span className="strong small">Your recommendation</span>
                <div className="seg">{RECS.map(([k, l]) => <button key={k} className={rec === k ? 'on' : ''} onClick={() => setRec(k)}>{l}</button>)}</div>
              </div>
              <textarea className="in" rows={4} value={text} onChange={(e) => setText(e.target.value)} placeholder="What stood out, with examples" />
              <button className="btn" disabled={busy || !rec} onClick={submit}>Hand in scorecard</button>
            </section>
          )}
          <section className="card col gap16">
            <h2 className="h3">Team scorecards</h2>
            {!cards.data ? <p className="mu">None yet.</p> : cards.data.hidden ? <p className="mu">{cards.data.message} ({cards.data.count} handed in)</p> :
              cards.data.scorecards.length === 0 ? <p className="mu">None yet.</p> : cards.data.scorecards.map((s: any) => (
                <div key={s.user_id} className="col gap4">
                  <div className="row"><span className="strong grow">{s.name}</span><span className={s.recommendation.includes('yes') ? 'bd g' : 'bd r'}>{RECS.find((r) => r[0] === s.recommendation)?.[1]}</span></div>
                  {s.overall != null && <span className="mu small">Average {s.overall} of 5</span>}
                  {s.notes && <span className="small">{s.notes}</span>}
                </div>
              ))}
          </section>
        </aside>
      </div>
    </main>
  );
}
