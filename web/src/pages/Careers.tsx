import { useEffect, useState } from 'react';
import { Link, useParams } from 'react-router-dom';
import { api, serverAddress } from '../api';
import { Empty, ErrorNote, Loading, useLoad } from '../components/ui';
import { initials } from '../util';

interface PublicJob { id: string; title: string; description: string; location: string | null; remote: boolean; employment_type: string; min_years: number | null; skills: string[]; posted_at: string }
interface Company { name: string; about?: string; brand_color: string; slug: string; logo_url?: string | null; hide_powered_by?: boolean }

const TYPE: Record<string, string> = { full_time: 'Full time', part_time: 'Part time', contract: 'Contract', internship: 'Internship' };
const where = (j: PublicJob) => [j.location, j.remote ? 'Remote' : null].filter(Boolean).join(' · ') || 'Location not listed';

export default function Careers() {
  const { slug = '', jobId } = useParams();
  // A team member's referral link (?ref=) is kept while the person looks around.
  const ref = new URLSearchParams(window.location.search).get('ref');
  if (ref && /^[A-Za-z0-9]{6,20}$/.test(ref)) sessionStorage.setItem(`manthanhr.ref.${slug}`, ref);
  return jobId ? <JobPage slug={slug} jobId={jobId} /> : <JobList slug={slug} />;
}

function Frame({ company, children }: { company?: Company; children: React.ReactNode }) {
  return (
    <div className="public">
      <div className="public-top"><div className="inner row">
        {company && <Link to={`/careers/${company.slug}`} className="row gap8" style={{ color: 'inherit' }}>{company.logo_url ? <img src={`${serverAddress()}${company.logo_url}`} alt="" style={{ height: 28, maxWidth: 120, objectFit: 'contain' }} /> : <span className="av sm" style={{ background: company.brand_color, color: '#fff' }}>{initials(company.name)}</span>}<span className="strong">{company.name}</span></Link>}
        <span className="grow" /><span className="mu small">Careers</span>
      </div></div>
      <div className="public-body">{children}</div>
      {!company?.hide_powered_by && <p className="mu small" style={{ textAlign: 'center', paddingBottom: 24 }}>Hiring with ManthanHR</p>}
    </div>
  );
}

function JobList({ slug }: { slug: string }) {
  const r = useLoad(() => api.publicGet<{ company: Company; jobs: PublicJob[] }>(`/public/careers/${encodeURIComponent(slug)}`), [slug]);
  if (r.loading && !r.data) return <div className="public"><Loading /></div>;
  if (!r.data) return <Frame><ErrorNote error={r.error || 'This careers page was not found.'} /></Frame>;
  const { company, jobs } = r.data;
  return (
    <Frame company={company}>
      <div className="hero" style={{ background: company.brand_color || '#4F46E5' }}>
        <h1>Work at {company.name}</h1>
        {company.about && <p style={{ maxWidth: 640, opacity: 0.92 }}>{company.about}</p>}
        <span>{jobs.length} open {jobs.length === 1 ? 'role' : 'roles'}</span>
      </div>
      {!jobs.length ? <Empty>No open roles right now. Check back soon.</Empty> : (
        <div className="col gap16">{jobs.map((j) => (
          <Link key={j.id} to={`/careers/${slug}/jobs/${j.id}`} className="card row wrap" style={{ color: 'inherit' }}>
            <span className="grow col" style={{ gap: 4 }}>
              <span className="h3">{j.title}</span>
              <span className="mu small">{where(j)} · {TYPE[j.employment_type] || j.employment_type}</span>
            </span>
            <span className="btn s sm">View role</span>
          </Link>
        ))}</div>
      )}
    </Frame>
  );
}

function JobPage({ slug, jobId }: { slug: string; jobId: string }) {
  const r = useLoad(() => api.publicGet<{ company: Company; job: PublicJob; consent_text: string; privacy_email: string; schema_org?: unknown; whatsapp?: boolean }>(`/public/careers/${encodeURIComponent(slug)}/jobs/${encodeURIComponent(jobId)}`), [slug, jobId]);
  const [f, setF] = useState({ name: '', email: '', phone: '', location: '', profile_url: '', website: '' });
  const [file, setFile] = useState<File | null>(null);
  const [agree, setAgree] = useState(false);
  const [wa, setWa] = useState(false);
  // Which job board sent the person here (from the feed's ?source= link).
  const source = new URLSearchParams(window.location.search).get('source') || '';
  // schema.org JobPosting data, so the job shows up in search engines' job listings.
  useEffect(() => {
    const data = r.data?.schema_org;
    if (!data) return;
    const el = document.createElement('script');
    el.type = 'application/ld+json';
    // JSON.stringify can't end the script tag early once "<" is escaped.
    el.textContent = JSON.stringify(data).replace(/</g, '\\u003c');
    document.head.appendChild(el);
    return () => { el.remove(); };
  }, [r.data]);
  const [err, setErr] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const [statusLink, setStatusLink] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  if (r.loading && !r.data) return <div className="public"><Loading /></div>;
  if (!r.data) return <Frame><ErrorNote error={r.error || 'This role is no longer open.'} /></Frame>;
  const { company, job, consent_text, privacy_email } = r.data;

  const send = async (e: React.FormEvent) => {
    e.preventDefault();
    setErr(null);
    if (!file) { setErr('Please attach your resume.'); return; }
    if (!agree) { setErr('Please agree to the privacy notice so the company can consider your application.'); return; }
    const fd = new FormData();
    Object.entries(f).forEach(([k, v]) => fd.append(k, v));
    fd.append('consent', 'true');
    if (wa) fd.append('whatsapp_opt_in', 'true');
    if (source) fd.append('source', source);
    const ref = sessionStorage.getItem(`manthanhr.ref.${slug}`);
    if (ref) fd.append('ref', ref);
    fd.append('resume', file);
    setBusy(true);
    try {
      const res = await api.publicPost<{ ok: boolean; message?: string; status_link?: string | null }>(`/public/careers/${encodeURIComponent(slug)}/jobs/${encodeURIComponent(jobId)}/apply`, fd);
      setDone(res.message || 'Thanks for applying. The team will be in touch.');
      setStatusLink((res as { status_link?: string | null }).status_link || null);
      setStatusLink(res.status_link || null);
    } catch (e2) { setErr((e2 as Error).message); } finally { setBusy(false); }
  };

  return (
    <Frame company={company}>
      <Link to={`/careers/${slug}`} className="small">← All roles at {company.name}</Link>
      <div className="split">
        <section className="main card col gap16">
          <h1 className="h1">{job.title}</h1>
          <span className="mu">{where(job)} · {TYPE[job.employment_type] || job.employment_type}{job.min_years ? ` · ${job.min_years}+ years` : ''}</span>
          {job.skills.length > 0 && <div className="chips">{job.skills.map((s) => <span key={s} className="tg">{s}</span>)}</div>}
          <div className="pre">{job.description}</div>
        </section>
        <section className="side card col gap16" style={{ alignSelf: 'flex-start' }}>
          {done ? <div className="col"><h2 className="h3">Application sent</h2><p>{done}</p>{statusLink && <p className="small">Keep this private link to see where your application stands, send a newer resume or ask about your data: <a href={statusLink}>{statusLink}</a></p>}</div> : (
            <form className="col" onSubmit={send}>
              <h2 className="h3">Apply for this role</h2>
              <label className="f">Full name<input required value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} autoComplete="name" /></label>
              <label className="f">Email<input required type="email" value={f.email} onChange={(e) => setF({ ...f, email: e.target.value })} autoComplete="email" /></label>
              <label className="f">Phone<input type="tel" value={f.phone} onChange={(e) => setF({ ...f, phone: e.target.value })} autoComplete="tel" /></label>
              <label className="f">City<input value={f.location} onChange={(e) => setF({ ...f, location: e.target.value })} /></label>
              <label className="f">Profile or portfolio link<input type="url" value={f.profile_url} onChange={(e) => setF({ ...f, profile_url: e.target.value })} placeholder="https://" /></label>
              <label className="f" style={{ position: 'absolute', left: '-9999px' }} aria-hidden="true">Website<input tabIndex={-1} autoComplete="off" value={f.website} onChange={(e) => setF({ ...f, website: e.target.value })} /></label>
              <label className="f">Resume<input required type="file" accept=".pdf,.docx,.doc,.rtf,.txt" onChange={(e) => setFile(e.target.files?.[0] || null)} /><span className="hint">PDF, Word, RTF or text.</span></label>
              <div className="note small">{consent_text}{privacy_email ? ` Questions about your data: ${privacy_email}.` : ''}</div>
              <label className="check"><input type="checkbox" checked={agree} onChange={(e) => setAgree(e.target.checked)} />I agree to this privacy notice</label>
              {r.data.whatsapp && <label className="check"><input type="checkbox" checked={wa} onChange={(e) => setWa(e.target.checked)} />{company.name} may message me on WhatsApp about this application (optional; reply STOP any time)</label>}
              <ErrorNote error={err} />
              <button className="btn" disabled={busy}>{busy ? 'Sending…' : 'Send application'}</button>
            </form>
          )}
        </section>
      </div>
    </Frame>
  );
}
