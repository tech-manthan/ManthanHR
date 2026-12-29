// Approvals: ask the people you pick to say yes in turn, and see where a
// job or offer stands.
import { useState } from 'react';
import { api } from '../api';
import { useSession } from '../session';
import { ErrorNote, useAction, useLoad } from './ui';
import { fmt } from '../util';

interface Step { position: number; approver: string; status: string; comment: string; decided_at: string | null }
interface Approval { id: string; status: string; requested_by: string | null; note: string; created_at: string; steps: Step[] }
interface TeamUser { id: string; name: string; role: string; active: boolean }

const WORD: Record<string, string> = { pending: 'Waiting', waiting: 'Next', approved: 'Approved', rejected: 'Turned down', skipped: 'Skipped', cancelled: 'Cancelled' };

export function ApprovalChain({ kind, subjectId, onChange }: { kind: 'job' | 'offer'; subjectId: string; onChange?: () => void }) {
  const { can, boot } = useSession();
  const l = useLoad(() => api.get<{ approvals: Approval[] }>(`/approvals?kind=${kind}&subject_id=${subjectId}`), [kind, subjectId]);
  const team = useLoad(() => api.get<TeamUser[]>('/users').catch(() => []), []);
  const [pick, setPick] = useState<string[]>([]);
  const [note, setNote] = useState('');
  const { run, busy } = useAction();
  const latest = l.data?.approvals[0];
  const others = (team.data || []).filter((u) => u.active && u.role !== 'viewer' && u.id !== boot?.user.id);
  return (
    <div className="col gap8">
      <ErrorNote error={l.error} />
      {latest && (
        <div className="col gap4">
          <span className="small">{WORD[latest.status] || latest.status}{latest.requested_by ? `, asked by ${latest.requested_by}` : ''} on {fmt.date(latest.created_at)}{latest.note ? ` · ${latest.note}` : ''}</span>
          {latest.steps.map((s) => <span key={s.position} className="mu small">{s.position + 1}. {s.approver}: {WORD[s.status] || s.status}{s.comment ? ` (“${s.comment}”)` : ''}</span>)}
        </div>
      )}
      {can('recruiter') && (!latest || latest.status !== 'pending') && (latest?.status !== 'approved') && <>
        <span className="small">Ask for approval, in this order:</span>
        <div className="row wrap gap8">{others.map((u) => (
          <label key={u.id} className="check"><input type="checkbox" checked={pick.includes(u.id)} onChange={(e) => setPick(e.target.checked ? [...pick, u.id] : pick.filter((x) => x !== u.id))} />{pick.includes(u.id) ? `${pick.indexOf(u.id) + 1}. ` : ''}{u.name}</label>
        ))}</div>
        <input className="in" placeholder="Note for the approvers (optional)" value={note} onChange={(e) => setNote(e.target.value)} />
        <button className="btn s sm" style={{ alignSelf: 'flex-start' }} disabled={busy || !pick.length}
          onClick={() => run(async () => { await api.post('/approvals', { kind, subject_id: subjectId, approver_ids: pick, note }); setPick([]); setNote(''); l.reload(); onChange?.(); }, 'Sent for approval')}>Ask for approval</button>
      </>}
    </div>
  );
}

interface Waiting { id: string; kind: string; subject_id: string; title: string | null; requested_by: string | null; note: string; created_at: string }

/** What waits on the signed-in person, with Approve and Turn down. */
export function WaitingOnMe() {
  const l = useLoad(() => api.get<{ waiting_on_me: Waiting[] }>('/approvals'), []);
  const [comment, setComment] = useState<Record<string, string>>({});
  const { run, busy } = useAction();
  const items = l.data?.waiting_on_me || [];
  if (!items.length) return null;
  const decide = (id: string, approve: boolean) => run(async () => { await api.post(`/approvals/${id}/decide`, { approve, comment: comment[id] || '' }); l.reload(); }, approve ? 'Approved' : 'Turned down');
  return (
    <section className="card col gap16">
      <h2 className="h3">Waiting on your approval</h2>
      <div className="list">{items.map((w) => (
        <div key={w.id} className="col gap8">
          <span><span className="strong">{w.kind === 'job' ? 'Job' : 'Offer'}: {w.title || 'Untitled'}</span> <span className="mu small">asked by {w.requested_by || 'someone'} on {fmt.date(w.created_at)}{w.note ? ` · ${w.note}` : ''}</span></span>
          <div className="row wrap gap8">
            <input className="in grow" placeholder="Comment (optional)" value={comment[w.id] || ''} onChange={(e) => setComment({ ...comment, [w.id]: e.target.value })} />
            <button className="btn sm" disabled={busy} onClick={() => decide(w.id, true)}>Approve</button>
            <button className="btn s sm" disabled={busy} onClick={() => decide(w.id, false)}>Turn down</button>
          </div>
        </div>
      ))}</div>
    </section>
  );
}
