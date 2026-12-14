import { useCallback, useEffect, useState } from "react";
import {
  fetchSession,
  selectOrganization,
  signIn,
  signOut,
  type AuthFailure,
  type AuthSession,
} from "./auth";

export type AuthStatus = "loading" | "unauthenticated" | "authenticated" | "unavailable";

export function useAuth() {
  const [status, setStatus] = useState<AuthStatus>("loading");
  const [session, setSession] = useState<AuthSession | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<AuthFailure | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const loadSession = useCallback(async (signal?: AbortSignal) => {
    try {
      const result = await fetchSession(signal);
      if (signal?.aborted) return;
      if (result.ok) {
        setSession(result.data);
        setStatus("authenticated");
        setError(null);
        setNotice(null);
        return;
      }
      if (result.code === "UNAUTHENTICATED") {
        setSession((prev) => {
          if (prev) setNotice("Your session expired. Sign in again to continue.");
          return null;
        });
        setStatus("unauthenticated");
        setError(null);
        return;
      }
      setError(result);
      setStatus((prev) => (prev === "authenticated" ? "authenticated" : "unavailable"));
    } catch {
      if (signal?.aborted) return;
      setStatus((prev) => (prev === "authenticated" ? "authenticated" : "unavailable"));
    }
  }, []);

  useEffect(() => {
    const controller = new AbortController();
    void loadSession(controller.signal);
    return () => controller.abort();
  }, [loadSession]);

  useEffect(() => {
    if (status !== "authenticated") return;
    const onVisibility = () => {
      if (document.visibilityState === "visible") {
        void loadSession();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => document.removeEventListener("visibilitychange", onVisibility);
  }, [status, loadSession]);

  const login = useCallback(async (email: string, password: string) => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const result = await signIn(email, password);
      if (result.ok) {
        setSession(result.data);
        setStatus("authenticated");
        return true;
      }
      setError(result);
      return false;
    } finally {
      setBusy(false);
    }
  }, []);

  const logout = useCallback(async () => {
    if (!session) return;
    setBusy(true);
    setError(null);
    try {
      const result = await signOut(session.csrfToken);
      if (result.ok || result.code === "UNAUTHENTICATED") {
        setSession(null);
        setStatus("unauthenticated");
        setNotice("You have signed out.");
        return;
      }
      setError(result);
    } finally {
      setBusy(false);
    }
  }, [session]);

  const switchOrganization = useCallback(
    async (organizationId: string) => {
      if (!session) return;
      setBusy(true);
      setError(null);
      try {
        const result = await selectOrganization(organizationId, session.csrfToken);
        if (result.ok) {
          setSession(result.data);
          return;
        }
        if (result.code === "UNAUTHENTICATED") {
          setSession(null);
          setStatus("unauthenticated");
          setNotice("Your session expired. Sign in again to continue.");
          return;
        }
        setError(result);
      } finally {
        setBusy(false);
      }
    },
    [session],
  );

  const retrySessionCheck = useCallback(async () => {
    setStatus("loading");
    setError(null);
    await loadSession();
  }, [loadSession]);

  const handleSessionExpired = useCallback(() => {
    setSession(null);
    setStatus("unauthenticated");
    setError(null);
    setNotice("Your session expired. Sign in again to continue.");
  }, []);

  return {
    status,
    session,
    busy,
    error,
    notice,
    login,
    logout,
    switchOrganization,
    retrySessionCheck,
    refreshSession: loadSession,
    handleSessionExpired,
  };
}
