import { useEffect, useState } from 'react';
import { Link, useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { api, download, qs } from '../api';
import { useBoot, useSession } from '../session';
import { Confirm, CopyButton, Dialog, Empty, ErrorNote, Loading, PageHead, Tabs, Toggle, useAction, useLoad, useToast } from '../components/ui';
import { JobPostings } from '../components/JobBoards';
import { TalentPool } from '../components/TalentPool';
import { cleanQuestions, QuestionsEditor, type Question } from './CareersBuilder';
import { ApprovalChain } from '../components/Approvals';
import UploadBox from '../components/UploadBox';
import type { Job } from '../types';
import { fmt, splitList } from '../util';

const statusBadge: Record<string, string> = { open: 'bd g', draft: 'bd y', closed: 'bd' };

export default function Jobs() {
  const { id } = useParams();
  const [params, setParams] = useSearchParams();
  const nav = useNavigate();
  const { can } = useSession();
  const { data: jobs, error, loading, reload } = useLoad(() => api.get<Job[]>('/jobs'), []);
  const creating = params.get('new') === '1';

  useEffect(() => {
    if (!id && jobs && jobs.length && window.innerWidth > 820) nav(`/jobs/${jobs[0].id}`, { replace: true });
  }, [id, jobs, nav]);

  const open = jobs?.filter((j) => j.status === 'open').length || 0;
  const drafts = jobs?.filter((j) => j.status === 'draft').length || 0;
  const selected = jobs?.find((j) => j.id === id) || null;

  return (
    <main className="page">
      <PageHead title="Jobs" sub={jobs ? `${open} open · ${drafts} drafts · ${jobs.length - open - drafts} closed` : ' '}>
        {can('recruiter') && <button className="btn" onClick={() => setParams({ new: '1' })}>New job</button>}
      </PageHead>
      <ErrorNote error={error} retry={reload} />
      {loading && !jobs ? <Loading /> : (
        <div className="split">
          <section className={`card flush ${id ? 'hide-mobile' : ''}`} style={{ flex: '1 1 300px', maxWidth: 380 }}>
            {jobs?.length === 0 && <Empty>No jobs yet.</Empty>}
            <div className="list" style={{ padding: '0 16px' }}>
              {jobs?.map((j) => (
                <Link key={j.id} to={`/jobs/${j.id}`} className="col gap4" style={{ color: 'var(--text)', background: j.id === id ? '#FAFAFF' : undefined }}>
                  <span className="row gap8"><span className="strong grow">{j.title}</span><span className={statusBadge[j.status] || 'bd'}>{j.status[0].toUpperCase() + j.status.slice(1)}</span></span>
                  <span className="mu small">{[j.location, j.remote ? 'Remote' : null].filter(Boolean).join(' · ') || 'No location'} · {j.applicants ?? 0} applicants</span>
                </Link>
              ))}
            </div>
          </section>
          {selected ? <JobDetail key={selected.id} job={selected} onChange={reload} /> : id && jobs ? <div className="main"><Empty>That job wasn't found.</Empty></div> : null}
        </div>
      )}
      {creating && <NewJob onClose={() => setParams({})} onCreated={(j) => { reload(); nav(`/jobs/${j.id}`); }} />}
    </main>
  );
}

function NewJob({ onClose, onCreated }: { onClose: () => void; onCreated: (j: Job) => void }) {
  const [f, setF] = useState({ title: '', description: '', employment_type: 'Full-time' });
  const [preview, setPreview] = useState<any>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const read = async () => {
    setErr(null);
    try { setPreview(await api.post('/jobs/parse', f)); } catch (e) { setErr((e as Error).message); }
  };
  const create = async () => {
    setBusy(true); setErr(null);
    try {
      const body: any = { ...f };
      if (preview) Object.assign(body, { required_skills: preview.required_skills, nice_skills: preview.nice_skills, min_years: preview.min_years, location: preview.location, remote: preview.remote });
      onCreated(await api.post<Job>('/jobs', body));
      onClose();
    } catch (e) { setErr((e as Error).message); setBusy(false); }
  };

  return (
    <Dialog title="New job" onClose={onClose} wide footer={<>
      <button className="btn s" onClick={onClose}>Cancel</button>
      <button className="btn s" onClick={read} disabled={!f.description.trim()}>Read the description</button>
      <button className="btn" onClick={create} disabled={busy || !f.title.trim() || !f.description.trim()}>{busy ? 'Saving…' : 'Create job'}</button>
    </>}>
      <label className="f">Job title<input value={f.title} onChange={(e) => setF({ ...f, title: e.target.value })} placeholder="Backend Engineer" /></label>
      <label className="f">Employment type<select value={f.employment_type} onChange={(e) => setF({ ...f, employment_type: e.target.value })}>{['Full-time', 'Part-time', 'Contract', 'Internship'].map((t) => <option key={t}>{t}</option>)}</select></label>
      <label className="f">Job description<textarea rows={10} value={f.description} onChange={(e) => { setF({ ...f, description: e.target.value }); setPreview(null); }} placeholder="Paste the whole job description. Lines like 'Required: Rust, Postgres' and '3+ years' help the scoring." /></label>
      {preview && (
        <div className="note col gap8">
          <span className="strong">ManthanHR will score applicants on:</span>
          <span>Must-have skills: {preview.required_skills.join(', ') || 'none found'}</span>
          <span>Nice to have: {preview.nice_skills.join(', ') || 'none found'}</span>
          <span>Experience: {preview.min_years != null ? `${preview.min_years}+ years` : 'not stated'} · Location: {preview.location || 'not stated'}{preview.remote ? ' · Remote' : ''}</span>
          <span className="small">You can change these after you create the job.</span>
        </div>
      )}
      <ErrorNote error={err} />
    </Dialog>
  );
}

function JobDetail({ job, onChange }: { job: Job; onChange: () => void }) {
  const boot = useBoot();
  const { can, flag } = useSession();
  const toast = useToast();
  const nav = useNavigate();
  const { run, busy } = useAction();
  const [tab, setTab] = useState<'desc' | 'scoring' | 'add' | 'boards' | 'export' | 'pool'>('desc');
  const [edit, setEdit] = useState({
    title: job.title, description: job.description, required: job.required_skills.join(', '), nice: job.nice_skills.join(', '),
    min_years: job.min_years ?? '', location: job.location || '', remote: job.remote,
  });
  const [del, setDel] = useState(false);
  const [exp, setExp] = useState({ format: flag('export.xlsx') === false ? 'csv' : 'xlsx', min_score: '', stages: [] as string[] });
  const editable = can('recruiter');
  const careersLink = `${boot.careers_url}/jobs/${job.id}`;

  const patch = (body: any, ok: string) => run(async () => { await api.patch(`/jobs/${job.id}`, body); onChange(); }, ok);
  const saveScoring = () => patch({
    title: edit.title, description: edit.description, required_skills: splitList(edit.required), nice_skills: splitList(edit.nice),
    min_years: edit.min_years === '' ? null : Number(edit.min_years), location: edit.location.trim() || null, remote: edit.remote,
  }, 'Saved. Scores are up to date.');

  const stages = Object.entries(job.by_stage || {});

  return (
    <section className="main col gap16">
      <div className="card col gap16">
        <Link to="/jobs" className="only-mobile">← Jobs</Link>
        <div className="row wrap">
          <div className="grow col gap4">
            <h2 className="h2">{job.title}</h2>
            <span className="mu">{[job.employment_type, job.location, job.remote ? 'Remote' : null].filter(Boolean).join(' · ')} · posted {fmt.date(job.created_at)}</span>
          </div>
          {editable && (
            <select className="in" style={{ width: 'auto' }} value={job.status} onChange={(e) => patch({ status: e.target.value }, 'Job updated')} aria-label="Job status">
              <option value="open">Open</option><option value="draft">Draft</option><option value="closed">Closed</option>
            </select>
          )}
          <Link className="btn" to={`/candidates?job=${job.id}`}>See ranked applicants</Link>
        </div>
        {flag('approvals.jobs') && job.status !== 'open' && <div className="note col gap8"><span className="strong">This job opens once it is approved.</span><ApprovalChain kind="job" subjectId={job.id} onChange={onChange} /></div>}
        <div className="row wrap gap8">
          <span className="ov">Pipeline</span>
          {stages.length === 0 ? <span className="mu small">No applicants yet</span> : stages.map(([s, n]) => <span key={s} className="bd">{s} {n}</span>)}
        </div>
      </div>

      <div className="card col gap16">
        <Tabs value={tab} onChange={(v) => setTab(v as typeof tab)} items={[['desc', 'Description'], ['scoring', 'Scoring'], ['add', 'Add applicants'], ...(flag('talent.campaigns') && can('recruiter') ? [['pool', 'Talent pool'] as [string, string]] : []), ['boards', 'Job boards'], ['export', 'Export']]} />

        {tab === 'boards' && <JobPostings jobId={job.id} open={job.status === 'open'} />}
        {tab === 'pool' && <TalentPool jobId={job.id} open={job.status === 'open'} />}

        {tab === 'desc' && (editable ? <>
          <label className="f">Job title<input value={edit.title} onChange={(e) => setEdit({ ...edit, title: e.target.value })} /></label>
          <label className="f">Job description<textarea rows={14} value={edit.description} onChange={(e) => setEdit({ ...edit, description: e.target.value })} /></label>
          {flag('integrations.hris') && <HrisFields job={job} onChange={onChange} />}
          {flag('careers.builder') && can('recruiter') && <JobQuestions jobId={job.id} />}
          <div className="row wrap">
            <button className="btn" disabled={busy} onClick={saveScoring}>Save changes</button>
            <span className="grow" />
            {can('admin') && <button className="btn s" onClick={() => setDel(true)}>Delete job</button>}
          </div>
        </> : <p style={{ whiteSpace: 'pre-wrap' }}>{job.description}</p>)}

        {tab === 'scoring' && <>
          <p className="mu">ManthanHR reads each resume against these points. Change them and every applicant is scored again.</p>
          <label className="f">Must-have skills<input disabled={!editable} value={edit.required} onChange={(e) => setEdit({ ...edit, required: e.target.value })} /><span className="hint">Separate with commas.</span></label>
          <label className="f">Nice-to-have skills<input disabled={!editable} value={edit.nice} onChange={(e) => setEdit({ ...edit, nice: e.target.value })} /></label>
          <div className="row wrap">
            <label className="f grow">Years of experience, at least<input disabled={!editable} type="number" min={0} step={0.5} value={edit.min_years} onChange={(e) => setEdit({ ...edit, min_years: e.target.value })} /></label>
            <label className="f grow">Location<input disabled={!editable} value={edit.location} onChange={(e) => setEdit({ ...edit, location: e.target.value })} /></label>
          </div>
          <div className="row"><Toggle label="Remote" on={edit.remote} disabled={!editable} onChange={(v) => setEdit({ ...edit, remote: v })} /><span>Remote job (location doesn't count against applicants)</span></div>
          {flag('screening.blind_mode') && <div className="note">Blind screening is on: names and photos are hidden from the score.</div>}
          {editable && <button className="btn" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={saveScoring}>Save and re-score</button>}
        </>}

        {tab === 'add' && <>
          {editable && flag('intake.manual_upload') !== false ? <UploadBox jobId={job.id} onDone={onChange} /> : <p className="mu">Your role can't add applicants.</p>}
          {flag('intake.careers_page') !== false && <>
            <div className="row"><Toggle label="Show on careers page" on={job.on_careers_page} disabled={!editable} onChange={(v) => patch({ on_careers_page: v }, v ? 'Now on your careers page' : 'Taken off your careers page')} /><span className="grow">Show this job on your careers page{job.status !== 'open' ? ' (only open jobs show)' : ''}</span></div>
            <div className="row wrap"><span className="code grow">{careersLink}</span><CopyButton text={careersLink} label="Copy apply link" /></div>
          </>}
          <p className="mu small">Google Forms, Microsoft Forms and email inboxes are set up in <Link to="/intake">Intake sources</Link>.</p>
        </>}

        {tab === 'export' && <>
          {!boot.permissions.export ? <p className="mu">Your role can't export candidates.</p> : <>
            <p className="mu">Download the ranked list with scores, matched skills and the reasons for each score.</p>
            <div className="row wrap">
              <label className="f">Format<select value={exp.format} onChange={(e) => setExp({ ...exp, format: e.target.value })}>{flag('export.xlsx') !== false && <option value="xlsx">Excel</option>}<option value="csv">CSV</option></select></label>
              <label className="f">Score at least<input type="number" min={0} max={100} value={exp.min_score} onChange={(e) => setExp({ ...exp, min_score: e.target.value })} placeholder="Any" /></label>
            </div>
            <div className="seg">{boot.stages.map((s) => <button key={s} className={exp.stages.includes(s) ? 'on' : ''} onClick={() => setExp({ ...exp, stages: exp.stages.includes(s) ? exp.stages.filter((x) => x !== s) : [...exp.stages, s] })}>{s}</button>)}</div>
            <span className="mu small">{exp.stages.length ? `Only ${exp.stages.join(', ')}` : 'All stages'}</span>
            <button className="btn" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={() => run(() => download(`/jobs/${job.id}/export${qs({ format: exp.format, min_score: exp.min_score, stages: exp.stages.join(',') })}`, `${job.title}.${exp.format}`), 'Downloaded')}>Download</button>
          </>}
        </>}
      </div>

      {del && <Confirm title={`Delete ${job.title}?`} danger yes="Delete job" onClose={() => setDel(false)}
        body={<p>This removes the job and its applications. The candidates stay in your talent pool. This can't be undone.</p>}
        onYes={async () => { await api.del(`/jobs/${job.id}`); toast('Job deleted'); onChange(); nav('/jobs'); }} />}
    </section>
  );
}

function HrisFields({ job, onChange }: { job: Job; onChange: () => void }) {
  const dir = useLoad(() => api.get<{ departments: string[]; managers: { name: string; email: string | null }[] }>('/hris/directory').catch(() => ({ departments: [], managers: [] })), []);
  const [f, setF] = useState({ department: job.department || '', hiring_manager: job.hiring_manager || '' });
  const { run, busy } = useAction();
  return (
    <div className="row wrap">
      <label className="f grow">Department<input list="hr-departments" value={f.department} onChange={(e) => setF({ ...f, department: e.target.value })} /></label>
      <label className="f grow">Hiring manager<input list="hr-managers" value={f.hiring_manager} onChange={(e) => setF({ ...f, hiring_manager: e.target.value })} /></label>
      <datalist id="hr-departments">{(dir.data?.departments || []).map((d) => <option key={d} value={d} />)}</datalist>
      <datalist id="hr-managers">{(dir.data?.managers || []).map((m) => <option key={m.name} value={m.name} />)}</datalist>
      <button className="btn s sm" style={{ alignSelf: 'flex-end' }} disabled={busy} onClick={() => run(async () => { await api.patch(`/jobs/${job.id}`, { department: f.department || null, hiring_manager: f.hiring_manager || null }); onChange(); }, 'Saved')}>Save</button>
    </div>
  );
}

// A job can ask its own questions on the apply form instead of the company's.
function JobQuestions({ jobId }: { jobId: string }) {
  const r = useLoad(() => api.get<{ questions: Question[] | null; effective: Question[] }>(`/jobs/${jobId}/questions`), [jobId]);
  const [own, setOwn] = useState<Question[] | null>(null);
  const { run, busy } = useAction();
  useEffect(() => { if (r.data) setOwn(r.data.questions); }, [r.data]);
  if (!r.data) return null;
  const save = (q: Question[] | null) => run(async () => { await api.put(`/jobs/${jobId}/questions`, { questions: q && cleanQuestions(q) }); r.reload(); }, 'Questions saved');
  return (
    <section className="card col gap8">
      <h3 className="h3">Questions on the apply form</h3>
      {own === null ? <>
        <p className="mu small">{r.data.effective.length ? `Uses the company's ${r.data.effective.length} question${r.data.effective.length === 1 ? '' : 's'}.` : 'No extra questions.'}</p>
        <button className="btn s sm" style={{ alignSelf: 'flex-start' }} onClick={() => setOwn(r.data!.effective)}>Ask different questions for this job</button>
      </> : <>
        <QuestionsEditor qs={own} set={setOwn} />
        <div className="row gap8"><button className="btn sm" disabled={busy} onClick={() => save(own)}>Save</button><button className="btn ghost sm" disabled={busy} onClick={() => { setOwn(null); save(null); }}>Use the company's questions</button></div>
      </>}
    </section>
  );
}
