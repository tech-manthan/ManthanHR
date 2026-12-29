// When a job opens: past applicants who fit it and agreed to be kept on
// file, and one drafted email each. HR sends them from their own mailbox;
// ManthanHR never sends them.
import { useEffect, useState } from 'react';
import { api } from '../api';
import { CopyButton, Empty, ErrorNote, Loading, useAction, useLoad } from './ui';

interface Person { candidate_id: string; name: string; location: string | null; skills: string[]; score: number; reasons: string[] }
interface Draft { candidate_id: string; name: string; email: string; subject: string; body: string; mailto: string | null; status?: string }

export function TalentPool({ jobId, open }: { jobId: string; open: boolean }) {
  const r = useLoad(() => api.get<{ people: Person[]; starter: { subject: string; body: string } }>(`/jobs/${jobId}/talent-pool`), [jobId]);
  const past = useLoad(() => api.get<{ id: string; subject: string; created_at: string; people: number; sent: number }[]>(`/jobs/${jobId}/campaigns`), [jobId]);
  const [pick, setPick] = useState<Set<string>>(new Set());
  const [msg, setMsg] = useState({ subject: '', body: '' });
  const [camp, setCamp] = useState<{ id: string; drafts: Draft[] } | null>(null);
  const { run, busy } = useAction();
  useEffect(() => { if (r.data) setMsg(r.data.starter); }, [r.data]);
  if (!r.data) return r.error ? <ErrorNote error={r.error} /> : <Loading />;
  const mark = (d: Draft, status: string) => run(async () => {
    await api.put(`/campaigns/${camp!.id}/people/${d.candidate_id}`, { status });
    setCamp({ ...camp!, drafts: camp!.drafts.map((x) => (x.candidate_id === d.candidate_id ? { ...x, status } : x)) });
    past.reload();
  });
  if (camp) return (
    <div className="col gap8">
      <p className="small">One email each, ready to send from your own email. Open each one, send it, then mark it sent. ManthanHR doesn't send them.</p>
      {camp.drafts.map((d) => (
        <div key={d.candidate_id} className="card col gap8">
          <div className="row gap8 wrap"><span className="strong grow">{d.name} <span className="mu small">{d.email}</span></span>
            {d.status === 'sent' ? <span className="bd g">Sent</span> : d.status === 'skipped' ? <span className="bd">Skipped</span> : <>
              {d.mailto && <a className="btn s sm" href={d.mailto}>Open in my email</a>}
              <CopyButton text={`${d.subject}\n\n${d.body}`} label="Copy" />
              <button className="btn sm" disabled={busy} onClick={() => mark(d, 'sent')}>Mark sent</button>
              <button className="btn ghost sm" disabled={busy} onClick={() => mark(d, 'skipped')}>Skip</button>
            </>}
          </div>
          <span className="small strong">{d.subject}</span>
          <p className="pre small" style={{ margin: 0 }}>{d.body}</p>
        </div>
      ))}
      <button className="btn ghost sm" style={{ alignSelf: 'flex-start' }} onClick={() => { setCamp(null); setPick(new Set()); r.reload(); }}>Back to the talent pool</button>
    </div>
  );
  const people = r.data.people;
  return (
    <div className="col gap8">
      <p className="mu small">Past applicants who fit this job and agreed to be kept on file. People who asked not to hear about other jobs, or were emailed in the last month, aren't shown.</p>
      {!people.length ? <Empty>Nobody in the talent pool fits this job yet.</Empty> : <>
        {people.map((p) => (
          <label key={p.candidate_id} className="check card">
            <input type="checkbox" checked={pick.has(p.candidate_id)} onChange={(e) => { const n = new Set(pick); e.target.checked ? n.add(p.candidate_id) : n.delete(p.candidate_id); setPick(n); }} />
            <span className="col" style={{ gap: 2 }}><span className="strong">{p.name} <span className="bd">{Math.round(p.score)}</span></span><span className="mu small">{[p.location, p.skills.slice(0, 5).join(', ')].filter(Boolean).join(' · ')}</span></span>
          </label>
        ))}
        <label className="f">Subject<input value={msg.subject} onChange={(e) => setMsg({ ...msg, subject: e.target.value })} /></label>
        <label className="f">Message<textarea rows={8} value={msg.body} onChange={(e) => setMsg({ ...msg, body: e.target.value })} /><span className="hint">{'{{first_name}}, {{job_title}}, {{job_link}}, {{matched_skills}} and {{my_name}} are filled in for each person.'}</span></label>
        {!open && <p className="note small">Open the job first, so people can apply from the email.</p>}
        <button className="btn" style={{ alignSelf: 'flex-start' }} disabled={busy || !pick.size || !open} onClick={() => run(async () => setCamp(await api.post(`/jobs/${jobId}/campaigns`, { candidate_ids: [...pick], ...msg })))}>Draft {pick.size || ''} email{pick.size === 1 ? '' : 's'}</button>
      </>}
      {!!past.data?.length && <div className="col gap4"><span className="ov">Earlier emails</span>{past.data.map((c) => (
        <button key={c.id} className="btn ghost sm" style={{ alignSelf: 'flex-start' }} onClick={() => run(async () => setCamp(await api.get(`/campaigns/${c.id}`)))}>{c.subject}: {c.sent} of {c.people} sent</button>
      ))}</div>}
    </div>
  );
}
