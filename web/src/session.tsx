import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from 'react';
import { api, ApiError, setUnauthorizedHandler, token } from './api';
import type { Bootstrap, Role } from './types';
import { ROLE_RANK } from './types';

interface SessionValue {
  boot: Bootstrap | null;
  loading: boolean;
  error: string | null;
  refresh: () => Promise<void>;
  signIn: (t: string, remember?: boolean) => Promise<void>;
  signOut: () => Promise<void>;
  can: (role: Role) => boolean;
  flag: <T = any>(key: string) => T;
}

const Ctx = createContext<SessionValue | null>(null);

export function SessionProvider({ children }: { children: ReactNode }) {
  const [boot, setBoot] = useState<Bootstrap | null>(null);
  const [loading, setLoading] = useState(!!token.get());
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    if (!token.get()) { setBoot(null); setLoading(false); return; }
    try {
      setBoot(await api.get<Bootstrap>('/bootstrap'));
      setError(null);
    } catch (e) {
      if (e instanceof ApiError && e.status === 401) { token.clear(); setBoot(null); }
      else setError((e as Error).message);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    setUnauthorizedHandler(() => { token.clear(); setBoot(null); });
    refresh();
  }, [refresh]);

  const signIn = useCallback(async (t: string, remember = true) => {
    token.set(t, remember);
    setLoading(true);
    await refresh();
  }, [refresh]);

  const signOut = useCallback(async () => {
    try { await api.post('/auth/logout'); } catch { /* already gone */ }
    token.clear();
    setBoot(null);
  }, []);

  const can = useCallback((role: Role) => !!boot && ROLE_RANK[boot.user.role] >= ROLE_RANK[role], [boot]);
  const flag = useCallback(<T,>(key: string) => boot?.flags?.[key] as T, [boot]);

  return <Ctx.Provider value={{ boot, loading, error, refresh, signIn, signOut, can, flag }}>{children}</Ctx.Provider>;
}

export function useSession(): SessionValue {
  const v = useContext(Ctx);
  if (!v) throw new Error('useSession outside SessionProvider');
  return v;
}

/** The signed-in session; only used inside the app shell, where boot is set. */
export function useBoot(): Bootstrap {
  const { boot } = useSession();
  if (!boot) throw new Error('not signed in');
  return boot;
}
