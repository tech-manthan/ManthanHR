import React, { lazy, Suspense } from 'react';
import ReactDOM from 'react-dom/client';
import { BrowserRouter, HashRouter, Navigate, Route, Routes, useLocation } from 'react-router-dom';
import './styles.css';
import { SessionProvider, useSession } from './session';
import { Loading, ToastProvider, ErrorNote } from './components/ui';
import Layout from './components/Layout';
import { isAppShell, needsServerAddress } from './api';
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

// The call screen pulls in the LiveKit library, so it loads only when used.
const Room = lazy(() => import('./pages/Room'));

function Private({ children }: { children: React.ReactNode }) {
  const { boot, loading, error, refresh } = useSession();
  const loc = useLocation();
  if (loading) return <Loading label="Opening ManthanHR" />;
  if (error && !boot) return <div className="page"><ErrorNote error={error} retry={refresh} /></div>;
  if (!boot) return <Navigate to={`/login?next=${encodeURIComponent(loc.pathname + loc.search)}`} replace />;
  if (!boot.org.setup_complete && boot.user.role === 'owner' && loc.pathname !== '/setup' && !sessionStorage.getItem('manthanhr.skipSetup')) {
    return <Navigate to="/setup" replace />;
  }
  return <>{children}</>;
}

function App() {
  if (needsServerAddress()) return <ServerAddress />;
  return (
    <Routes>
      <Route path="/login" element={<Login />} />
      <Route path="/signup" element={<Signup />} />
      <Route path="/server" element={<ServerAddress />} />
      <Route path="/careers/:slug" element={<Careers />} />
      <Route path="/careers/:slug/jobs/:jobId" element={<Careers />} />
      <Route path="/interview/:token" element={<JoinPublic />} />
      <Route path="/interview/:token/room" element={<Suspense fallback={<Loading />}><Room guest /></Suspense>} />
      <Route path="/setup" element={<Private><Setup /></Private>} />
      <Route path="/interviews/:id/room" element={<Private><Suspense fallback={<Loading />}><Room /></Suspense></Private>} />
      <Route element={<Private><Layout /></Private>}>
        <Route index element={<Dashboard />} />
        <Route path="jobs" element={<Jobs />} />
        <Route path="jobs/:id" element={<Jobs />} />
        <Route path="candidates" element={<Candidates />} />
        <Route path="candidates/:id" element={<CandidateDetail />} />
        <Route path="pipeline" element={<Pipeline />} />
        <Route path="interviews" element={<Interviews />} />
        <Route path="interviews/:id" element={<InterviewDetail />} />
        <Route path="intake" element={<Intake />} />
        <Route path="agents" element={<Agents />} />
        <Route path="flags" element={<Flags />} />
        <Route path="roles" element={<Roles />} />
        <Route path="billing" element={<Billing />} />
        <Route path="settings" element={<Settings />} />
      </Route>
      <Route path="*" element={<Navigate to="/" replace />} />
    </Routes>
  );
}

// The desktop and mobile shells load files from disk, where only hash links work.
const Router = isAppShell() ? HashRouter : BrowserRouter;

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <Router>
      <SessionProvider>
        <ToastProvider>
          <App />
        </ToastProvider>
      </SessionProvider>
    </Router>
  </React.StrictMode>,
);
