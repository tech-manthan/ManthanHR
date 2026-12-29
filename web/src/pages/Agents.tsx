import { useEffect, useState } from 'react';
import { api } from '../api';
import { useSession } from '../session';
import { Confirm, Empty, ErrorNote, Loading, PageHead, Toggle, useAction, useLoad } from '../components/ui';
import type { AgentProfile, Provider, ProviderKind } from '../types';
import { splitList } from '../util';

const KIND_LABEL: Record<string, string> = {
  openai_compatible: 'OpenAI-compatible (OpenAI, OpenRouter, Groq, vLLM, LM Studio…)', anthropic: 'Anthropic Claude', ollama: 'Ollama (free, self-hosted)',
  gemini: 'Google Gemini', deepgram: 'Deepgram speech to text', elevenlabs: 'ElevenLabs voice', livekit_plugin: 'LiveKit plugin (set up on the agent machine)',
};
const ROLE_LABEL: Record<string, string> = { note_taker: 'Note-taker (listens, never speaks)', screener: 'Screener (asks set questions)', coach: 'Coach (speaks when asked)' };

export function ProviderForm({ onSaved, compact }: { onSaved: () => void; compact?: boolean }) {
  const kinds = useLoad(() => api.get<{ kinds: ProviderKind[] }>('/ai/providers').then((r) => r.kinds), []);
  const [f, setF] = useState({ name: '', kind: 'openai_compatible', base_url: '', api_key: '', models: '', embed: false });
  const [msg, setMsg] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const kind = kinds.data?.find((k) => k.kind === f.kind);

  const save = async () => {
    setBusy(true); setErr(null); setMsg(null);
    try {
      await api.post('/ai/providers', { name: f.name || KIND_LABEL[f.kind]?.split(' (')[0] || f.kind, kind: f.kind, purpose: f.embed ? 'embed' : undefined, base_url: f.base_url || null, api_key: f.api_key || null, models: splitList(f.models) });
      setMsg('Saved. Your key is stored encrypted and never shown again.');
      setF({ name: '', kind: f.kind, base_url: '', api_key: '', models: '', embed: false });
      onSaved();
    } catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };

  return (
    <div className="col">
      <div className="row wrap">
        <label className="f grow">Provider<select value={f.kind} onChange={(e) => setF({ ...f, kind: e.target.value })}>{(kinds.data || []).map((k) => <option key={k.kind} value={k.kind}>{KIND_LABEL[k.kind] || k.kind}</option>)}</select></label>
        {!compact && <label className="f grow">Name<input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} placeholder="For example, OpenRouter free" /></label>}
      </div>
      <label className="f">Address<input value={f.base_url} onChange={(e) => setF({ ...f, base_url: e.target.value })} placeholder={kind?.default_url || 'https://openrouter.ai/api/v1'} /><span className="hint">{kind?.default_url ? 'Leave empty to use the usual address.' : 'The full base address, ending in /v1 for most providers.'}</span></label>
      <label className="f">API key<input type="password" autoComplete="off" value={f.api_key} onChange={(e) => setF({ ...f, api_key: e.target.value })} placeholder={f.kind === 'ollama' ? 'Not needed for Ollama' : ''} /></label>
      <label className="f">Models<input value={f.models} onChange={(e) => setF({ ...f, models: e.target.value })} placeholder="gpt-4o-mini, llama-3.1-70b" /><span className="hint">Separate with commas. The first is the default.</span></label>
      {['openai_compatible', 'ollama', 'gemini'].includes(f.kind) && (
        <label className="row gap8 small"><input type="checkbox" checked={f.embed} onChange={(e) => setF({ ...f, embed: e.target.checked })} /> Use for matching by meaning (an embeddings model, such as nomic-embed-text or text-embedding-3-small)</label>
      )}
      <ErrorNote error={err} />
      {msg && <div className="note ok">{msg}</div>}
      <button className="btn s" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={save}>{busy ? 'Saving…' : 'Add provider'}</button>
    </div>
  );
}

export default function Agents() {
  const { can, flag } = useSession();
  const providers = useLoad(() => api.get<{ providers: Provider[]; kinds: ProviderKind[] }>('/ai/providers').catch(() => ({ providers: [], kinds: [] })), []);
  const agents = useLoad(() => api.get<AgentProfile[]>('/ai/agents'), []);
  const [sel, setSel] = useState<string | 'new' | null>(null);
  const { run, busy } = useAction();
  const [removing, setRemoving] = useState<Provider | null>(null);
  const [tests, setTests] = useState<Record<string, string>>({});
  useEffect(() => { if (sel === null && agents.data?.length) setSel(agents.data[0].id); }, [agents.data, sel]);
  const admin = can('admin');

  return (
    <main className="page">
      <PageHead title="AI agents" sub="Agents that join interview calls and take notes. Pick any model, paid or free.">
        {can('recruiter') && flag('ai.agents') !== false && <button className="btn" onClick={() => setSel('new')}>New agent</button>}
      </PageHead>
      {flag('ai.agents') === false && <div className="note warn">AI agents are off for your company. An admin can turn on ai.agents in Feature flags.</div>}
      <div className="split">
        <section className="card flush" style={{ flex: '1 1 260px', maxWidth: 340 }}>
          {agents.loading && !agents.data ? <Loading /> : !agents.data?.length ? <Empty>No agents yet.</Empty> : (
            <div className="list" style={{ padding: '0 16px' }}>{agents.data.map((a) => (
              <button key={a.id} className="row" style={{ background: sel === a.id ? '#FAFAFF' : 'none', border: 0, width: '100%', textAlign: 'left', cursor: 'pointer' }} onClick={() => setSel(a.id)}>
                <span className="grow col" style={{ gap: 0 }}><span className="strong">{a.name}</span><span className="mu small">{ROLE_LABEL[a.role]?.split(' (')[0]}</span></span>
                <span className={a.enabled ? 'bd g' : 'bd'}>{a.enabled ? 'On' : 'Off'}</span>
              </button>
            ))}</div>
          )}
        </section>
        <section className="main">
          {sel && <AgentForm key={sel} agent={agents.data?.find((a) => a.id === sel) || null} providers={providers.data?.providers || []} onSaved={(id) => { agents.reload(); setSel(id); }} />}
        </section>
      </div>

      <section className="card col gap16">
        <h2 className="h3">AI models and keys</h2>
        <p className="mu">Add the model providers your agents use. Keys are stored encrypted on your server.</p>
        <ErrorNote error={providers.error} />
        {providers.data?.providers.length ? (
          <div className="scroll-x"><table className="t stack">
            <thead><tr><th>Name</th><th>Kind</th><th>Models</th><th>Key</th><th></th></tr></thead>
            <tbody>{providers.data.providers.map((p) => (
              <tr key={p.id}>
                <td className="lead strong">{p.name}</td><td>{KIND_LABEL[p.kind]?.split(' (')[0] || p.kind}</td>
                <td className="small">{p.models.join(', ') || '—'}</td><td>{p.has_key ? <span className="bd g">Saved</span> : <span className="bd">None</span>}</td>
                <td><span className="row gap8">
                  {p.purpose === 'llm' && <button className="btn s sm" disabled={busy} onClick={() => run(async () => { const r = await api.post<any>(`/ai/providers/${p.id}/test`); setTests({ ...tests, [p.id]: r.ok ? `Works: ${r.model} answered "${String(r.reply).slice(0, 40)}"` : `Failed: ${r.error}` }); })}>Test</button>}
                  {admin && <button className="btn s sm" onClick={() => setRemoving(p)}>Remove</button>}
                </span>{tests[p.id] && <div className="small mu" style={{ marginTop: 4 }}>{tests[p.id]}</div>}</td>
              </tr>
            ))}</tbody>
          </table></div>
        ) : <p className="mu">No providers yet.</p>}
        {admin && flag('ai.providers') !== false ? <ProviderForm onSaved={providers.reload} /> : !admin && <p className="mu small">Only admins can add providers.</p>}
      </section>
      {removing && <Confirm title={`Remove ${removing.name}?`} yes="Remove" danger onClose={() => setRemoving(null)} body={<p>Agents that use it stop working until you pick another provider.</p>} onYes={async () => { await api.del(`/ai/providers/${removing.id}`); providers.reload(); }} />}
    </main>
  );
}

const BLANK: Omit<AgentProfile, 'id'> = {
  name: 'Interview note-taker', role: 'note_taker',
  instructions: 'Take short, factual notes of what the candidate says about their experience and skills. Map answers to the scorecard. Never judge the person or suggest a hiring decision.',
  announce_text: "Hi, I'm an AI note-taker. I'll take notes for the hiring team only if everyone has agreed, and I won't speak unless I'm asked.",
  llm_provider: null, llm_model: '', stt_provider: null, stt_model: '', tts_provider: null, tts_voice: '', speaks: false, enabled: true,
};

function AgentForm({ agent, providers, onSaved }: { agent: AgentProfile | null; providers: Provider[]; onSaved: (id: string) => void }) {
  const { can } = useSession();
  const [f, setF] = useState<Omit<AgentProfile, 'id'>>(agent ? { ...agent } : BLANK);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [ok, setOk] = useState(false);
  const by = (purpose: string) => providers.filter((p) => p.purpose === purpose && p.enabled);
  const models = (id: string | null) => providers.find((p) => p.id === id)?.models || [];
  const editable = can('recruiter');

  const save = async () => {
    setBusy(true); setErr(null); setOk(false);
    try {
      const body = { ...f, speaks: f.role !== 'note_taker' && f.speaks };
      const r = agent ? await api.put<AgentProfile>(`/ai/agents/${agent.id}`, body) : await api.post<AgentProfile>('/ai/agents', body);
      setOk(true);
      onSaved(r.id || agent?.id || '');
    } catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };

  const pick = (label: string, purpose: string, pk: 'llm_provider' | 'stt_provider' | 'tts_provider', mk: 'llm_model' | 'stt_model' | 'tts_voice', none: string) => (
    <div className="row wrap">
      <label className="f grow">{label}<select disabled={!editable} value={f[pk] || ''} onChange={(e) => setF({ ...f, [pk]: e.target.value || null, [mk]: models(e.target.value)[0] || '' })}>
        <option value="">{none}</option>{by(purpose).map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
      </select></label>
      <label className="f grow">{mk === 'tts_voice' ? 'Voice' : 'Model'}<input disabled={!editable || !f[pk]} list={`${mk}-list`} value={f[mk]} onChange={(e) => setF({ ...f, [mk]: e.target.value })} />
        <datalist id={`${mk}-list`}>{models(f[pk]).map((m) => <option key={m} value={m} />)}</datalist></label>
    </div>
  );

  return (
    <div className="card col gap16">
      <div className="row"><h2 className="h2 grow">{agent ? agent.name : 'New agent'}</h2><Toggle label="Agent on" on={f.enabled} disabled={!editable} onChange={(v) => setF({ ...f, enabled: v })} /><span>{f.enabled ? 'On' : 'Off'}</span></div>
      <label className="f">Name<input disabled={!editable} value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} /></label>
      <label className="f">What it does<select disabled={!editable} value={f.role} onChange={(e) => setF({ ...f, role: e.target.value })}>{Object.entries(ROLE_LABEL).map(([k, l]) => <option key={k} value={k}>{l}</option>)}</select></label>
      <label className="f">Instructions<textarea disabled={!editable} rows={4} value={f.instructions} onChange={(e) => setF({ ...f, instructions: e.target.value })} /></label>
      <label className="f">What it says when it joins<textarea disabled={!editable} rows={2} value={f.announce_text} onChange={(e) => setF({ ...f, announce_text: e.target.value })} /><span className="hint">It must tell people they are talking to an AI. ManthanHR won't save it otherwise.</span></label>
      {pick('Language model', 'llm', 'llm_provider', 'llm_model', 'None (transcript only)')}
      {pick('Speech to text', 'stt', 'stt_provider', 'stt_model', 'Pick one (needed to take notes)')}
      {f.role !== 'note_taker' && <>
        <label className="check"><input type="checkbox" disabled={!editable} checked={f.speaks} onChange={(e) => setF({ ...f, speaks: e.target.checked })} />The agent speaks in the call</label>
        {f.speaks && pick('Voice', 'tts', 'tts_provider', 'tts_voice', 'Pick a voice provider')}
      </>}
      <div className="note">The agent joins only video calls it is added to, says it is an AI, and listens only if everyone in the call has agreed. It never makes hiring decisions.</div>
      <ErrorNote error={err} />
      {ok && <div className="note ok">Saved.</div>}
      {editable && <button className="btn" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={save}>{busy ? 'Saving…' : 'Save agent'}</button>}
    </div>
  );
}
