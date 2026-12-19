export function initials(name: string): string {
  const parts = (name || '?').trim().split(/\s+/).filter(Boolean);
  return ((parts[0]?.[0] || '?') + (parts.length > 1 ? parts[parts.length - 1][0] : '')).toUpperCase();
}

export function scoreClass(score: number): string {
  return score >= 75 ? 'sc' : score >= 50 ? 'sc m' : 'sc l';
}

const dtf = new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'short', year: 'numeric' });
const dtt = new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'short', hour: 'numeric', minute: '2-digit' });
const tf = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' });

export const fmt = {
  date: (s?: string | null) => (s ? dtf.format(new Date(s)) : ''),
  dateTime: (s?: string | null) => (s ? dtt.format(new Date(s)) : ''),
  time: (s?: string | null) => (s ? tf.format(new Date(s)) : ''),
  ago: (s?: string | null) => {
    if (!s) return '';
    const mins = Math.round((Date.now() - new Date(s).getTime()) / 60000);
    if (mins < 1) return 'just now';
    if (mins < 60) return `${mins} min ago`;
    const h = Math.round(mins / 60);
    if (h < 24) return `${h} h ago`;
    const d = Math.round(h / 24);
    return d < 14 ? `${d}d ago` : dtf.format(new Date(s));
  },
  /** 754 seconds → "12:34"; an hour or more → "1:02:03". */
  duration: (secs: number) => {
    const t = Math.max(0, Math.round(secs));
    const h = Math.floor(t / 3600), m = Math.floor((t % 3600) / 60), x = t % 60;
    const p = (n: number) => String(n).padStart(2, '0');
    return h ? `${h}:${p(m)}:${p(x)}` : `${m}:${p(x)}`;
  },
  size: (n: number) => (n > 1048576 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`),
};

export function sameDay(a: Date, b: Date) {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

/** "2026-12-21T10:00" in the browser's own time, for datetime-local inputs. */
export function toLocalInput(d: Date): string {
  const p = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`;
}

export function sourceLabel(s: string): string {
  const map: Record<string, string> = {
    upload: 'Upload', careers: 'Careers page', careers_page: 'Careers page', csv: 'CSV import', import: 'Sheet import',
    imap: 'Email inbox', email: 'Email inbox', google_forms: 'Google Forms', microsoft_forms: 'Microsoft Forms', api: 'Form link', manual: 'Added by hand',
  };
  return map[s] || s.replace(/_/g, ' ').replace(/^\w/, (c) => c.toUpperCase());
}

export function stageBadge(stage: string): string {
  const m: Record<string, string> = { New: 'bd', Shortlisted: 'bd b', Contacted: 'bd t', Interview: 'bd b', Offer: 'bd y', Hired: 'bd g', Rejected: 'bd r' };
  return m[stage] || 'bd';
}

export function splitList(s: string): string[] {
  return s.split(/[,\n]/).map((x) => x.trim()).filter(Boolean);
}

/** A link that is safe to put in href: http or https only. Anything else
 *  (javascript:, data:, file:) gives undefined, so nothing is linked. */
export function safeHref(u: string | null | undefined): string | undefined {
  if (!u) return undefined;
  const t = u.trim();
  if (!/^https?:\/\/[^\s/]/i.test(t) || /[\s"<>`\\]/.test(t)) return undefined;
  return t;
}

/** Plain http sends the sign-in token unprotected, so the desktop app only
 *  allows it for this computer, a private network or a .local name. */
export function plainHttpAllowed(host: string): boolean {
  const h = host.toLowerCase().replace(/^\[|\]$/g, '');
  if (h === 'localhost' || h.endsWith('.local') || h === '::1') return true;
  const p = h.split('.');
  if (p.length !== 4 || p.some((x) => !/^\d{1,3}$/.test(x) || Number(x) > 255)) return false;
  const [a, b] = p.map(Number);
  return a === 10 || a === 127 || (a === 192 && b === 168) || (a === 172 && b >= 16 && b <= 31) || (a === 100 && b >= 64 && b <= 127);
}

/** What's wrong with a server address typed into the desktop app, or null. */
export function serverAddressProblem(raw: string): string | null {
  let u: URL;
  try { u = new URL(raw.trim()); } catch { return "That address doesn't look right."; }
  if (u.protocol !== 'https:' && u.protocol !== 'http:') return 'Use an https:// address.';
  if (u.username || u.password) return 'Leave the user name and password out of the address.';
  if (u.protocol === 'http:' && !plainHttpAllowed(u.hostname)) return 'Use an https:// address. Plain http would send your sign-in unprotected.';
  return null;
}
