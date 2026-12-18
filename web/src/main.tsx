import React from 'react';
import ReactDOM from 'react-dom/client';
import { BrowserRouter, HashRouter } from 'react-router-dom';
import './styles.css';
import App from './App';
import { SessionProvider } from './session';
import { ToastProvider } from './components/ui';
import { isAppShell, routeOutsideLinks } from './api';

// The desktop and mobile shells load files from disk, where only hash links work.
const Router = isAppShell() ? HashRouter : BrowserRouter;
routeOutsideLinks();

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <Router future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
      <SessionProvider>
        <ToastProvider>
          <App />
        </ToastProvider>
      </SessionProvider>
    </Router>
  </React.StrictMode>,
);
