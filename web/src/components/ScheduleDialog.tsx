import { useState } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api';
import { useBoot, useSession } from '../session';
import { CopyButton, Dialog, ErrorNote, useLoad } from './ui';
import type { AgentProfile, Interview, Invite, User } from '../types';
import { toLocalInput } from '../util';

/** Book an interview for one application and hand back the private join links. */
export default function ScheduleDialog({ applicationId, candidateName, jobTitle, onClose, onBooked }: {
  applicationId: string; candidateName: string; jobTitle: string; onClose: () => void; onBooked?: () => void;
}) {
  const boot = useBoot();
  const { flag } = useSession();
  const recordingOn = !!flag('interviews.recording');
  const agentsOn = !!flag('ai.agents');
  const extra = useLoad(async () => {
    const [users, agents, cards] = await Promise.all([
      api.get<User[]>('/users').catch(() => [] as User[]),
      agentsOn ? api.get<AgentProfile[]>('/ai/agents').catch(() => [] as AgentProfile[]) : Promise.resolve([] as AgentProfile[]),
      api.get<{ id: string; name: string }[]>('/scorecard-templates').catch(() => []),
    ]);
    return { users: users.filter((u) => u.active), agents: agents.filter((a) => a.enabled), cards };
  }, []);

  const start = new Date(Date.now() + 86400000);
  start.setMinutes(0, 0, 0);
  const [f, setF] = useState({
    title: `${jobTitle} interview with ${candidateName}`, starts_at: toLocalInput(start), duration_min: 45, mode: 'video', location: '',
    record: false, transcribe: false, agent_profile_id: '', scorecard_template_id: '', interviewers: [boot.user.id] as string[],
  });
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<{ interview: Interview; invites: Invite[] } | null>(null);

  const book = async () => {
    setBusy(true); setErr(null);
    try {
      const r = await api.post<{ interview: Interview; invites: Invite[] }>('/interviews', {
        application_id: applicationId, title: f.title, starts_at: new Date(f.starts_at).toISOString(), duration_min: Number(f.duration_min),
        mode: f.mode, location: f.location, record: f.record, transcribe: f.transcribe,
        agent_profile_id: f.agent_profile_id || null, scorecard_template_id: f.scorecard_template_id || null,
        interviewers: f.interviewers, observers: [],
      });
      setDone(r);
      onBooked?.();
    } catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };

  if (done) {
    return (
      <Dialog title="Interview booked" onClose={onClose} footer={<><Link className="btn s" to={`/interviews/${done.interview.id}`} onClick={onClose}>Open interview</Link><button className="btn" onClick={onClose}>Done</button></>}>
        <p>ManthanHR doesn't send invites by itself. Send each person their own link, for example in the invite email from the candidate's page.</p>
        <div className="col">
          {done.invites.map((i) => (
            <div key={i.participant_id} className="col gap4">
              <span className="strong">{i.name} <span className="mu small">({i.role}) {i.email}</span></span>
              <span className="row"><span className="code grow">{i.link}</span><CopyButton text={i.link} /></span>
            </div>
          ))}
        </div>
      </Dialog>
    );
  }

  const ivs = extra.data?.users || [];
  return (
    <Dialog title="Schedule an interview" onClose={onClose} wide footer={<><button className="btn s" onClick={onClose}>Cancel</button><button className="btn" disabled={busy} onClick={book}>{busy ? 'Booking…' : 'Book interview'}</button></>}>
      <label className="f">Title<input value={f.title} onChange={(e) => setF({ ...f, title: e.target.value })} /></label>
      <div className="row wrap">
        <label className="f grow">Date and time<input type="datetime-local" value={f.starts_at} onChange={(e) => setF({ ...f, starts_at: e.target.value })} /><span className="hint">Your time zone: {Intl.DateTimeFormat().resolvedOptions().timeZone}</span></label>
        <label className="f">Length<select value={f.duration_min} onChange={(e) => setF({ ...f, duration_min: Number(e.target.value) })}>{[15, 30, 45, 60, 90].map((m) => <option key={m} value={m}>{m} min</option>)}</select></label>
        <label className="f">Type<select value={f.mode} onChange={(e) => setF({ ...f, mode: e.target.value, agent_profile_id: e.target.value === 'video' ? f.agent_profile_id : '' })}>
          {flag('interviews.live') !== false && <option value="video">Video call</option>}<option value="phone">Phone</option><option value="in_person">In person</option>
        </select></label>
      </div>
      {f.mode !== 'video' && <label className="f">{f.mode === 'phone' ? 'Phone number or note' : 'Address'}<input value={f.location} onChange={(e) => setF({ ...f, location: e.target.value })} /></label>}
      <div className="f">Interviewers
        <div className="seg">{ivs.filter((u) => u.role !== 'viewer').map((u) => (
          <button key={u.id} type="button" className={f.interviewers.includes(u.id) ? 'on' : ''} onClick={() => setF({ ...f, interviewers: f.interviewers.includes(u.id) ? f.interviewers.filter((x) => x !== u.id) : [...f.interviewers, u.id] })}>{u.name}</button>
        ))}</div>
      </div>
      {(extra.data?.cards.length || 0) > 0 && (
        <label className="f">Scorecard<select value={f.scorecard_template_id} onChange={(e) => setF({ ...f, scorecard_template_id: e.target.value })}><option value="">None</option>{extra.data!.cards.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</select></label>
      )}
      {f.mode === 'video' && agentsOn && (
        <label className="f">AI agent in the call<select value={f.agent_profile_id} disabled={!recordingOn} onChange={(e) => setF({ ...f, agent_profile_id: e.target.value, transcribe: e.target.value ? true : f.transcribe })}>
          <option value="">No AI agent</option>{extra.data?.agents.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
        </select><span className="hint">{recordingOn
          ? 'The agent says it is an AI when it joins. It needs a transcript to take notes, so everyone is asked to agree, and it listens only if they all do.'
          : 'An AI agent needs transcripts, which are off for your company. An admin can turn on interviews.recording in Feature flags.'}</span></label>
      )}
      {recordingOn ? (
        <div className="col gap8">
          <label className="check"><input type="checkbox" checked={f.record} onChange={(e) => setF({ ...f, record: e.target.checked })} />Ask everyone to agree to recording</label>
          <label className="check"><input type="checkbox" checked={f.transcribe} onChange={(e) => setF({ ...f, transcribe: e.target.checked })} />Ask everyone to agree to a written transcript</label>
          <span className="mu small">Each person is asked before they join. If anyone says no, nothing is recorded or transcribed.</span>
        </div>
      ) : <p className="mu small">Recording and transcripts are off for your company. An admin can turn them on in Feature flags.</p>}
      <ErrorNote error={err} />
    </Dialog>
  );
}
