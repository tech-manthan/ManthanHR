// Job boards: the feed link for a job, and posting it to the boards the
// company has connected. Nothing is posted until someone presses Post.
import { useState } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api';
import { useSession } from '../session';
import { CopyButton, Empty, ErrorNote, Loading, useAction, useLoad } from './ui';
import { fmt } from '../util';

interface Posting { id: string; board_id: string; name: string; board: string; status: string; url: string | null; error: string | null; updated_at: string }
interface Board { id: string; board: string; name: string; enabled: boolean }

const STATUS: Record<string, string> = { queued: 'Sending', posted: 'Posted', failed: "Didn't post", closing: 'Taking down', closed: 'Taken down' };

export function JobPostings({ jobId, open }: { jobId: string; open: boolean }) {
  const { can, flag } = useSession();
  const p = useLoad(() => api.get<{ postings: Posting[]; feed_url: string | null }>(`/jobs/${jobId}/postings`), [jobId]);
  const b = useLoad(() => api.get<{ multiposting: boolean; boards: Board[] }>('/job-boards').catch(() => ({ multiposting: false, boards: [] })), []);
  const [pick, setPick] = useState<string[]>([]);
  const { run, busy } = useAction();
  if (p.loading && !p.data) return <Loading />;
  if (!p.data) return <ErrorNote error={p.error} retry={p.reload} />;
  const posted = new Set(p.data.postings.filter((x) => x.status === 'posted' || x.status === 'queued').map((x) => x.board_id));
  const boards = (b.data?.boards || []).filter((x) => x.enabled && !posted.has(x.id));
  const multi = b.data?.multiposting && flag('jobs.multiposting') !== false;

  return (
    <div className="col gap16">
      {p.data.feed_url && <>
        <p className="mu">Job boards and Google can read your open jobs from this feed. Each job's link tells you which board a person came from.</p>
        <div className="row wrap"><span className="code grow">{p.data.feed_url}</span><CopyButton text={p.data.feed_url} label="Copy feed link" /></div>
      </>}
      {p.data.postings.length > 0 && (
        <div className="list">{p.data.postings.map((x) => (
          <div key={x.id} className="row wrap">
            <span className="grow col" style={{ gap: 2 }}>
              <span className="strong">{x.name}</span>
              <span className="mu small">{STATUS[x.status] || x.status} · {fmt.dateTime(x.updated_at)}{x.error ? ` · ${x.error}` : ''}</span>
            </span>
            {x.url && <a className="btn s sm" href={x.url} target="_blank" rel="noreferrer noopener">Open on the board</a>}
            {can('recruiter') && (x.status === 'posted' || x.status === 'failed') && (
              <button className="btn s sm" disabled={busy} onClick={() => run(async () => { await api.del(`/jobs/${jobId}/postings/${x.id}`); p.reload(); }, 'Taking it down')}>Take down</button>
            )}
          </div>
        ))}</div>
      )}
      {!multi ? <p className="mu small">To post to job boards from here, an admin turns on "jobs.multiposting" in Feature flags and adds a board in Settings.</p>
        : !can('recruiter') ? null
        : boards.length === 0 ? <Empty>{(b.data?.boards || []).length ? 'Posted to every connected board.' : <>No job boards connected yet. An admin adds them in <Link to="/settings">Settings</Link>.</>}</Empty>
        : <>
          <div className="col gap8">{boards.map((x) => (
            <label key={x.id} className="check"><input type="checkbox" checked={pick.includes(x.id)} onChange={(e) => setPick(e.target.checked ? [...pick, x.id] : pick.filter((i) => i !== x.id))} />{x.name}</label>
          ))}</div>
          {!open && <p className="mu small">Open the job first; only open jobs can be posted.</p>}
          <button className="btn" style={{ alignSelf: 'flex-start' }} disabled={busy || !pick.length || !open}
            onClick={() => run(async () => { await api.post(`/jobs/${jobId}/postings`, { board_ids: pick }); setPick([]); setTimeout(p.reload, 1500); }, 'Sending to the job boards')}>
            Post to {pick.length || ''} job board{pick.length === 1 ? '' : 's'}
          </button>
        </>}
    </div>
  );
}

const KINDS: [string, string][] = [['naukri', 'Naukri'], ['indeed', 'Indeed'], ['linkedin', 'LinkedIn Jobs'], ['foundit', 'foundit'], ['webhook', 'Webhook (n8n, Zapier or your own)']];

/** Settings: the company's job board accounts. */
export function BoardAccounts() {
  const l = useLoad(() => api.get<{ multiposting: boolean; boards: (Board & { endpoint: string; has_key: boolean })[] }>('/job-boards'), []);
  const [f, setF] = useState({ board: 'naukri', name: '', endpoint: '', api_key: '' });
  const { run, busy } = useAction();
  if (!l.data) return l.error ? <ErrorNote error={l.error} /> : null;
  return (
    <section className="card col gap16" style={{ maxWidth: 720 }}>
      <h2 className="h3">Job boards</h2>
      {!l.data.multiposting ? <p className="mu">Turn on "jobs.multiposting" in Feature flags to post jobs to boards from ManthanHR.</p> : <>
        <p className="mu">Add the posting address and key from a board's partner or employer API, or a webhook (such as an n8n workflow) that posts for you. ManthanHR sends the job when someone presses Post and takes it down when the job closes. It never scrapes any site.</p>
        {l.data.boards.map((x) => (
          <div key={x.id} className="row wrap">
            <span className="grow col" style={{ gap: 2 }}><span className="strong">{x.name}</span><span className="mu small">{x.endpoint}{x.has_key ? ' · key saved' : ''}</span></span>
            <button className="btn s sm" disabled={busy} onClick={() => run(async () => { await api.del(`/job-boards/${x.id}`); l.reload(); }, 'Removed')}>Remove</button>
          </div>
        ))}
        <form className="col gap8" onSubmit={(e) => { e.preventDefault(); run(async () => { await api.post('/job-boards', f); setF({ board: 'naukri', name: '', endpoint: '', api_key: '' }); l.reload(); }, 'Job board added'); }}>
          <div className="row wrap">
            <label className="f">Board<select className="in" value={f.board} onChange={(e) => setF({ ...f, board: e.target.value })}>{KINDS.map(([k, n]) => <option key={k} value={k}>{n}</option>)}</select></label>
            <label className="f grow">Name (optional)<input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} /></label>
          </div>
          <label className="f">Posting address<input required value={f.endpoint} onChange={(e) => setF({ ...f, endpoint: e.target.value })} placeholder="https://" /></label>
          <label className="f">Key<input type="password" autoComplete="off" value={f.api_key} onChange={(e) => setF({ ...f, api_key: e.target.value })} /><span className="hint">Kept encrypted and never shown again.</span></label>
          <button className="btn" style={{ alignSelf: 'flex-start' }} disabled={busy}>Add job board</button>
        </form>
      </>}
    </section>
  );
}
