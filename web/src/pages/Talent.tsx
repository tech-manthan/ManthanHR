// Talent search: ask in plain words ("backend people in Pune with Kafka,
// 3+ years") and get everyone in the talent pool ranked, with the reasons.
import { useState, type FormEvent } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api';
import { Empty, ErrorNote, PageHead, Score } from '../components/ui';

interface Hit { candidate_id: string; name: string; location: string | null; years_experience: number | null; skills: string[]; open_to_work: boolean; score: number; reasons: string[] }
interface Answer { understood: { skills: string[]; location: string | null; min_years: number | null; remote: boolean }; by_meaning: boolean; searched: number; results: Hit[] }

export default function Talent() {
  const [q, setQ] = useState('');
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [a, setA] = useState<Answer | null>(null);
  const go = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true); setErr(null);
    try { setA(await api.get<Answer>(`/talent/search?q=${encodeURIComponent(q)}&limit=50`)); } catch (x: any) { setErr(x.message); } finally { setBusy(false); }
  };
  const u = a?.understood;
  return (
    <main className="page">
      <PageHead title="Talent search" sub="Search everyone who has ever applied, in plain words." />
      <form className="card row gap8" onSubmit={go}>
        <input className="in grow" aria-label="Who are you looking for" value={q} onChange={(e) => setQ(e.target.value)} placeholder="Backend people in Pune with Kafka, 3+ years" />
        <button className="btn" disabled={busy || q.trim().length < 2}>{busy ? 'Searching…' : 'Search'}</button>
      </form>
      <ErrorNote error={err} />
      {a && (
        <section className="card col gap16">
          <p className="mu small">
            Looked through {a.searched} people for {u?.skills.length ? u.skills.join(', ') : 'your words'}
            {u?.location ? ` in ${u.location}` : ''}{u?.min_years ? `, ${u.min_years}+ years` : ''}{a.by_meaning ? ', with the meaning match on' : ''}.
          </p>
          {!a.results.length ? <Empty>No one matched.</Empty> : (
            <div className="list">{a.results.map((h) => (
              <Link key={h.candidate_id} to={`/candidates/${h.candidate_id}`} className="row wrap" style={{ color: 'var(--text)' }}>
                <Score value={h.score} />
                <span className="grow col" style={{ gap: 2 }}>
                  <span className="strong">{h.name}{h.open_to_work && <span className="bd g" style={{ marginLeft: 8 }}>Open to work</span>}</span>
                  <span className="mu small">{[h.location, h.years_experience != null ? `${h.years_experience} years` : null, h.skills.slice(0, 6).join(', ')].filter(Boolean).join(' · ')}</span>
                  <span className="small">{h.reasons.slice(0, 3).join(' · ')}</span>
                </span>
              </Link>
            ))}</div>
          )}
        </section>
      )}
    </main>
  );
}
