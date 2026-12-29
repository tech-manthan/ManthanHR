// Tests: make a quiz, then send it from a candidate's page.
import { useState } from 'react';
import { api } from '../api';
import { Empty, ErrorNote, PageHead, useAction, useLoad } from '../components/ui';

interface Q { id: string; kind: 'choice' | 'multi' | 'short' | 'link'; text: string; options: string[]; answer: number[]; points: number }
const blank = (n: number): Q => ({ id: `q${n}`, kind: 'choice', text: '', options: ['', ''], answer: [0], points: 1 });

export default function Tests() {
  const l = useLoad(() => api.get<{ feature_on: boolean; tests: { id: string; name: string; questions: Q[]; time_limit_min: number | null; pass_percent: number }[] }>('/assessments'), []);
  const [f, setF] = useState({ name: '', instructions: '', time_limit_min: '', pass_percent: 60 });
  const [qs, setQs] = useState<Q[]>([blank(1)]);
  const { run, busy } = useAction();
  const set = (i: number, q: Partial<Q>) => setQs(qs.map((x, k) => (k === i ? { ...x, ...q } : x)));
  return (
    <main className="page">
      <PageHead title="Tests" sub="Quizzes and tasks for candidates. Choice questions are marked for you." />
      <ErrorNote error={l.error} />
      {l.data && !l.data.feature_on && <div className="note">Turn on "assessments.tests" in Feature flags to send tests.</div>}
      <section className="card col gap8">
        {!l.data?.tests.length ? <Empty>No tests yet.</Empty> : l.data.tests.map((t) => (
          <div key={t.id} className="row"><span className="grow">{t.name} <span className="mu small">{t.questions.length} questions{t.time_limit_min ? ` · ${t.time_limit_min} min` : ''} · pass at {t.pass_percent}%</span></span>
            <button className="btn link sm" disabled={busy} onClick={() => run(async () => { await api.del(`/assessments/${t.id}`); l.reload(); }, 'Removed')}>Remove</button></div>
        ))}
      </section>
      {l.data?.feature_on && <section className="card col gap8">
        <h2 className="h3">New test</h2>
        <div className="row wrap">
          <label className="f grow">Name<input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} /></label>
          <label className="f">Minutes (optional)<input type="number" min={1} max={600} value={f.time_limit_min} onChange={(e) => setF({ ...f, time_limit_min: e.target.value })} /></label>
          <label className="f">Pass mark %<input type="number" min={0} max={100} value={f.pass_percent} onChange={(e) => setF({ ...f, pass_percent: Number(e.target.value) })} /></label>
        </div>
        <label className="f">Instructions<textarea rows={2} value={f.instructions} onChange={(e) => setF({ ...f, instructions: e.target.value })} /></label>
        {qs.map((q, i) => (
          <div key={i} className="card col gap8">
            <div className="row wrap gap8">
              <select className="in" style={{ width: 'auto' }} value={q.kind} onChange={(e) => set(i, { kind: e.target.value as Q['kind'] })} aria-label="Kind"><option value="choice">One choice</option><option value="multi">Several choices</option><option value="short">Written answer</option><option value="link">Link to work elsewhere</option></select>
              <input className="in" style={{ width: 90 }} type="number" min={0} max={100} value={q.points} onChange={(e) => set(i, { points: Number(e.target.value) })} aria-label="Points" />
              <button className="btn link sm" onClick={() => setQs(qs.filter((_, k) => k !== i))}>Remove question</button>
            </div>
            <input className="in" placeholder="Question" value={q.text} onChange={(e) => set(i, { text: e.target.value })} aria-label="Question" />
            {(q.kind === 'choice' || q.kind === 'multi') && <>
              {q.options.map((o, k) => (
                <div key={k} className="row gap8">
                  <input type={q.kind === 'choice' ? 'radio' : 'checkbox'} name={`right-${i}`} checked={q.answer.includes(k)} aria-label="Right answer"
                    onChange={(e) => set(i, { answer: q.kind === 'choice' ? [k] : e.target.checked ? [...q.answer, k] : q.answer.filter((x) => x !== k) })} />
                  <input className="in grow" placeholder={`Option ${k + 1}`} value={o} onChange={(e) => set(i, { options: q.options.map((x, j) => (j === k ? e.target.value : x)) })} aria-label={`Option ${k + 1}`} />
                </div>
              ))}
              {q.options.length < 10 && <button className="btn link sm" style={{ alignSelf: 'flex-start' }} onClick={() => set(i, { options: [...q.options, ''] })}>Add option</button>}
              <span className="mu small">Tick the right answer{q.kind === 'multi' ? 's' : ''}.</span>
            </>}
          </div>
        ))}
        <div className="row gap8">
          <button className="btn link" onClick={() => setQs([...qs, blank(qs.length + 1)])}>Add question</button>
          <button className="btn" disabled={busy || !f.name.trim()} onClick={() => run(async () => {
            await api.post('/assessments', { ...f, time_limit_min: f.time_limit_min ? Number(f.time_limit_min) : null, questions: qs.map((q, i) => ({ ...q, id: `q${i + 1}`, options: q.kind === 'choice' || q.kind === 'multi' ? q.options : [], answer: q.kind === 'choice' || q.kind === 'multi' ? q.answer : [] })) });
            setF({ name: '', instructions: '', time_limit_min: '', pass_percent: 60 }); setQs([blank(1)]); l.reload();
          }, 'Test saved')}>Save test</button>
        </div>
      </section>}
    </main>
  );
}
