// Build the careers page from blocks, and the questions on the apply form.
import { useEffect, useState } from 'react';
import { api } from '../api';
import { useSession } from '../session';
import { ErrorNote, Loading, PageHead, useAction, useLoad } from '../components/ui';

export interface Block { type: string; text?: string; by?: string; title?: string; url?: string; items?: any[] }
export interface Question { id: string; label: string; kind: 'short' | 'long' | 'yesno' | 'choice'; options: string[]; required: boolean }

const KINDS: [string, string][] = [['heading', 'Heading'], ['text', 'Text'], ['list', 'List'], ['stats', 'Numbers'], ['quote', 'Quote'], ['video', 'Video link'], ['jobs', 'Open jobs']];
const fresh = (type: string): Block => ({
  heading: { type, text: '' }, text: { type, text: '' }, list: { type, title: '', items: [''] },
  stats: { type, items: [{ value: '', label: '' }] }, quote: { type, text: '', by: '' }, video: { type, url: '', title: '' }, jobs: { type, title: 'Open roles' },
} as Record<string, Block>)[type];

function BlockEditor({ b, set }: { b: Block; set: (b: Block) => void }) {
  switch (b.type) {
    case 'heading': return <input className="in" placeholder="Heading" aria-label="Heading" value={b.text || ''} onChange={(e) => set({ ...b, text: e.target.value })} />;
    case 'text': return <textarea className="in" rows={4} placeholder="Text" aria-label="Text" value={b.text || ''} onChange={(e) => set({ ...b, text: e.target.value })} />;
    case 'quote': return <><textarea className="in" rows={2} placeholder="What they said" aria-label="Quote" value={b.text || ''} onChange={(e) => set({ ...b, text: e.target.value })} /><input className="in" placeholder="Who said it" aria-label="Who said it" value={b.by || ''} onChange={(e) => set({ ...b, by: e.target.value })} /></>;
    case 'video': return <><input className="in" placeholder="https://www.youtube.com/watch?v=…" aria-label="Video link" value={b.url || ''} onChange={(e) => set({ ...b, url: e.target.value })} /><input className="in" placeholder="Title" aria-label="Video title" value={b.title || ''} onChange={(e) => set({ ...b, title: e.target.value })} /></>;
    case 'jobs': return <input className="in" placeholder="Title above the jobs" aria-label="Jobs title" value={b.title || ''} onChange={(e) => set({ ...b, title: e.target.value })} />;
    case 'list': return <><input className="in" placeholder="Title" aria-label="List title" value={b.title || ''} onChange={(e) => set({ ...b, title: e.target.value })} /><textarea className="in" rows={4} placeholder="One line each" aria-label="List lines" value={(b.items || []).join('\n')} onChange={(e) => set({ ...b, items: e.target.value.split('\n') })} /></>;
    case 'stats': return <>{(b.items || []).map((it, i) => <div key={i} className="row gap8"><input className="in" style={{ width: 110 }} placeholder="120" aria-label="Number" value={it.value} onChange={(e) => set({ ...b, items: b.items!.map((x, k) => (k === i ? { ...x, value: e.target.value } : x)) })} /><input className="in grow" placeholder="people" aria-label="What it counts" value={it.label} onChange={(e) => set({ ...b, items: b.items!.map((x, k) => (k === i ? { ...x, label: e.target.value } : x)) })} /></div>)}
      <button className="btn ghost sm" style={{ alignSelf: 'flex-start' }} onClick={() => set({ ...b, items: [...(b.items || []), { value: '', label: '' }] })}>Add a number</button></>;
    default: return null;
  }
}

export function QuestionsEditor({ qs, set }: { qs: Question[]; set: (q: Question[]) => void }) {
  const upd = (i: number, q: Partial<Question>) => set(qs.map((x, k) => (k === i ? { ...x, ...q } : x)));
  return (
    <div className="col gap8">
      {qs.map((q, i) => (
        <div key={i} className="card col gap8">
          <div className="row gap8 wrap">
            <input className="in grow" placeholder="Question" aria-label="Question" value={q.label} onChange={(e) => upd(i, { label: e.target.value })} />
            <select className="in" style={{ width: 'auto' }} aria-label="Answer type" value={q.kind} onChange={(e) => upd(i, { kind: e.target.value as Question['kind'] })}>
              <option value="short">Short answer</option><option value="long">Long answer</option><option value="yesno">Yes or no</option><option value="choice">Pick one</option>
            </select>
            <label className="check"><input type="checkbox" checked={q.required} onChange={(e) => upd(i, { required: e.target.checked })} />Required</label>
            <button className="btn ghost sm" onClick={() => set(qs.filter((_, k) => k !== i))}>Remove</button>
          </div>
          {q.kind === 'choice' && <textarea className="in" rows={3} placeholder="One choice per line" aria-label="Choices" value={q.options.join('\n')} onChange={(e) => upd(i, { options: e.target.value.split('\n') })} />}
        </div>
      ))}
      {qs.length < 10 && <button className="btn s sm" style={{ alignSelf: 'flex-start' }} onClick={() => set([...qs, { id: '', label: '', kind: 'short', options: [], required: false }])}>Add a question</button>}
    </div>
  );
}

export const cleanQuestions = (qs: Question[]) => qs.map((q) => ({ ...q, options: q.options.map((o) => o.trim()).filter(Boolean) }));

export default function CareersBuilder() {
  const { boot, can } = useSession();
  const r = useLoad(() => api.get<{ feature_on: boolean; blocks: Block[]; questions: Question[] }>('/careers-page'), []);
  const [blocks, setBlocks] = useState<Block[] | null>(null);
  const [qs, setQs] = useState<Question[]>([]);
  const [add, setAdd] = useState('text');
  const { run, busy } = useAction();
  useEffect(() => { if (r.data) { setBlocks(r.data.blocks || []); setQs(r.data.questions || []); } }, [r.data]);
  if (!r.data || !blocks) return <main className="page">{r.error ? <ErrorNote error={r.error} /> : <Loading />}</main>;
  const move = (i: number, d: number) => { const b = [...blocks]; const [x] = b.splice(i, 1); b.splice(i + d, 0, x); setBlocks(b); };
  const save = () => run(async () => {
    const clean = blocks.map((b) => (b.type === 'list' ? { ...b, items: (b.items || []).map((x: string) => x.trim()).filter(Boolean) } : b));
    const p = await api.put<{ blocks: Block[]; questions: Question[] }>('/careers-page', { blocks: clean, questions: cleanQuestions(qs) });
    setBlocks(p.blocks); setQs(p.questions);
  }, 'Careers page saved');
  const editable = can('admin') && r.data.feature_on;
  return (
    <main className="page">
      <PageHead title="Careers page" sub="Build your jobs page from blocks, and choose what the apply form asks.">{boot && <a className="btn s sm" href={`/careers/${boot.org.slug}`} target="_blank" rel="noreferrer">Open the page</a>}</PageHead>
      {!r.data.feature_on && <p className="note">The careers page builder is off for your company (careers.builder in Feature flags).</p>}
      <section className="card col gap8">
        <h2 className="h3">Blocks</h2>
        {!blocks.length && <p className="mu small">No blocks yet, so the page shows your company's About text and the open jobs.</p>}
        {blocks.map((b, i) => (
          <div key={i} className="card col gap8">
            <div className="row gap8"><span className="strong grow">{KINDS.find(([k]) => k === b.type)?.[1] || b.type}</span>
              <button className="btn ghost sm" disabled={!i} onClick={() => move(i, -1)} aria-label="Move up">↑</button>
              <button className="btn ghost sm" disabled={i === blocks.length - 1} onClick={() => move(i, 1)} aria-label="Move down">↓</button>
              <button className="btn ghost sm" onClick={() => setBlocks(blocks.filter((_, k) => k !== i))}>Remove</button></div>
            <BlockEditor b={b} set={(nb) => setBlocks(blocks.map((x, k) => (k === i ? nb : x)))} />
          </div>
        ))}
        {blocks.length < 30 && <div className="row gap8">
          <select className="in" style={{ width: 'auto' }} aria-label="Block type" value={add} onChange={(e) => setAdd(e.target.value)}>{KINDS.filter(([k]) => k !== 'jobs' || !blocks.some((b) => b.type === 'jobs')).map(([k, l]) => <option key={k} value={k}>{l}</option>)}</select>
          <button className="btn s sm" onClick={() => setBlocks([...blocks, fresh(add)])}>Add block</button>
        </div>}
      </section>
      <section className="card col gap8">
        <h2 className="h3">Questions on the apply form</h2>
        <p className="mu small">Asked for every job, unless a job has its own (on the job's page). Name, email, resume and the privacy notice are always there.</p>
        <QuestionsEditor qs={qs} set={setQs} />
      </section>
      {editable && <button className="btn" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={save}>Save</button>}
    </main>
  );
}
