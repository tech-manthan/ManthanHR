import { useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { api } from '../api';
import { useBoot, useSession } from '../session';
import { CopyButton, ErrorNote } from '../components/ui';
import { splitList } from '../util';
import { ProviderForm } from './Agents';

const STEPS = ['Company details', 'Logo and colours', 'Invite your team', 'Pipeline stages', 'Careers page', 'First job', 'AI models and keys'];

export default function Setup() {
  const boot = useBoot();
  const { refresh } = useSession();
  const nav = useNavigate();
  const [step, setStep] = useState(0);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const [org, setOrg] = useState({
    name: boot.org.name, slug: boot.org.slug, privacy_email: boot.org.privacy_email, retention_days: boot.org.retention_days,
    brand_color: boot.org.brand_color || '#4F46E5', about: boot.org.about, consent_text: boot.org.consent_text,
  });
  const [people, setPeople] = useState([{ name: '', email: '', role: 'recruiter', password: '' }]);
  const [added, setAdded] = useState<{ name: string; email: string; password: string }[]>([]);
  const [stages, setStages] = useState((boot.stages || []).join('\n'));
  const [job, setJob] = useState({ title: '', description: '' });

  const save = async (fn: () => Promise<unknown>) => {
    setBusy(true); setErr(null);
    try { await fn(); setStep((s) => s + 1); } catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };

  const next = () => {
    switch (step) {
      case 0: return save(() => api.patch('/org', { name: org.name, slug: org.slug, privacy_email: org.privacy_email, retention_days: Number(org.retention_days) }));
      case 1: return save(() => api.patch('/org', { brand_color: org.brand_color, about: org.about }));
      case 2: return save(async () => {
        const out: typeof added = [];
        for (const p of people.filter((p) => p.email.trim())) {
          await api.post('/users', { ...p, name: p.name || p.email.split('@')[0] });
          out.push({ name: p.name || p.email, email: p.email, password: p.password });
        }
        setAdded([...added, ...out]);
        setPeople([{ name: '', email: '', role: 'recruiter', password: '' }]);
      });
      case 3: return save(() => api.put('/flags/pipeline.stages', { value: splitList(stages) }));
      case 4: return save(() => api.patch('/org', { consent_text: org.consent_text }));
      case 5: return save(async () => { if (job.title.trim()) await api.post('/jobs', job); });
      default: return finish();
    }
  };

  const finish = async () => {
    setBusy(true);
    try {
      await api.patch('/org', { setup_complete: true });
      await refresh();
      nav('/', { replace: true });
    } catch (e) { setErr((e as Error).message); setBusy(false); }
  };

  const exit = () => { sessionStorage.setItem('manthanhr.skipSetup', '1'); nav('/'); };
  const careers = boot.careers_url.replace(boot.org.slug, org.slug);

  return (
    <div className="public">
      <div className="public-top"><div className="inner row">
        <span className="brand" style={{ padding: 0 }}><span className="logo">S</span><span className="name" style={{ color: 'var(--text)' }}>Set up your company</span></span>
        <span className="grow" />
        <span className="mu hide-mobile">Step {step + 1} of {STEPS.length}</span>
        <button className="btn s sm" onClick={exit}>Save and exit</button>
      </div></div>
      <div className="public-body">
        <div className="split">
          <ol className="side card col gap8" style={{ margin: 0, listStyle: 'none', flex: '0 1 260px' }}>
            {STEPS.map((s, i) => (
              <li key={s} className="row gap8" style={{ fontWeight: i === step ? 600 : 400, color: i < step ? 'var(--green)' : i === step ? 'var(--primary-h)' : 'var(--muted)' }}>
                <span className="av sm" style={{ background: i < step ? 'var(--green-bg)' : i === step ? 'var(--primary-soft)' : '#F2F4F7' }}>{i < step ? '✓' : i + 1}</span>{s}
              </li>
            ))}
          </ol>
          <section className="main card col gap16">
            <h2 className="h2">{STEPS[step]}</h2>

            {step === 0 && <>
              <label className="f">Company name<input value={org.name} onChange={(e) => setOrg({ ...org, name: e.target.value })} /></label>
              <label className="f">Web address for your careers page<input value={org.slug} onChange={(e) => setOrg({ ...org, slug: e.target.value.toLowerCase() })} /><span className="hint">Applicants will see {careers}</span></label>
              <label className="f">Privacy contact email<input type="email" value={org.privacy_email} onChange={(e) => setOrg({ ...org, privacy_email: e.target.value })} /><span className="hint">Applicants write here to see or delete their data.</span></label>
              <label className="f">Keep applicant data for (days)<input type="number" min={30} max={3650} value={org.retention_days} onChange={(e) => setOrg({ ...org, retention_days: Number(e.target.value) })} /></label>
            </>}

            {step === 1 && <>
              <label className="f">Brand colour<span className="row"><input type="color" style={{ width: 56, padding: 2, height: 40 }} value={org.brand_color} onChange={(e) => setOrg({ ...org, brand_color: e.target.value })} /><input value={org.brand_color} onChange={(e) => setOrg({ ...org, brand_color: e.target.value })} /></span></label>
              <label className="f">About your company<textarea value={org.about} onChange={(e) => setOrg({ ...org, about: e.target.value })} placeholder="Two or three lines for the top of your careers page." /></label>
              <div className="hero" style={{ background: org.brand_color }}><span className="ov" style={{ color: '#fff', opacity: .8 }}>Preview</span><h1>Careers at {org.name}</h1><p>{org.about || 'Your about text shows here.'}</p></div>
            </>}

            {step === 2 && <>
              <p className="mu">Add the people who will hire with you. ManthanHR doesn't email invites yet, so share each person's first password with them yourself. They can change it in Settings.</p>
              {people.map((p, i) => (
                <div key={i} className="row wrap" style={{ alignItems: 'flex-end' }}>
                  <label className="f grow">Name<input value={p.name} onChange={(e) => setPeople(people.map((x, j) => j === i ? { ...x, name: e.target.value } : x))} /></label>
                  <label className="f grow">Email<input type="email" value={p.email} onChange={(e) => setPeople(people.map((x, j) => j === i ? { ...x, email: e.target.value } : x))} /></label>
                  <label className="f">Role<select value={p.role} onChange={(e) => setPeople(people.map((x, j) => j === i ? { ...x, role: e.target.value } : x))}>
                    {['admin', 'recruiter', 'interviewer', 'viewer'].map((r) => <option key={r} value={r}>{r[0].toUpperCase() + r.slice(1)}</option>)}
                  </select></label>
                  <label className="f grow">First password<input value={p.password} minLength={10} onChange={(e) => setPeople(people.map((x, j) => j === i ? { ...x, password: e.target.value } : x))} /></label>
                </div>
              ))}
              <button className="btn link" style={{ alignSelf: 'flex-start' }} onClick={() => setPeople([...people, { name: '', email: '', role: 'interviewer', password: '' }])}>+ Add another</button>
              {added.length > 0 && <div className="note ok">Added {added.map((a) => a.email).join(', ')}.</div>}
            </>}

            {step === 3 && <>
              <p className="mu">One stage per line, in the order they appear on the board.</p>
              <textarea className="in" rows={8} value={stages} onChange={(e) => setStages(e.target.value)} />
            </>}

            {step === 4 && <>
              <div className="row wrap"><span className="code grow">{careers}</span><CopyButton text={careers} /></div>
              <label className="f">Consent wording on the apply form<textarea rows={5} value={org.consent_text} onChange={(e) => setOrg({ ...org, consent_text: e.target.value })} /><span className="hint">Applicants must tick this before they can apply.</span></label>
            </>}

            {step === 5 && <>
              <p className="mu">Paste a job description. ManthanHR picks out the skills and experience it scores against. You can skip this and add jobs later.</p>
              <label className="f">Job title<input value={job.title} onChange={(e) => setJob({ ...job, title: e.target.value })} /></label>
              <label className="f">Job description<textarea rows={8} value={job.description} onChange={(e) => setJob({ ...job, description: e.target.value })} /></label>
            </>}

            {step === 6 && <>
              <p className="mu">Add a model now, or later in AI agents. Free self-hosted models work too. Ranking works without any model.</p>
              <ProviderForm onSaved={() => setErr(null)} compact />
            </>}

            <ErrorNote error={err} />
            <div className="row" style={{ justifyContent: 'flex-end' }}>
              {step > 0 && <button className="btn s" onClick={() => setStep(step - 1)}>Back</button>}
              {step === 5 && !job.title.trim() && <button className="btn s" onClick={() => setStep(6)}>Skip</button>}
              <button className="btn" disabled={busy} onClick={next}>{busy ? 'Saving…' : step === STEPS.length - 1 ? 'Finish' : 'Continue'}</button>
            </div>
          </section>
        </div>
      </div>
    </div>
  );
}
