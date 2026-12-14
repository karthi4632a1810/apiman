import { useCallback, useEffect, useRef, useState } from "react";
import { appendRound, checkAll, type Round } from "./health";

export function useHealth(enabled: boolean) {
  const [history, setHistory] = useState<Round[]>([]);
  const [checking, setChecking] = useState(false);
  const [automatic, setAutomatic] = useState(true);
  const [failed, setFailed] = useState(false);
  const active = useRef<AbortController | null>(null);

  const refresh = useCallback(async () => {
    if (!enabled || active.current) return;
    const controller = new AbortController();
    active.current = controller;
    setChecking(true);
    try {
      const round = await checkAll(controller.signal);
      if (!controller.signal.aborted) {
        setHistory((previous) => appendRound(previous, round));
        setFailed(false);
      }
    } catch {
      if (!controller.signal.aborted) setFailed(true);
    } finally {
      if (active.current === controller) {
        active.current = null;
        setChecking(false);
      }
    }
  }, [enabled]);

  useEffect(() => {
    if (!enabled) {
      active.current?.abort();
      active.current = null;
      setChecking(false);
      setHistory([]);
      setFailed(false);
      return;
    }
    void refresh();
    return () => {
      active.current?.abort();
      active.current = null;
    };
  }, [enabled, refresh]);

  useEffect(() => {
    if (!enabled || !automatic || checking) return;
    const timer = setTimeout(refresh, 30_000);
    return () => clearTimeout(timer);
  }, [enabled, automatic, checking, refresh]);

  return { history, checking, failed, refresh, automatic, setAutomatic };
}
