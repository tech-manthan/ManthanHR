import { useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { api } from '../api';
import { ErrorNote, Loading, useLoad } from '../components/ui';
import { fmt, initials } from '../util';

/** What a candidate or outside interviewer sees when they open their private link. */
export default function JoinPublic() {
  const { token } = useParams();
  const nav = useNavigate();
  const info = useLoad(() => api.publicGet<any>(`/public/interviews/${token}`), [token]);
  const [agree, setAgree] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  if (info.loading && !info.data) return <div className="public"><Loading /></div>;
  if (!info.data) return <div className="public"><div className="public-body"><ErrorNote error={info.error || 'This link is not valid.'} /></div></div>;
  const i = info.data;
  const answered = i.your_consent !== null && i.your_consent !== undefined;
  const choice = agree ?? (answered ? i.your_consent : null);

  const go = async () => {
    setBusy(true); setErr(null);
    try {
      if (i.consent_needed && choice !== null && choice !== i.your_consent) await api.publicPost(`/public/interviews/${token}/consent`, { agree: choice });
      if (i.mode === 'video') nav(`/interview/${token}/room`);
      else { info.reload(); setBusy(false); }
    } catch (e) { setErr((e as Error).message); setBusy(false); }
  };

  const what = [i.record ? 'recorded' : null, i.transcribe ? 'transcribed' : null].filter(Boolean).join(' and ');

  return (
    <div className="public">
      <div className="public-top"><div className="inner row"><span className="av sm">{initials(i.company)}</span><span className="strong">{i.company}</span></div></div>
      <div className="public-body" style={{ maxWidth: 640 }}>
        <section className="card col gap16">
          <h1 className="h1">Hi {i.you?.name?.split(' ')[0]}, your interview is ready</h1>
          <p className="mu">{i.title} · {fmt.dateTime(i.starts_at)} · {i.duration_min} min · {i.mode === 'video' ? 'Video call' : i.mode === 'phone' ? 'Phone call' : 'In person'}{i.location ? ` · ${i.location}` : ''}</p>
          {i.status !== 'scheduled' && <div className="note warn">This interview has been {i.status}.</div>}
          {i.consent_needed && (
            <div className="col gap8">
              <h2 className="h3">Before you join</h2>
              <p>{i.consent_text}</p>
              <p>{what ? `This call may be ${what}. ` : ''}{i.agent ? `An AI agent called ${i.agent.name} will join, say that it is an AI, and keep notes only if everyone agrees. It never decides on your application. People make every decision.` : ''}</p>
              <label className="check"><input type="radio" name="c" checked={choice === true} onChange={() => setAgree(true)} />I agree</label>
              <label className="check"><input type="radio" name="c" checked={choice === false} onChange={() => setAgree(false)} />No thanks. The interview still goes ahead without it.</label>
            </div>
          )}
          <ErrorNote error={err} />
          {i.mode === 'video' && i.status === 'scheduled' && (
            <button className="btn" disabled={busy || (i.consent_needed && choice === null)} onClick={go}>{busy ? 'Joining…' : 'Join interview'}</button>
          )}
          {i.mode !== 'video' && i.consent_needed && <button className="btn" disabled={busy || choice === null} onClick={go}>Save my answer</button>}
          <p className="mu small">The call opens 15 minutes before the start time. Allow your camera and microphone when the browser asks.</p>
        </section>
      </div>
    </div>
  );
}
