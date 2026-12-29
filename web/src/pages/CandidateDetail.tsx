import { WhatsAppPanel } from '../components/WhatsApp';
import { OfferPanel } from '../components/Offers';
import { ChecksPanel, OfferTimes, SelfServiceLink, TestsPanel } from '../components/CandidateExtras';
import { useEffect, useState } from 'react';
import { Link, useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { api, download, qs } from '../api';
import { useBoot, useSession } from '../session';
import { Avatar, Confirm, CopyButton, Dialog, Empty, ErrorNote, Loading, Score, useAction, useLoad, useToast } from '../components/ui';
import ScheduleDialog from '../components/ScheduleDialog';
import type { Candidate, CandidateApp, CandidateFile, Interview, StageChange, Template } from '../types';
import { fmt, safeHref, stageBadge } from '../util';

interface Detail { candidate: Candidate; applications: CandidateApp[]; files?: CandidateFile[] }

export default function CandidateDetail() {
  const { id } = useParams();
  const [params, setParams] = useSearchParams();
  const boot = useBoot();
  const { can, flag } = useSession();
  const toast = useToast();
  const nav = useNavigate();
  const { run, busy } = useAction();
  const d = useLoad(() => api.get<Detail>(`/candidates/${id}`), [id]);
  const apps = d.data?.applications || [];
  const app = apps.find((a) => a.id === params.get('app')) || apps[0];

  const history = useLoad(async () => (app ? api.get<StageChange[]>(`/applications/${app.id}/history`) : []), [app?.id]);
  const interviews = useLoad(async () => (app && flag('interviews.scheduling') !== false ? api.get<Interview[]>(`/interviews${qs({ application_id: app.id, from: new Date(Date.now() - 365 * 86400000).toISOString() })}`).catch(() => []) : []), [app?.id]);

  const [moving, setMoving] = useState(false);
  const [drafting, setDrafting] = useState(false);
  const [scheduling, setScheduling] = useState(false);
  const [erasing, setErasing] = useState(false);
  const [notes, setNotes] = useState('');
  useEffect(() => setNotes(d.data?.candidate.notes || ''), [d.data?.candidate.notes]);

  if (d.loading && !d.data) return <main className="page"><Loading /></main>;
  if (!d.data) return <main className="page"><ErrorNote error={d.error} retry={d.reload} /></main>;
  const c = d.data.candidate;
  const detail = app?.score_detail;

  return (
    <main className="page">
      <nav className="mu"><Link to={app ? `/candidates?job=${app.job_id}` : '/candidates'}>Candidates</Link> / {c.name}</nav>

      <section className="card row wrap gap16">
        <Avatar name={c.name} size="lg" />
        <div className="grow col gap4">
          <h1 className="h1">{c.name}</h1>
          <span className="mu">{[c.location, c.years_experience != null ? `${c.years_experience} years` : null, c.email, c.phone].filter(Boolean).join(' · ')}</span>
          <span className="row wrap gap8">
            {app && <span className={stageBadge(app.stage)}>{app.stage}</span>}
            {c.open_to_work && <span className="bd g">Says open to work</span>}
            <span className={c.consent ? 'bd g' : 'bd y'}>{c.consent ? `Consent given ${fmt.date(c.consent_at)}` : 'No consent on record'}</span>
            {safeHref(c.profile_url) && <a className="bd b" href={safeHref(c.profile_url)} target="_blank" rel="noreferrer noopener">Profile link</a>}
          </span>
        </div>
        {app && <div className="col gap4" style={{ alignItems: 'center' }}><Score value={app.score} big /><span className="mu small">Match score</span></div>}
      </section>

      {apps.length > 1 && (
        <div className="seg">{apps.map((a) => <button key={a.id} className={a.id === app?.id ? 'on' : ''} onClick={() => setParams({ app: a.id })}>{a.job_title}</button>)}</div>
      )}

      {app && (
        <div className="row wrap">
          {flag('outreach.templates') !== false && can('recruiter') && <button className="btn s" onClick={() => setDrafting(true)}>Write email</button>}
          {boot.permissions.move_candidates && <button className="btn s" onClick={() => setMoving(true)}>Move stage</button>}
          {flag('interviews.scheduling') !== false && can('recruiter') && <button className="btn" onClick={() => setScheduling(true)}>Schedule interview</button>}
        </div>
      )}

      <div className="split">
        <div className="main col gap20">
          {detail && (
            <section className="card col gap16">
              <h2 className="h3">Why this score</h2>
              <ul style={{ margin: 0, paddingLeft: 18 }} className="col gap8">{detail.reasons.map((r, i) => <li key={i}>{r}</li>)}</ul>
              <div className="row wrap gap8">
                {detail.matched_required.map((s) => <span key={s} className="bd g">✓ {s}</span>)}
                {detail.missing_required.map((s) => <span key={s} className="bd r">✗ {s}</span>)}
                {detail.matched_nice.map((s) => <span key={s} className="bd b">+ {s}</span>)}
              </div>
            </section>
          )}

          {!!app?.answers?.length && (
            <section className="card col gap8">
              <h2 className="h3">Their answers</h2>
              {app.answers.map((a) => <div key={a.id}><span className="mu small">{a.question}</span><p className="pre" style={{ margin: 0 }}>{a.answer}</p></div>)}
            </section>
          )}

          <section className="card col gap16">
            <div className="row"><h2 className="h3 grow">Resume</h2>
              {d.data.files?.[0] && <button className="btn s sm" onClick={() => run(() => download(`/candidates/${c.id}/files/${d.data!.files![0].id}`, d.data!.files![0].filename))}>Open original</button>}
            </div>
            {(c.skills?.length || 0) > 0 && <div className="chips">{c.skills!.map((s) => <span key={s} className="bd">{s}</span>)}</div>}
            {c.resume_text ? <div className="pre">{c.resume_text}</div> : <p className="mu">No resume text.</p>}
            {(d.data.files?.length || 0) > 1 && <div className="col gap4">{d.data.files!.slice(1).map((f) => <button key={f.id} className="btn link" style={{ alignSelf: 'flex-start' }} onClick={() => run(() => download(`/candidates/${c.id}/files/${f.id}`, f.filename))}>{f.filename} · {fmt.size(f.size_bytes)}</button>)}</div>}
          </section>

          {interviews.data && interviews.data.length > 0 && (
            <section className="card col gap16">
              <h2 className="h3">Interviews</h2>
              {interviews.data.map((iv) => <InterviewNotes key={iv.id} iv={iv} />)}
            </section>
          )}
        </div>

        <aside className="side col gap20">
          <section className="card col gap16">
            <h2 className="h3">Timeline</h2>
            {history.data && history.data.length > 0 ? (
              <div className="timeline">{[...history.data].reverse().map((h, i) => (
                <div key={i}><span>{h.from ? `Moved from ${h.from} to ${h.to}` : `Added as ${h.to}`}</span><span className="mu small">{h.by || 'ManthanHR'} · {fmt.dateTime(h.at)}</span></div>
              ))}</div>
            ) : <p className="mu">No changes yet.</p>}
          </section>

          <section className="card col gap16">
            <h2 className="h3">Private notes</h2>
            <textarea className="in" rows={5} value={notes} disabled={!can('recruiter')} onChange={(e) => setNotes(e.target.value)} placeholder="Only your team sees these." />
            {can('recruiter') && notes !== (c.notes || '') && <button className="btn sm" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={() => run(async () => { await api.patch(`/candidates/${c.id}`, { notes }); d.reload(); }, 'Notes saved')}>Save notes</button>}
          </section>

          {flag('outreach.whatsapp') && can('recruiter') && <WhatsAppPanel candidateId={c.id} />}
          {app && flag('offers.letters') && can('recruiter') && <OfferPanel appId={app.id} />}
          {app && flag('interviews.self_booking') && can('recruiter') && <OfferTimes appId={app.id} />}
          {app && <TestsPanel appId={app.id} />}
          {app && <ChecksPanel appId={app.id} />}
          {flag('candidates.self_service') && can('recruiter') && <section className="card col gap8"><h2 className="h3">Their own page</h2><SelfServiceLink candidateId={c.id} /></section>}

          <section className="card col gap8">
            <h2 className="h3">Privacy</h2>
            <p className="mu">{c.consent ? `Agreed to data use on ${fmt.date(c.consent_at)}.` : 'No consent on record for this person.'} Your company's retention setting is {boot.org.retention_days} days.</p>
            {boot.permissions.erase_candidates && <button className="btn link" style={{ alignSelf: 'flex-start', color: 'var(--red)' }} onClick={() => setErasing(true)}>Delete this person's data</button>}
          </section>
        </aside>
      </div>

      {moving && app && <MoveStage appId={app.id} current={app.stage} onClose={() => setMoving(false)} onDone={() => { d.reload(); history.reload(); }} />}
      {drafting && app && <DraftEmail appId={app.id} onClose={() => setDrafting(false)} />}
      {scheduling && app && <ScheduleDialog applicationId={app.id} candidateName={c.name} jobTitle={app.job_title} onClose={() => setScheduling(false)} onBooked={() => interviews.reload()} />}
      {erasing && <Confirm title={`Delete ${c.name}'s data?`} danger yes="Delete for good" onClose={() => setErasing(false)}
        body={<p>This deletes the profile, resume files, applications and notes. Use it when the person asks you to delete their data. It can't be undone.</p>}
        onYes={async () => { await api.del(`/candidates/${c.id}`); toast('Deleted'); nav('/candidates'); }} />}
    </main>
  );
}

function MoveStage({ appId, current, onClose, onDone }: { appId: string; current: string; onClose: () => void; onDone: () => void }) {
  const boot = useBoot();
  const [stage, setStage] = useState(current);
  const [note, setNote] = useState('');
  const { run, busy } = useAction();
  return (
    <Dialog title="Move stage" onClose={onClose} footer={<><button className="btn s" onClick={onClose}>Cancel</button>
      <button className="btn" disabled={busy || stage === current} onClick={async () => { if (await run(() => api.put(`/applications/${appId}/stage`, { stage, note }), `Moved to ${stage}`)) { onDone(); onClose(); } }}>Move</button></>}>
      <div className="seg">{boot.stages.map((s) => <button key={s} className={s === stage ? 'on' : ''} onClick={() => setStage(s)}>{s}</button>)}</div>
      <label className="f">Note (optional)<input value={note} onChange={(e) => setNote(e.target.value)} placeholder="Why, for the team" /></label>
    </Dialog>
  );
}

function DraftEmail({ appId, onClose }: { appId: string; onClose: () => void }) {
  const t = useLoad(() => api.get<{ starters: Template[]; templates?: Template[]; items?: Template[] }>('/templates'), []);
  const [pick, setPick] = useState('');
  const [draft, setDraft] = useState<any>(null);
  const [err, setErr] = useState<string | null>(null);
  const mine: Template[] = (t.data as any)?.templates || (t.data as any)?.items || [];
  const all = [...mine.map((x) => ({ key: `t:${x.id}`, name: x.name })), ...(t.data?.starters || []).map((x) => ({ key: `s:${x.name}`, name: `${x.name} (starter)` }))];

  const make = async (key: string) => {
    setPick(key); setErr(null); setDraft(null);
    try {
      const body = key.startsWith('t:') ? { template_id: key.slice(2) } : { starter: key.slice(2) };
      setDraft(await api.post(`/applications/${appId}/draft`, body));
    } catch (e) { setErr((e as Error).message); }
  };

  return (
    <Dialog title="Write an email" wide onClose={onClose} footer={<>
      <button className="btn s" onClick={onClose}>Close</button>
      {draft?.mailto && <a className="btn" href={draft.mailto}>Open in my email app</a>}
    </>}>
      <p className="mu">Pick a template. ManthanHR fills it in from the job and the resume. Nothing is sent: you review it and send it from your own email.</p>
      {t.loading && !t.data ? <Loading /> : <div className="seg">{all.map((x) => <button key={x.key} className={pick === x.key ? 'on' : ''} onClick={() => make(x.key)}>{x.name}</button>)}</div>}
      {all.length === 0 && t.data && <Empty>No templates yet.</Empty>}
      <ErrorNote error={err || t.error} />
      {draft && (
        <div className="col">
          {draft.to_email && <span className="small mu">To: {draft.to_email}</span>}
          <div className="row"><span className="strong grow">{draft.subject}</span><CopyButton text={draft.subject} label="Copy subject" /></div>
          <div className="pre">{draft.body}</div>
          <div className="row wrap"><CopyButton text={draft.body} label="Copy message" />{draft.whatsapp && <a className="btn s sm" href={draft.whatsapp} target="_blank" rel="noreferrer noopener">Open in WhatsApp</a>}</div>
          {draft.missing?.length > 0 && <div className="note warn">Fill these in before sending: {draft.missing.join(', ')}</div>}
        </div>
      )}
    </Dialog>
  );
}

function InterviewNotes({ iv }: { iv: Interview }) {
  const notes = useLoad(() => api.get<{ kind: string; body: string; at: string }[]>(`/interviews/${iv.id}/notes`).catch(() => []), [iv.id]);
  return (
    <div className="col gap8" style={{ borderTop: '1px solid var(--line2)', paddingTop: 12 }}>
      <div className="row"><Link to={`/interviews/${iv.id}`} className="strong grow">{iv.title}</Link><span className="mu small">{fmt.dateTime(iv.starts_at)}</span><span className="bd">{iv.status}</span></div>
      {notes.data?.filter((n) => n.kind === 'summary').map((n, i) => <div key={i} className="note"><span className="ov" style={{ color: 'inherit' }}>AI notes</span><div style={{ whiteSpace: 'pre-wrap', marginTop: 6 }}>{n.body}</div></div>)}
    </div>
  );
}
