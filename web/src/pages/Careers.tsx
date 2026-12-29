import { useEffect, useState } from 'react';
import { Link, useParams } from 'react-router-dom';
import { api, serverAddress } from '../api';
import { Empty, ErrorNote, Loading, useLoad } from '../components/ui';
import { initials } from '../util';
import { LangSwitch, useT, type Lang } from '../i18n';

interface PublicJob { id: string; title: string; description: string; location: string | null; remote: boolean; employment_type: string; min_years: number | null; skills: string[]; posted_at: string }
interface Company { name: string; about?: string; brand_color: string; slug: string; logo_url?: string | null; hide_powered_by?: boolean; languages?: Lang[] }

type T = (k: string, v?: Record<string, string | number>) => string;
const kind = (t: T, k: string) => (['full_time', 'part_time', 'contract', 'internship'].includes(k) ? t(k) : k);
const where = (t: T, j: PublicJob) => [j.location, j.remote ? t('remote') : null].filter(Boolean).join(' · ') || t('location_unlisted');

export default function Careers() {
  const { slug = '', jobId } = useParams();
  // A team member's referral link (?ref=) is kept while the person looks around.
  const ref = new URLSearchParams(window.location.search).get('ref');
  if (ref && /^[A-Za-z0-9]{6,20}$/.test(ref)) sessionStorage.setItem(`manthanhr.ref.${slug}`, ref);
  return jobId ? <JobPage slug={slug} jobId={jobId} /> : <JobList slug={slug} />;
}

function Frame({ company, children }: { company?: Company; children: React.ReactNode }) {
  const { t } = useT();
  return (
    <div className="public">
      <div className="public-top"><div className="inner row">
        {company && <Link to={`/careers/${company.slug}`} className="row gap8" style={{ color: 'inherit' }}>{company.logo_url ? <img src={`${serverAddress()}${company.logo_url}`} alt="" style={{ height: 28, maxWidth: 120, objectFit: 'contain' }} /> : <span className="av sm" style={{ background: company.brand_color, color: '#fff' }}>{initials(company.name)}</span>}<span className="strong">{company.name}</span></Link>}
        <span className="grow" /><LangSwitch langs={company?.languages} /><span className="mu small">{t('careers')}</span>
      </div></div>
      <div className="public-body">{children}</div>
      {!company?.hide_powered_by && <p className="mu small" style={{ textAlign: 'center', paddingBottom: 24 }}>{t('powered')}</p>}
    </div>
  );
}

function JobList({ slug }: { slug: string }) {
  const { t } = useT();
  const r = useLoad(() => api.publicGet<{ company: Company; jobs: PublicJob[] }>(`/public/careers/${encodeURIComponent(slug)}`), [slug]);
  if (r.loading && !r.data) return <div className="public"><Loading /></div>;
  if (!r.data) return <Frame><ErrorNote error={r.error || t('not_found_page')} /></Frame>;
  const { company, jobs } = r.data;
  return (
    <Frame company={company}>
      <div className="hero" style={{ background: company.brand_color || '#4F46E5' }}>
        <h1>{t('work_at', { company: company.name })}</h1>
        {company.about && <p style={{ maxWidth: 640, opacity: 0.92 }}>{company.about}</p>}
        <span>{t(jobs.length === 1 ? 'open_roles_one' : 'open_roles', { n: jobs.length })}</span>
      </div>
      {!jobs.length ? <Empty>{t('no_roles')}</Empty> : (
        <div className="col gap16">{jobs.map((j) => (
          <Link key={j.id} to={`/careers/${slug}/jobs/${j.id}`} className="card row wrap" style={{ color: 'inherit' }}>
            <span className="grow col" style={{ gap: 4 }}>
              <span className="h3">{j.title}</span>
              <span className="mu small">{where(t, j)} · {kind(t, j.employment_type)}</span>
            </span>
            <span className="btn s sm">{t('view_role')}</span>
          </Link>
        ))}</div>
      )}
    </Frame>
  );
}

function JobPage({ slug, jobId }: { slug: string; jobId: string }) {
  const { t, lang } = useT();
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
  if (!r.data) return <Frame><ErrorNote error={r.error || t('role_closed')} /></Frame>;
  const { company, job, consent_text, privacy_email } = r.data;

  const send = async (e: React.FormEvent) => {
    e.preventDefault();
    setErr(null);
    if (!file) { setErr(t('attach_resume')); return; }
    if (!agree) { setErr(t('agree_needed')); return; }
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
      // The server's message is in English, so other languages use their own.
      setDone((lang === 'en' && res.message) || t('thanks_applying'));
      setStatusLink(res.status_link || null);
    } catch (e2) { setErr((e2 as Error).message); } finally { setBusy(false); }
  };

  return (
    <Frame company={company}>
      <Link to={`/careers/${slug}`} className="small">{t('all_roles', { company: company.name })}</Link>
      <div className="split">
        <section className="main card col gap16">
          <h1 className="h1">{job.title}</h1>
          <span className="mu">{where(t, job)} · {kind(t, job.employment_type)}{job.min_years ? ` · ${t('years_plus', { n: job.min_years })}` : ''}</span>
          {job.skills.length > 0 && <div className="chips">{job.skills.map((s) => <span key={s} className="tg">{s}</span>)}</div>}
          <div className="pre">{job.description}</div>
        </section>
        <section className="side card col gap16" style={{ alignSelf: 'flex-start' }}>
          {done ? <div className="col"><h2 className="h3">{t('sent_title')}</h2><p>{done}</p>{statusLink && <p className="small">{t('status_link')} <a href={statusLink}>{statusLink}</a></p>}</div> : (
            <form className="col" onSubmit={send}>
              <h2 className="h3">{t('apply_title')}</h2>
              <label className="f">{t('full_name')}<input required value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} autoComplete="name" /></label>
              <label className="f">{t('email')}<input required type="email" value={f.email} onChange={(e) => setF({ ...f, email: e.target.value })} autoComplete="email" /></label>
              <label className="f">{t('phone')}<input type="tel" value={f.phone} onChange={(e) => setF({ ...f, phone: e.target.value })} autoComplete="tel" /></label>
              <label className="f">{t('city')}<input value={f.location} onChange={(e) => setF({ ...f, location: e.target.value })} /></label>
              <label className="f">{t('profile_link')}<input type="url" value={f.profile_url} onChange={(e) => setF({ ...f, profile_url: e.target.value })} placeholder="https://" /></label>
              <label className="f" style={{ position: 'absolute', left: '-9999px' }} aria-hidden="true">Website<input tabIndex={-1} autoComplete="off" value={f.website} onChange={(e) => setF({ ...f, website: e.target.value })} /></label>
              <label className="f">{t('resume')}<input required type="file" accept=".pdf,.docx,.doc,.rtf,.txt,.png,.jpg,.jpeg,.webp" onChange={(e) => setFile(e.target.files?.[0] || null)} /><span className="hint">{t('resume_hint')}</span></label>
              <div className="note small">{consent_text}{privacy_email ? ` ${t('data_questions', { email: privacy_email })}` : ''}</div>
              <label className="check"><input type="checkbox" checked={agree} onChange={(e) => setAgree(e.target.checked)} />{t('agree_privacy')}</label>
              {r.data.whatsapp && <label className="check"><input type="checkbox" checked={wa} onChange={(e) => setWa(e.target.checked)} />{t('whatsapp_ok', { company: company.name })}</label>}
              <ErrorNote error={err} />
              <button className="btn" disabled={busy}>{busy ? t('sending') : t('send_application')}</button>
            </form>
          )}
        </section>
      </div>
    </Frame>
  );
}
