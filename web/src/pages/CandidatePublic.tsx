// Pages people open from private links: their own page, picking an
// interview time, a test and a reference form. Each token is after #,
// which browsers never send to a server.
import { useEffect, useState } from 'react';
import { request } from '../api';
import { ErrorNote, Loading } from '../components/ui';
import { fmt } from '../util';

const post = <T,>(p: string, b: unknown) => request<T>('POST', p, b as any, { auth: false });

function useToken() {
  const [t] = useState(() => window.location.hash.slice(1));
  useEffect(() => { if (t) history.replaceState(null, '', window.location.pathname); }, [t]);
  return t;
}

function Shell({ title, children }: { title: string; children: React.ReactNode }) {
  return <div className="public"><main className="page" style={{ maxWidth: 760, margin: '0 auto' }}><h1 className="h2">{title}</h1>{children}</main></div>;
}

function useData<T>(path: string, token: string) {
  const [d, setD] = useState<T | null>(null);
  const [err, setErr] = useState<string | null>(token ? null : 'This link is incomplete. Open the whole link you were sent.');
  const load = () => { if (token) post<T>(path, { token }).then(setD).catch((e) => setErr(e.message)); };
  useEffect(load, [path, token]);
  return { d, err, setErr, reload: load };
}

interface Me { name: string; company: string; privacy_email: string; applications: { id: string; job: string; status: string; applied_at: string }[]; interviews: { id: string; title: string; starts_at: string; duration_min: number; mode: string; location: string }[]; booking_waiting: { title: string }[]; tests_waiting: { name: string; until: string }[]; requests: { kind: string; status: string; reply: string; at: string }[] }
const KIND: Record<string, string> = { delete: 'Delete my data', export: 'Send me a copy of my data', correct: 'Correct my details', reschedule: 'Move my interview', other: 'Something else' };

export function MyPage() {
  const token = useToken();
  const { d, err, setErr, reload } = useData<Me>('/public/me', token);
  const [kind, setKind] = useState('export');
  const [note, setNote] = useState('');
  const [msg, setMsg] = useState<string | null>(null);
  const [file, setFile] = useState<File | null>(null);
  if (!d) return <Shell title="Your applications">{err ? <ErrorNote error={err} /> : <Loading />}</Shell>;
  const ask = async () => { setErr(null); try { const r = await post<{ message: string }>('/public/me/request', { token, kind, note }); setMsg(r.message); setNote(''); reload(); } catch (e) { setErr((e as Error).message); } };
  const upload = async () => {
    if (!file) return; setErr(null);
    const fd = new FormData(); fd.append('token', token); fd.append('resume', file);
    try { const r = await request<{ message: string }>('POST', '/public/me/resume', fd, { auth: false }); setMsg(r.message); setFile(null); } catch (e) { setErr((e as Error).message); }
  };
  return (
    <Shell title={`Hi ${d.name.split(' ')[0]}, here's where things stand with ${d.company}`}>
      <section className="card col gap8">{d.applications.map((a) => <div key={a.id} className="row"><span className="grow">{a.job} <span className="mu small">applied {fmt.date(a.applied_at)}</span></span><span className="bd">{a.status}</span></div>)}</section>
      {d.interviews.length > 0 && <section className="card col gap8"><h2 className="h3">Coming up</h2>{d.interviews.map((i) => <div key={i.id}>{i.title} <span className="mu small">{fmt.dateTime(i.starts_at)} · {i.duration_min} min · {i.mode.replace('_', ' ')}{i.location ? ` · ${i.location}` : ''}</span></div>)}</section>}
      {(d.booking_waiting.length > 0 || d.tests_waiting.length > 0) && <section className="card col gap8"><h2 className="h3">Waiting for you</h2>
        {d.booking_waiting.map((b, i) => <span key={i}>Pick a time for {b.title}, from the link the company sent you.</span>)}
        {d.tests_waiting.map((t, i) => <span key={i}>{t.name}, by {fmt.date(t.until)}, from the link the company sent you.</span>)}</section>}
      <section className="card col gap8"><h2 className="h3">Send a newer resume</h2>
        <input type="file" accept=".pdf,.docx,.doc,.rtf,.txt" onChange={(e) => setFile(e.target.files?.[0] || null)} aria-label="Resume" />
        <button className="btn s sm" style={{ alignSelf: 'flex-start' }} disabled={!file} onClick={upload}>Send resume</button></section>
      <section className="card col gap8"><h2 className="h3">Ask the company</h2>
        <select className="in" value={kind} onChange={(e) => setKind(e.target.value)} aria-label="What you'd like">{Object.entries(KIND).map(([k, v]) => <option key={k} value={k}>{v}</option>)}</select>
        <textarea className="in" rows={3} placeholder="Details" value={note} onChange={(e) => setNote(e.target.value)} aria-label="Details" />
        <button className="btn s sm" style={{ alignSelf: 'flex-start' }} onClick={ask}>Send</button>
        {d.requests.map((r, i) => <span key={i} className="small">{KIND[r.kind]}: {r.status === 'open' ? 'waiting for the company' : r.status}{r.reply ? `. ${r.reply}` : ''} <span className="mu">({fmt.date(r.at)})</span></span>)}
        {d.privacy_email && <span className="mu small">You can also write to {d.privacy_email}.</span>}</section>
      <ErrorNote error={err} />{msg && <p className="small">{msg}</p>}
    </Shell>
  );
}

export function BookPage() {
  const token = useToken();
  const { d, err, setErr } = useData<{ company: string; title: string; duration_min: number; mode: string; location: string; slots: { id: string; starts_at: string }[] }>('/public/book', token);
  const [done, setDone] = useState<{ starts_at: string; join_link: string | null } | null>(null);
  if (done) return <Shell title="You're booked"><p className="card">See you on {fmt.dateTime(done.starts_at)}.{done.join_link ? ' Join from this link at that time:' : ''} {done.join_link && <a href={done.join_link}>{done.join_link}</a>}</p></Shell>;
  if (!d) return <Shell title="Pick a time">{err ? <ErrorNote error={err} /> : <Loading />}</Shell>;
  const pick = async (id: string) => { setErr(null); try { setDone(await post('/public/book/pick', { token, slot_id: id })); } catch (e) { setErr((e as Error).message); } };
  return (
    <Shell title={`Pick a time for ${d.title}`}>
      <p className="mu">{d.company} · {d.duration_min} minutes · {d.mode.replace('_', ' ')}{d.location ? ` · ${d.location}` : ''}. Times are in your device's time zone.</p>
      <div className="col gap8">{d.slots.map((s) => <button key={s.id} className="btn s" onClick={() => pick(s.id)}>{fmt.dateTime(s.starts_at)}</button>)}</div>
      {!d.slots.length && <p>None of the offered times is still open. Please ask the company for new ones.</p>}
      <ErrorNote error={err} />
    </Shell>
  );
}

interface Q { id: string; kind: string; text: string; options: string[]; points: number }
export function TestPage() {
  const token = useToken();
  const { d, err, setErr, reload } = useData<{ company: string; name: string; instructions: string; time_limit_min: number | null; status: string; question_count: number; external_url: string | null; questions: Q[] }>('/public/test', token);
  const [qs, setQs] = useState<Q[] | null>(null);
  const [ans, setAns] = useState<Record<string, unknown>>({});
  const [done, setDone] = useState(false);
  useEffect(() => { if (d?.questions.length) setQs(d.questions); }, [d]);
  if (done || d?.status === 'submitted') return <Shell title="Handed in"><p className="card">Thank you. The company will be in touch.</p></Shell>;
  if (!d) return <Shell title="Test">{err ? <ErrorNote error={err} /> : <Loading />}</Shell>;
  const start = async () => { try { const r = await post<{ questions: Q[] }>('/public/test/start', { token }); setQs(r.questions); } catch (e) { setErr((e as Error).message); } };
  const submit = async () => { try { await post('/public/test/submit', { token, answers: ans }); setDone(true); } catch (e) { setErr((e as Error).message); reload(); } };
  return (
    <Shell title={`${d.name} for ${d.company}`}>
      {d.instructions && <p className="pre">{d.instructions}</p>}
      {!qs ? <section className="card col gap8"><span>{d.question_count} questions{d.time_limit_min ? `, ${d.time_limit_min} minutes from when you press Start` : ''}.</span><button className="btn" style={{ alignSelf: 'flex-start' }} onClick={start}>Start</button></section> : <>
        {qs.map((q, i) => (
          <section key={q.id} className="card col gap8">
            <span className="strong">{i + 1}. {q.text} <span className="mu small">({q.points} points)</span></span>
            {q.kind === 'choice' && q.options.map((o, k) => <label key={k} className="check"><input type="radio" name={q.id} checked={ans[q.id] === k} onChange={() => setAns({ ...ans, [q.id]: k })} />{o}</label>)}
            {q.kind === 'multi' && q.options.map((o, k) => { const cur = (ans[q.id] as number[]) || []; return <label key={k} className="check"><input type="checkbox" checked={cur.includes(k)} onChange={(e) => setAns({ ...ans, [q.id]: e.target.checked ? [...cur, k] : cur.filter((x) => x !== k) })} />{o}</label>; })}
            {q.kind === 'short' && <textarea className="in" rows={4} value={(ans[q.id] as string) || ''} onChange={(e) => setAns({ ...ans, [q.id]: e.target.value })} aria-label="Your answer" />}
            {q.kind === 'link' && <input className="in" placeholder="https://" value={(ans[q.id] as string) || ''} onChange={(e) => setAns({ ...ans, [q.id]: e.target.value })} aria-label="Link" />}
          </section>
        ))}
        {d.external_url && <p>Part of this test is on another site: <a href={d.external_url} target="_blank" rel="noreferrer noopener">{d.external_url}</a></p>}
        <button className="btn" style={{ alignSelf: 'flex-start' }} onClick={submit}>Hand in</button>
      </>}
      <ErrorNote error={err} />
    </Shell>
  );
}

export function ReferencePage() {
  const token = useToken();
  const { d, err, setErr } = useData<{ candidate: string; job: string; company: string; status: string; questions: string[] }>('/public/reference', token);
  const [ans, setAns] = useState<Record<string, string>>({});
  const [agree, setAgree] = useState(false);
  const [done, setDone] = useState<string | null>(null);
  if (done) return <Shell title="Thank you"><p className="card">{done}</p></Shell>;
  if (!d) return <Shell title="Reference">{err ? <ErrorNote error={err} /> : <Loading />}</Shell>;
  if (d.status !== 'sent') return <Shell title="Reference"><p className="card">This reference has already been answered.</p></Shell>;
  const send = async (decline: boolean) => { try { await post('/public/reference/answer', { token, decline, agree, answers: ans }); setDone(decline ? 'You declined to give a reference.' : 'Your answers were sent.'); } catch (e) { setErr((e as Error).message); } };
  return (
    <Shell title={`A reference for ${d.candidate}`}>
      <p className="mu">{d.company} is considering {d.candidate} for {d.job}, and {d.candidate} named you as a referee.</p>
      {d.questions.map((q, i) => <label key={i} className="f">{q}<textarea rows={3} value={ans[i] || ''} onChange={(e) => setAns({ ...ans, [i]: e.target.value })} /></label>)}
      <label className="check"><input type="checkbox" checked={agree} onChange={(e) => setAgree(e.target.checked)} />I agree to share these answers with {d.company}</label>
      <div className="row gap8"><button className="btn" disabled={!agree} onClick={() => send(false)}>Send answers</button><button className="btn s" onClick={() => send(true)}>I'd rather not give a reference</button></div>
      <ErrorNote error={err} />
    </Shell>
  );
}
