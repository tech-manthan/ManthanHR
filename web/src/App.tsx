import React, { lazy, Suspense } from 'react';
import { TwoStepRequired } from './components/TwoStep';
import { Navigate, Route, Routes, useLocation } from 'react-router-dom';
import { useSession } from './session';
import { Loading, ErrorNote } from './components/ui';
import Layout from './components/Layout';
import { needsServerAddress, request } from './api';
import { Login, Signup, ServerAddress } from './pages/Auth';
import Dashboard from './pages/Dashboard';
import Jobs from './pages/Jobs';
import Candidates from './pages/Candidates';
import CandidateDetail from './pages/CandidateDetail';
import Pipeline from './pages/Pipeline';
import Interviews from './pages/Interviews';
import InterviewDetail from './pages/InterviewDetail';
import Setup from './pages/Setup';
import Intake from './pages/Intake';
import Agents from './pages/Agents';
import Flags from './pages/Flags';
import Roles from './pages/Roles';
import Billing from './pages/Billing';
import Settings from './pages/Settings';
import Careers from './pages/Careers';
import JoinPublic from './pages/JoinPublic';
import Talent from './pages/Talent';
import Agencies from './pages/Agencies';
import Reports from './pages/Reports';
import Referrals from './pages/Referrals';
import CareersBuilder from './pages/CareersBuilder';
import Approvals from './pages/Approvals';
import OfferPublic from './pages/OfferPublic';
import Tests from './pages/Tests';
import DataRequests from './pages/DataRequests';
import { BookPage, MyPage, ReferencePage, TestPage } from './pages/CandidatePublic';
import { AgencyHome, AgencyJoin, AgencyLogin } from './pages/AgencyPortal';

// The call screen pulls in the LiveKit library, so it loads only when used.
const Room = lazy(() => import('./pages/Room'));

function Private({ children }: { children: React.ReactNode }) {
  const { boot, loading, error, refresh } = useSession();
  const loc = useLocation();
  if (loading) return <Loading label="Opening ManthanHR" />;
  if (error && !boot) return <div className="page"><ErrorNote error={error} retry={refresh} /></div>;
  if (!boot) return loc.pathname === '/' ? <DomainOrLogin /> : <Navigate to={`/login?next=${encodeURIComponent(loc.pathname + loc.search)}`} replace />;
  if (boot.user.two_step_setup_needed) return <TwoStepRequired />;
  if (!boot.org.setup_complete && boot.user.role === 'owner' && loc.pathname !== '/setup' && !sessionStorage.getItem('manthanhr.skipSetup')) {
    return <Navigate to="/setup" replace />;
  }
  return <>{children}</>;
}

// A company's own careers address (such as careers.acme.com) opens its
// careers page; anywhere else, the sign-in page.
function DomainOrLogin() {
  const [to, setTo] = React.useState<string | null>(null);
  React.useEffect(() => {
    request<{ slug: string | null }>('GET', '/public/domain', undefined, { auth: false })
      .then((r) => setTo(r.slug ? `/careers/${r.slug}` : '/login'))
      .catch(() => setTo('/login'));
  }, []);
  return to ? <Navigate to={to} replace /> : <Loading />;
}

export default function App() {
  if (needsServerAddress()) return <ServerAddress />;
  return (
    <Routes>
      <Route path="/login" element={<Login />} />
      <Route path="/signup" element={<Signup />} />
      <Route path="/server" element={<ServerAddress />} />
      <Route path="/careers/:slug" element={<Careers />} />
      <Route path="/careers/:slug/jobs/:jobId" element={<Careers />} />
      <Route path="/interview/:token" element={<JoinPublic />} />
      <Route path="/offer" element={<OfferPublic />} />
      <Route path="/me" element={<MyPage />} />
      <Route path="/book" element={<BookPage />} />
      <Route path="/test" element={<TestPage />} />
      <Route path="/reference" element={<ReferencePage />} />
      <Route path="/agency" element={<AgencyHome />} />
      <Route path="/agency/login" element={<AgencyLogin />} />
      <Route path="/agency/join" element={<AgencyJoin />} />
      <Route path="/interview/:token/room" element={<Suspense fallback={<Loading />}><Room guest /></Suspense>} />
      <Route path="/setup" element={<Private><Setup /></Private>} />
      <Route path="/interviews/:id/room" element={<Private><Suspense fallback={<Loading />}><Room /></Suspense></Private>} />
      <Route element={<Private><Layout /></Private>}>
        <Route index element={<Dashboard />} />
        <Route path="jobs" element={<Jobs />} />
        <Route path="jobs/:id" element={<Jobs />} />
        <Route path="candidates" element={<Candidates />} />
        <Route path="candidates/:id" element={<CandidateDetail />} />
        <Route path="talent" element={<Talent />} />
        <Route path="pipeline" element={<Pipeline />} />
        <Route path="interviews" element={<Interviews />} />
        <Route path="interviews/:id" element={<InterviewDetail />} />
        <Route path="intake" element={<Intake />} />
        <Route path="agents" element={<Agents />} />
        <Route path="agencies" element={<Agencies />} />
        <Route path="reports" element={<Reports />} />
        <Route path="referrals" element={<Referrals />} />
        <Route path="careers-page" element={<CareersBuilder />} />
        <Route path="approvals" element={<Approvals />} />
        <Route path="tests" element={<Tests />} />
        <Route path="data-requests" element={<DataRequests />} />
        <Route path="flags" element={<Flags />} />
        <Route path="roles" element={<Roles />} />
        <Route path="billing" element={<Billing />} />
        <Route path="settings" element={<Settings />} />
      </Route>
      <Route path="*" element={<Navigate to="/" replace />} />
    </Routes>
  );
}

