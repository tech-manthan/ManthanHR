// Connecting your own Google or Outlook calendar, so interview times
// offered to candidates skip your meetings. Only busy times are read.
import { api } from '../api';
import { ErrorNote, useAction, useLoad } from './ui';
import { fmt } from '../util';

interface Mine { feature_on: boolean; google: boolean; microsoft: boolean; connected: { provider: string; account_email: string; last_error: string | null; connected_at: string } | null }

const RESULT: Record<string, string> = {
  connected: 'Your calendar is connected.',
  expired: 'That sign-in took too long. Try again.',
  refused: 'The calendar sign-in was cancelled.',
  failed: "The calendar couldn't be connected. Try again.",
  missing: "The calendar couldn't be connected. Try again.",
};

export function CalendarSettings() {
  const m = useLoad(() => api.get<Mine>('/calendar'), []);
  const { run, busy } = useAction();
  const q = new URLSearchParams(window.location.search);
  const note = RESULT[q.get('calendar') || ''] || (q.get('calendar_error') ? RESULT[q.get('calendar_error')!] || RESULT.failed : null);
  if (!m.data) return m.error ? <ErrorNote error={m.error} /> : null;
  const d = m.data;
  if (!d.feature_on || (!d.google && !d.microsoft && !d.connected)) return null;
  const go = (provider: string) => run(async () => { window.location.href = (await api.post<{ url: string }>('/calendar/connect', { provider })).url; });
  return (
    <section className="card col gap8">
      <h2 className="h3">Your calendar</h2>
      {note && <p className="small">{note}</p>}
      {d.connected ? <>
        <p className="small">Connected to {d.connected.provider === 'google' ? 'Google Calendar' : 'Outlook'} as {d.connected.account_email} since {fmt.date(d.connected.connected_at)}. Interview times offered to candidates skip your busy times. Meeting names and guests are never read.</p>
        {d.connected.last_error && <p className="small">Last time it couldn't be read: {d.connected.last_error}</p>}
        <button className="btn s sm" style={{ alignSelf: 'flex-start' }} disabled={busy} onClick={() => run(async () => { await api.del('/calendar'); m.reload(); }, 'Calendar disconnected')}>Disconnect</button>
      </> : <>
        <p className="small">Connect your calendar so times offered to candidates skip your meetings. ManthanHR reads only when you're busy, never what the meetings are.</p>
        <div className="row gap8">
          {d.google && <button className="btn s sm" disabled={busy} onClick={() => go('google')}>Connect Google Calendar</button>}
          {d.microsoft && <button className="btn s sm" disabled={busy} onClick={() => go('microsoft')}>Connect Outlook</button>}
        </div>
      </>}
    </section>
  );
}
