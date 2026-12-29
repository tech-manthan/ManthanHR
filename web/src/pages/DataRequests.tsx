// What candidates asked about their data, and the company's answer.
import { useState } from 'react';
import { Link } from 'react-router-dom';
import { api, download } from '../api';
import { useSession } from '../session';
import { Empty, ErrorNote, PageHead, useAction, useLoad } from '../components/ui';
import { fmt } from '../util';

const KIND: Record<string, string> = { delete: 'Delete their data', export: 'A copy of their data', correct: 'Correct details', reschedule: 'Move an interview', other: 'Something else' };

export default function DataRequests() {
  const { can } = useSession();
  const l = useLoad(() => api.get<{ requests: { id: string; candidate_id: string | null; name: string; kind: string; note: string; status: string; reply: string; created_at: string }[] }>('/data-requests'), []);
  const [reply, setReply] = useState<Record<string, string>>({});
  const { run, busy } = useAction();
  return (
    <main className="page">
      <PageHead title="Candidate requests" sub="What people asked from their own page. Answers show there." />
      <ErrorNote error={l.error} />
      {!l.data?.requests.length ? <Empty>No requests.</Empty> : (
        <section className="card list">{l.data.requests.map((r) => (
          <div key={r.id} className="col gap8">
            <span><span className="strong">{KIND[r.kind]}</span> from {r.candidate_id ? <Link to={`/candidates/${r.candidate_id}`}>{r.name}</Link> : r.name} <span className="mu small">{fmt.date(r.created_at)} · {r.status}</span></span>
            {r.note && <span className="small pre">{r.note}</span>}
            {r.status !== 'open' ? r.reply && <span className="mu small">Answer: {r.reply}</span> : can('admin') && <>
              {r.kind === 'export' && r.candidate_id && <button className="btn s sm" style={{ alignSelf: 'flex-start' }} onClick={() => run(() => download(`/candidates/${r.candidate_id}/export-data`, `${r.name}.json`))}>Download their data</button>}
              {r.kind === 'delete' && r.candidate_id && <span className="small">Delete them from their candidate page, then mark this done.</span>}
              <div className="row wrap gap8">
                <input className="in grow" placeholder="Answer they'll see" value={reply[r.id] || ''} onChange={(e) => setReply({ ...reply, [r.id]: e.target.value })} aria-label="Answer" />
                <button className="btn s sm" disabled={busy} onClick={() => run(async () => { await api.post(`/data-requests/${r.id}`, { status: 'done', reply: reply[r.id] || '' }); l.reload(); }, 'Marked done')}>Done</button>
                <button className="btn link sm" disabled={busy || !reply[r.id]} onClick={() => run(async () => { await api.post(`/data-requests/${r.id}`, { status: 'refused', reply: reply[r.id] }); l.reload(); })}>Refuse</button>
              </div>
            </>}
          </div>
        ))}</section>
      )}
    </main>
  );
}
