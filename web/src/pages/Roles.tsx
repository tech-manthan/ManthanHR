import { useState } from 'react';
import { api } from '../api';
import { useSession } from '../session';
import { Avatar, Dialog, Empty, ErrorNote, Loading, PageHead, Tabs, useAction, useLoad } from '../components/ui';
import type { Role, User } from '../types';
import { fmt } from '../util';

interface AuditRow { id: string; user_id: string | null; user_name: string | null; action: string; entity: string; entity_id: string | null; detail: any; at: string }

const ROLES: [Role, string][] = [['viewer', 'Viewer'], ['interviewer', 'Interviewer'], ['recruiter', 'Recruiter'], ['admin', 'Admin'], ['owner', 'Owner']];
const MATRIX: [string, Role][] = [
  ['See jobs and candidates', 'viewer'], ['Join their own interviews and fill in scorecards', 'interviewer'],
  ['Add jobs, upload resumes, move candidates, schedule interviews', 'recruiter'], ['Export lists', 'recruiter'],
  ['Manage the team, feature flags, AI providers and form keys', 'admin'], ['Erase a candidate\'s data', 'admin'], ['Company settings and plan', 'owner'],
];
const RANK: Record<string, number> = { viewer: 0, interviewer: 1, recruiter: 2, admin: 3, owner: 4 };

export default function Roles() {
  const { boot, can } = useSession();
  const [tab, setTab] = useState<'team' | 'roles' | 'audit'>('team');
  const users = useLoad(() => api.get<User[]>('/users'), []);
  const audit = useLoad(() => (tab === 'audit' ? api.get<AuditRow[]>('/audit?limit=100') : Promise.resolve(null)), [tab]);
  const [adding, setAdding] = useState(false);
  const { run, busy } = useAction();
  const admin = can('admin');
  const myRank = RANK[boot?.user.role || 'viewer'];

  return (
    <main className="page">
      <PageHead title="Team, roles and audit" sub="Who can do what, and a record of every change.">
        {admin && tab === 'team' && <button className="btn" onClick={() => setAdding(true)}>Add a person</button>}
      </PageHead>
      <Tabs value={tab} onChange={setTab} items={[['team', 'Team'], ['roles', 'What each role can do'], ['audit', 'Audit log']]} />

      {tab === 'team' && <section className="card flush">
        <ErrorNote error={users.error} retry={users.reload} />
        {users.loading && !users.data ? <Loading /> : (
          <div className="scroll-x"><table className="t stack">
            <thead><tr><th>Person</th><th>Role</th><th>Status</th><th>Two-step</th><th>Added</th></tr></thead>
            <tbody>{(users.data || []).map((u) => {
              const self = u.id === boot?.user.id;
              const editable = admin && !self && RANK[u.role] <= myRank;
              return (
                <tr key={u.id}>
                  <td className="lead"><span className="row gap8"><Avatar name={u.name} size="sm" /><span className="col" style={{ gap: 0 }}><span className="strong">{u.name}{self ? ' (you)' : ''}</span><span className="mu small">{u.email}</span></span></span></td>
                  <td>{editable ? <select value={u.role} disabled={busy} onChange={(e) => run(async () => { await api.patch(`/users/${u.id}`, { role: e.target.value }); users.reload(); }, 'Role changed')}>
                    {ROLES.filter(([r]) => RANK[r] <= myRank).map(([r, l]) => <option key={r} value={r}>{l}</option>)}
                  </select> : ROLES.find(([r]) => r === u.role)?.[1]}</td>
                  <td>{editable ? <button className="btn s sm" disabled={busy} onClick={() => run(async () => { await api.patch(`/users/${u.id}`, { active: !u.active }); users.reload(); }, u.active ? 'Turned off. They are signed out.' : 'Turned back on')}>{u.active ? 'Turn off' : 'Turn on'}</button> : <span className={u.active ? 'bd g' : 'bd'}>{u.active ? 'Active' : 'Off'}</span>}</td>
                  <td className="small">{u.two_step ? <>{'On '}{editable && <button className="btn ghost sm" disabled={busy} onClick={() => { if (confirm(`Reset two-step sign-in for ${u.name}? They'll be signed out and set it up again.`)) run(async () => { await api.post(`/users/${u.id}/two-step/reset`, {}); users.reload(); }, 'Reset. They are signed out.'); }}>Reset</button>}</> : <span className="mu">Off</span>}</td>
                  <td className="small">{fmt.date(u.created_at)}</td>
                </tr>
              );
            })}</tbody>
          </table></div>
        )}
      </section>}

      {tab === 'roles' && <section className="card flush"><div className="scroll-x"><table className="t">
        <thead><tr><th>Can</th>{ROLES.map(([r, l]) => <th key={r}>{l}</th>)}</tr></thead>
        <tbody>{MATRIX.map(([what, min]) => (
          <tr key={what}><td>{what}</td>{ROLES.map(([r]) => <td key={r}>{RANK[r] >= RANK[min] ? <span className="bd g">Yes</span> : <span className="mu">—</span>}</td>)}</tr>
        ))}</tbody>
      </table></div></section>}

      {tab === 'audit' && <section className="card flush">
        {!can('admin') ? <Empty>Only admins can see the audit log.</Empty> : <>
          <ErrorNote error={audit.error} retry={audit.reload} />
          {audit.loading && !audit.data ? <Loading /> : !audit.data?.length ? <Empty>Nothing recorded yet.</Empty> : (
            <div className="scroll-x"><table className="t stack">
              <thead><tr><th>When</th><th>Who</th><th>What</th><th>On</th></tr></thead>
              <tbody>{audit.data.map((a) => (
                <tr key={a.id}><td className="small lead">{fmt.dateTime(a.at)}</td><td>{a.user_name || 'System'}</td><td><code>{a.action}</code></td><td className="small mu">{a.entity}</td></tr>
              ))}</tbody>
            </table></div>
          )}
        </>}
      </section>}

      {adding && <AddUser myRank={myRank} onClose={() => setAdding(false)} onSaved={users.reload} />}
    </main>
  );
}

function AddUser({ myRank, onClose, onSaved }: { myRank: number; onClose: () => void; onSaved: () => void }) {
  const [f, setF] = useState({ name: '', email: '', role: 'recruiter', password: '' });
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true); setErr(null);
    try { await api.post('/users', f); onSaved(); onClose(); } catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };
  return (
    <Dialog title="Add a person" onClose={onClose} footer={<><button className="btn s" onClick={onClose}>Cancel</button><button className="btn" disabled={busy} onClick={save}>{busy ? 'Adding…' : 'Add'}</button></>}>
      <div className="col">
        <label className="f">Name<input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} /></label>
        <label className="f">Work email<input type="email" value={f.email} onChange={(e) => setF({ ...f, email: e.target.value })} /></label>
        <label className="f">Role<select value={f.role} onChange={(e) => setF({ ...f, role: e.target.value })}>{ROLES.filter(([r]) => RANK[r] <= myRank).map(([r, l]) => <option key={r} value={r}>{l}</option>)}</select></label>
        <label className="f">First password<input type="password" autoComplete="new-password" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} /><span className="hint">At least 10 characters. Give it to them yourself; ManthanHR doesn't send invite emails. They can change it in Settings.</span></label>
        <ErrorNote error={err} />
      </div>
    </Dialog>
  );
}
