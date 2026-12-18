import { useState } from 'react';
import { api } from '../api';
import { useSession } from '../session';
import { ErrorNote, Loading, PageHead, Toggle, useAction, useLoad } from '../components/ui';
import type { Flag } from '../types';

const SOURCE: Record<string, string> = { default: 'Default', file: 'Server file', plan: 'Your plan', org: 'Set by your company', env: 'Server setting' };

export default function Flags() {
  const { can, refresh } = useSession();
  const flags = useLoad(() => api.get<Flag[]>('/flags'), []);
  const [q, setQ] = useState('');
  const { run, busy } = useAction();
  const admin = can('admin');
  const set = (f: Flag, value: unknown) => run(async () => { await api.put(`/flags/${f.key}`, { value }); await flags.reload(); refresh(); }, 'Saved. Everyone sees the change on their next screen.');
  const clear = (f: Flag) => run(async () => { await api.del(`/flags/${f.key}`); await flags.reload(); refresh(); }, 'Back to the default');
  const list = (flags.data || []).filter((f) => !q || `${f.key} ${f.description}`.toLowerCase().includes(q.toLowerCase()));

  return (
    <main className="page">
      <PageHead title="Feature flags" sub="Turn parts of ManthanHR on or off for your company. Changes apply at once, with no new install." />
      <div className="row"><input className="grow" style={{ maxWidth: 360 }} placeholder="Search flags" value={q} onChange={(e) => setQ(e.target.value)} /></div>
      <ErrorNote error={flags.error} retry={flags.reload} />
      {flags.loading && !flags.data ? <Loading /> : (
        <section className="card flush"><div className="scroll-x"><table className="t stack">
          <thead><tr><th>Flag</th><th>Value</th><th>Comes from</th><th></th></tr></thead>
          <tbody>{list.map((f) => (
            <tr key={f.key}>
              <td className="lead"><span className="strong">{f.description || f.key}</span><div className="mu small"><code>{f.key}</code></div></td>
              <td><Value f={f} disabled={!admin || !f.editable || busy} onSave={(v) => set(f, v)} /></td>
              <td className="small">{SOURCE[f.source] || f.source}{!f.editable && <div className="mu">Only the server owner can change this</div>}</td>
              <td>{admin && f.editable && f.company_value !== null && f.company_value !== undefined && <button className="btn link sm" disabled={busy} onClick={() => clear(f)}>Use default</button>}</td>
            </tr>
          ))}</tbody>
        </table></div></section>
      )}
    </main>
  );
}

function Value({ f, disabled, onSave }: { f: Flag; disabled: boolean; onSave: (v: unknown) => void }) {
  const [text, setText] = useState(Array.isArray(f.value) ? f.value.join(', ') : String(f.value ?? ''));
  if (typeof f.value === 'boolean') return <span className="row gap8"><Toggle label={f.key} on={f.value} disabled={disabled} onChange={onSave} />{f.value ? 'On' : 'Off'}</span>;
  if (disabled) return <span className="small">{Array.isArray(f.value) ? f.value.join(', ') : String(f.value ?? '—')}</span>;
  const parse = () => {
    if (Array.isArray(f.default) || Array.isArray(f.value)) return text.split(',').map((s) => s.trim()).filter(Boolean);
    if (typeof f.default === 'number') return Number(text);
    return text;
  };
  return (
    <span className="row gap8">
      <input value={text} onChange={(e) => setText(e.target.value)} style={{ minWidth: 160 }} />
      <button className="btn s sm" onClick={() => onSave(parse())}>Save</button>
    </span>
  );
}
