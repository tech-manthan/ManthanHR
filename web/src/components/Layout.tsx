import { useEffect, useRef, useState, type FormEvent } from 'react';
import { NavLink, Outlet, useNavigate } from 'react-router-dom';
import { useSession, useBoot } from '../session';
import { Avatar, Icon } from './ui';
import { initials } from '../util';
import type { Role } from '../types';

interface NavDef { to: string; label: string; icon: string; min?: Role; flag?: string }
const MAIN: NavDef[] = [
  { to: '/', label: 'Dashboard', icon: 'dashboard' },
  { to: '/jobs', label: 'Jobs', icon: 'jobs' },
  { to: '/candidates', label: 'Candidates', icon: 'candidates' },
  { to: '/talent', label: 'Talent search', icon: 'candidates', flag: 'talent.search' },
  { to: '/pipeline', label: 'Pipeline', icon: 'pipeline', flag: 'pipeline.board' },
  { to: '/interviews', label: 'Interviews', icon: 'interviews', flag: 'interviews.scheduling' },
  { to: '/intake', label: 'Intake sources', icon: 'intake', min: 'recruiter' },
  { to: '/careers-page', label: 'Careers page', icon: 'jobs', min: 'recruiter', flag: 'careers.builder' },
  { to: '/agents', label: 'AI agents', icon: 'agents', min: 'recruiter' },
  { to: '/agencies', label: 'Agencies', icon: 'roles', min: 'recruiter', flag: 'agency.portal' },
  { to: '/reports', label: 'Reports', icon: 'dashboard', min: 'recruiter', flag: 'analytics.reports' },
  { to: '/approvals', label: 'Approvals', icon: 'check', min: 'interviewer' },
  { to: '/referrals', label: 'Referrals', icon: 'candidates', flag: 'referrals.program' },
  { to: '/tests', label: 'Tests', icon: 'check', min: 'recruiter', flag: 'assessments.tests' },
  { to: '/data-requests', label: 'Candidate requests', icon: 'roles', min: 'recruiter', flag: 'candidates.self_service' },
];
const ADMIN: NavDef[] = [
  { to: '/flags', label: 'Feature flags', icon: 'flags', min: 'admin' },
  { to: '/roles', label: 'Roles & audit', icon: 'roles', min: 'admin' },
  { to: '/billing', label: 'Billing', icon: 'billing', min: 'admin' },
  { to: '/settings', label: 'Settings', icon: 'settings' },
];

const roleName: Record<string, string> = { owner: 'Owner', admin: 'Admin', recruiter: 'Recruiter', interviewer: 'Interviewer', viewer: 'Viewer' };

export default function Layout() {
  const boot = useBoot();
  const { can, flag, signOut } = useSession();
  const nav = useNavigate();
  const [menu, setMenu] = useState(false);
  const [q, setQ] = useState('');
  const searchRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); searchRef.current?.focus(); }
    };
    window.addEventListener('keydown', k);
    return () => window.removeEventListener('keydown', k);
  }, []);

  const show = (n: NavDef) => (!n.min || can(n.min)) && (!n.flag || flag(n.flag) !== false);
  const admin = ADMIN.filter(show);
  const submit = (e: FormEvent) => { e.preventDefault(); nav(`/candidates?q=${encodeURIComponent(q.trim())}`); };

  return (
    <div className="shell">
      <nav className="sidebar" aria-label="Main">
        <NavLink to="/" className="brand"><img className="logo" src="/mark.svg" alt="" /><span className="name">ManthanHR</span></NavLink>
        {MAIN.filter(show).map((n) => (
          <NavLink key={n.to} to={n.to} end={n.to === '/'} className={({ isActive }) => `nav-item${isActive ? ' on' : ''}`}>
            <Icon name={n.icon} />{n.label}
          </NavLink>
        ))}
        {admin.length > 0 && <div className="nav-head">Admin</div>}
        {admin.map((n) => (
          <NavLink key={n.to} to={n.to} className={({ isActive }) => `nav-item${isActive ? ' on' : ''}`}><Icon name={n.icon} />{n.label}</NavLink>
        ))}
        <div className="org-card">
          <span className="badge" style={{ background: boot.org.brand_color || undefined }}>{initials(boot.org.name)}</span>
          <span className="col gap4" style={{ minWidth: 0 }}>
            <span style={{ fontWeight: 600, fontSize: 13, color: '#fff', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{boot.org.name}</span>
            <span className="small" style={{ color: '#98A2B3', textTransform: 'capitalize' }}>{boot.org.plan} plan</span>
          </span>
        </div>
      </nav>
      <div className="content">
        <header className="topbar">
          <NavLink to="/" className="brand only-mobile" style={{ padding: 0 }}><img className="logo" src="/mark.svg" alt="" /></NavLink>
          <form className="search" onSubmit={submit} role="search">
            <Icon name="search" />
            <input ref={searchRef} value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search candidates by name, email or skill" aria-label="Search candidates" />
          </form>
          <span className="mu small hide-m">Ctrl K</span>
          {can('recruiter') && <NavLink to="/jobs?new=1" className="btn hide-m">New job</NavLink>}
          <div style={{ position: 'relative' }}>
            <button className="row gap8" style={{ background: 'none', border: 0, cursor: 'pointer' }} onClick={() => setMenu(!menu)} aria-haspopup="menu" aria-expanded={menu}>
              <Avatar name={boot.user.name} size="sm" />
              <span className="col hide-m" style={{ gap: 0, textAlign: 'left' }}>
                <span style={{ fontWeight: 600, fontSize: 13 }}>{boot.user.name}</span>
                <span className="mu small">{roleName[boot.user.role]}</span>
              </span>
            </button>
            {menu && (
              <div className="menu" role="menu" onMouseLeave={() => setMenu(false)}>
                <NavLink to="/settings" role="menuitem" onClick={() => setMenu(false)}>Settings and password</NavLink>
                {admin.filter((a) => a.to !== '/settings').map((a) => <NavLink key={a.to} to={a.to} role="menuitem" className="only-mobile" onClick={() => setMenu(false)}>{a.label}</NavLink>)}
                {can('recruiter') && <NavLink to="/intake" role="menuitem" className="only-mobile" onClick={() => setMenu(false)}>Intake sources</NavLink>}
                {can('recruiter') && <NavLink to="/agents" role="menuitem" className="only-mobile" onClick={() => setMenu(false)}>AI agents</NavLink>}
                <button role="menuitem" onClick={async () => { await signOut(); nav('/login'); }}>Sign out</button>
              </div>
            )}
          </div>
        </header>
        <Outlet />
      </div>
      <nav className="tabbar" aria-label="Main">
        {[['/', 'Home', 'home'], ['/candidates', 'Candidates', 'candidates'], ['/pipeline', 'Pipeline', 'pipeline'], ['/interviews', 'Schedule', 'calendar'], ['/jobs', 'Jobs', 'jobs']].map(([to, label, icon]) => (
          <NavLink key={to} to={to} end={to === '/'} className={({ isActive }) => (isActive ? 'on' : '')}><Icon name={icon} size={20} />{label}</NavLink>
        ))}
      </nav>
    </div>
  );
}
