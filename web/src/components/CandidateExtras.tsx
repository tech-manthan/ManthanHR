// More for one application: the candidate's own page link, offering
// interview times, tests, references and background checks.
import { useState } from 'react';
import { api } from '../api';
import { useSession } from '../session';
import { CopyButton, ErrorNote, useAction, useLoad } from './ui';
import { fmt } from '../util';

function LinkNote({ link, what }: { link: string; what: string }) {
  return <div className="note small col gap8"><span>{what} Send it to them yourself; ManthanHR doesn't email it.</span><div className="row wrap"><span className="code grow">{link}</span><CopyButton text={link} /></div></div>;
}

export function SelfServiceLink({ candidateId }: { candidateId: string }) {
  const [link, setLink] = useState<string | null>(null);
  const { run, busy } = useAction();
  return (
    <div className="col gap8">
      <button className="btn s sm" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={() => run(async () => setLink((await api.post<{ link: string }>(`/candidates/${candidateId}/self-service-link`)).link))}>Make a link to their own page</button>
      {link && <LinkNote link={link} what="Their private page shows where their applications stand, lets them send a newer resume and ask about their data." />}
    </div>
  );
}

export function OfferTimes({ appId }: { appId: string }) {
  const [slots, setSlots] = useState<string[]>(['']);
  const [f, setF] = useState({ mode: 'video', duration_min: 45, location: '' });
  const [res, setRes] = useState<{ link: string; left_out: number; calendar_busy?: number; calendars_unread?: number } | null>(null);
  const { run, busy } = useAction();
  return (
    <section className="card col gap8">
      <h2 className="h3">Let them pick a time</h2>
      <p className="mu small">Offer a few times. Times when you or the interviewers already have an interview are left out.</p>
      {slots.map((s, i) => (
        <input key={i} className="in" type="datetime-local" value={s} aria-label={`Time ${i + 1}`} onChange={(e) => { const n = [...slots]; n[i] = e.target.value; setSlots(n); }} />
      ))}
      <div className="row wrap gap8">
        {slots.length < 10 && <button className="btn link sm" onClick={() => setSlots([...slots, ''])}>Add another time</button>}
        <select className="in" style={{ width: 'auto' }} value={f.mode} onChange={(e) => setF({ ...f, mode: e.target.value })} aria-label="How"><option value="video">Video</option><option value="phone">Phone</option><option value="in_person">In person</option></select>
        <input className="in" style={{ width: 110 }} type="number" min={5} max={480} value={f.duration_min} onChange={(e) => setF({ ...f, duration_min: Number(e.target.value) })} aria-label="Minutes" />
      </div>
      <button className="btn s sm" style={{ alignSelf: 'flex-start' }} disabled={busy || !slots.some(Boolean)} onClick={() => run(async () => {
        const r = await api.post<{ link: string; left_out: number; calendar_busy?: number; calendars_unread?: number }>(`/applications/${appId}/booking`, { ...f, slots: slots.filter(Boolean).map((s) => new Date(s).toISOString()) });
        setRes(r);
      })}>Make booking link</button>
      {res && <>{res.left_out > 0 && <span className="small">{res.left_out} time{res.left_out === 1 ? ' was' : 's were'} left out because someone is busy then{res.calendar_busy ? ` (${res.calendar_busy} from their calendars)` : ''}.</span>}{!!res.calendars_unread && <span className="small">{res.calendars_unread} connected calendar{res.calendars_unread === 1 ? " couldn't" : "s couldn't"} be read just now, so check those times with them.</span>}<LinkNote link={res.link} what="They pick one of these times from this link." /></>}
    </section>
  );
}

interface Result { id: string; name: string; status: string; submitted_at: string | null; late: boolean; score: number | null; max_score: number | null; percent: number | null; passed: boolean | null; questions: { id: string; kind: string; text: string; points: number }[]; answers: Record<string, unknown>; points: Record<string, number> }

export function TestsPanel({ appId }: { appId: string }) {
  const { flag, can } = useSession();
  const tests = useLoad(() => api.get<{ tests: { id: string; name: string }[] }>('/assessments'), []);
  const r = useLoad(() => api.get<{ results: Result[] }>(`/applications/${appId}/assessments`), [appId]);
  const [pick, setPick] = useState('');
  const [link, setLink] = useState<string | null>(null);
  const [pts, setPts] = useState<Record<string, string>>({});
  const { run, busy } = useAction();
  if (flag('assessments.tests') === false || !can('recruiter')) return null;
  return (
    <section className="card col gap8">
      <h2 className="h3">Tests</h2>
      <ErrorNote error={r.error} />
      {(r.data?.results || []).map((x) => (
        <div key={x.id} className="col gap4" style={{ borderTop: '1px solid var(--line2)', paddingTop: 8 }}>
          <span><span className="strong">{x.name}</span> <span className="mu small">{x.status === 'submitted' ? `${x.score} of ${x.max_score} (${x.percent}%)${x.passed ? ', passed' : ', below the pass mark'}${x.late ? ', handed in late' : ''} · ${fmt.dateTime(x.submitted_at)}` : x.status === 'started' ? 'Started' : 'Not started yet'}</span></span>
          {x.status === 'submitted' && x.questions.filter((q) => q.kind === 'short' || q.kind === 'link').map((q) => (
            <div key={q.id} className="col gap4">
              <span className="small">{q.text}</span>
              <span className="pre small note">{String(x.answers[q.id] ?? '(no answer)')}</span>
              <div className="row gap8"><input className="in" style={{ width: 90 }} type="number" min={0} max={q.points} placeholder={`of ${q.points}`} value={pts[`${x.id}.${q.id}`] ?? (x.points[q.id] ?? '')} onChange={(e) => setPts({ ...pts, [`${x.id}.${q.id}`]: e.target.value })} aria-label="Points" />
                <button className="btn s sm" disabled={busy} onClick={() => run(async () => { await api.post(`/assessment-results/${x.id}/review`, { points: { [q.id]: Number(pts[`${x.id}.${q.id}`] || 0) } }); r.reload(); }, 'Points saved')}>Give points</button></div>
            </div>
          ))}
        </div>
      ))}
      {(tests.data?.tests || []).length > 0 ? <div className="row wrap gap8">
        <select className="in grow" value={pick} onChange={(e) => setPick(e.target.value)} aria-label="Test"><option value="">Pick a test</option>{tests.data!.tests.map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}</select>
        <button className="btn s sm" disabled={busy || !pick} onClick={() => run(async () => { setLink((await api.post<{ link: string }>(`/applications/${appId}/assessments`, { assessment_id: pick })).link); r.reload(); })}>Make test link</button>
      </div> : <p className="mu small">Make a test on the Tests page first.</p>}
      {link && <LinkNote link={link} what="They take the test from this link within 7 days." />}
    </section>
  );
}

interface Checks { references_on: boolean; background_on: boolean; references: { id: string; name: string; relationship: string; status: string; answers: Record<string, { question: string; answer: string }> }[]; background: { id: string; checks: string[]; status: string; summary: string; report_url: string | null; updated_at: string }[] }
const CHECKS = ['identity', 'address', 'employment', 'education', 'criminal', 'credit', 'drug'];

export function ChecksPanel({ appId }: { appId: string }) {
  const { can } = useSession();
  const c = useLoad(() => api.get<Checks>(`/applications/${appId}/checks`), [appId]);
  const [ref, setRef] = useState({ referee_name: '', referee_email: '', relationship: '', candidate_agreed: false });
  const [bg, setBg] = useState<{ checks: string[]; consent_note: string }>({ checks: ['employment', 'education'], consent_note: '' });
  const [link, setLink] = useState<string | null>(null);
  const { run, busy } = useAction();
  if (!c.data || (!c.data.references_on && !c.data.background_on) || !can('recruiter')) return null;
  const d = c.data;
  return (
    <section className="card col gap8">
      <h2 className="h3">References and checks</h2>
      {d.references.map((r) => (
        <div key={r.id} className="col gap4"><span className="strong">{r.name} <span className="mu small">{r.relationship} · {r.status}</span></span>
          {Object.values(r.answers).map((a, i) => <span key={i} className="small"><span className="mu">{a.question}</span> {a.answer}</span>)}</div>
      ))}
      {d.references_on && <div className="col gap8">
        <div className="row wrap gap8">
          <input className="in grow" placeholder="Referee's name" value={ref.referee_name} onChange={(e) => setRef({ ...ref, referee_name: e.target.value })} aria-label="Referee's name" />
          <input className="in grow" type="email" placeholder="Email" value={ref.referee_email} onChange={(e) => setRef({ ...ref, referee_email: e.target.value })} aria-label="Referee's email" />
          <input className="in grow" placeholder="How they know the candidate" value={ref.relationship} onChange={(e) => setRef({ ...ref, relationship: e.target.value })} aria-label="Relationship" />
        </div>
        <label className="check"><input type="checkbox" checked={ref.candidate_agreed} onChange={(e) => setRef({ ...ref, candidate_agreed: e.target.checked })} />The candidate named this referee and agreed to the check</label>
        <button className="btn s sm" style={{ alignSelf: 'flex-start' }} disabled={busy || !ref.referee_name || !ref.candidate_agreed} onClick={() => run(async () => { setLink((await api.post<{ link: string }>(`/applications/${appId}/references`, ref)).link); setRef({ referee_name: '', referee_email: '', relationship: '', candidate_agreed: false }); c.reload(); })}>Make reference link</button>
        {link && <LinkNote link={link} what="The referee answers from this link within 14 days." />}
      </div>}
      {d.background.map((b) => (
        <div key={b.id} className="col gap4"><span className="strong">Background check: {b.status.replace('_', ' ')} <span className="mu small">{b.checks.join(', ')} · {fmt.date(b.updated_at)}</span></span>
          {b.summary && <span className="small">{b.summary}</span>}{b.report_url && <a className="small" href={b.report_url} target="_blank" rel="noreferrer noopener">Partner's report</a>}</div>
      ))}
      {d.background_on && can('admin') && <div className="col gap8">
        <div className="row wrap gap8">{CHECKS.map((k) => <label key={k} className="check"><input type="checkbox" checked={bg.checks.includes(k)} onChange={(e) => setBg({ ...bg, checks: e.target.checked ? [...bg.checks, k] : bg.checks.filter((x) => x !== k) })} />{k}</label>)}</div>
        <input className="in" placeholder="How the candidate gave written consent (for example, signed form on 2 Jan)" value={bg.consent_note} onChange={(e) => setBg({ ...bg, consent_note: e.target.value })} aria-label="Consent" />
        <button className="btn s sm" style={{ alignSelf: 'flex-start' }} disabled={busy || bg.consent_note.trim().length < 5 || !bg.checks.length} onClick={() => run(async () => { await api.post(`/applications/${appId}/background-check`, bg); c.reload(); }, 'Asked the verification partner')}>Start background check</button>
      </div>}
    </section>
  );
}

/** Settings: the background verification partner. */
export function BgvSettings() {
  const { flag } = useSession();
  const g = useLoad(() => api.get<{ connected: boolean; provider: string | null; endpoint: string | null; callback_url: string }>('/background-checks/partner'), []);
  const [f, setF] = useState({ provider: 'authbridge', endpoint: '', api_key: '' });
  const [secret, setSecret] = useState<string | null>(null);
  const { run, busy } = useAction();
  if (flag('checks.background') === false || !g.data) return null;
  return (
    <section className="card col gap8" style={{ maxWidth: 720 }}>
      <h2 className="h3">Background checks</h2>
      <p className="mu small">{g.data.connected ? `Connected: ${g.data.provider} at ${g.data.endpoint}.` : 'Connect your verification partner (AuthBridge, SpringVerify, IDfy) through its API, or a webhook adapter. You need your own account with the partner.'}</p>
      <div className="row wrap">
        <select className="in" style={{ width: 'auto' }} value={f.provider} onChange={(e) => setF({ ...f, provider: e.target.value })} aria-label="Partner"><option value="authbridge">AuthBridge</option><option value="springverify">SpringVerify</option><option value="idfy">IDfy</option><option value="webhook">Webhook</option></select>
        <input className="in grow" placeholder="https:// address" value={f.endpoint} onChange={(e) => setF({ ...f, endpoint: e.target.value })} aria-label="Address" />
        <input className="in" type="password" autoComplete="off" placeholder="Key" value={f.api_key} onChange={(e) => setF({ ...f, api_key: e.target.value })} aria-label="Key" />
        <button className="btn s" disabled={busy || !f.endpoint} onClick={() => run(async () => { setSecret((await api.put<{ callback_secret: string }>('/background-checks/partner', f)).callback_secret); g.reload(); }, 'Connected')}>Connect</button>
      </div>
      {secret && <LinkNote link={`${g.data.callback_url}  secret: ${secret}`} what="The partner reports results to this address, signing each call with this secret (shown only now)." />}
    </section>
  );
}
