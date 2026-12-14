import { useCallback, useEffect, useRef, useState } from "react";
import { appendRound, checkAll, type Round } from "./health";

export function useHealth() {
  const [history, setHistory] = useState<Round[]>([]);
  const [checking, setChecking] = useState(false);
  const [automatic, setAutomatic] = useState(true);
  const [failed, setFailed] = useState(false);
  const active = useRef<AbortController | null>(null);

  const refresh = useCallback(async () => {
    if (active.current) return;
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
  }, []);

  useEffect(() => {
    void refresh();
    return () => {
      active.current?.abort();
      active.current = null;
    };
  }, [refresh]);

  useEffect(() => {
    if (!automatic || checking) return;
    const timer = setTimeout(refresh, 30_000);
    return () => clearTimeout(timer);
  }, [automatic, checking, refresh]);

  return { history, checking, failed, refresh, automatic, setAutomatic };
}
