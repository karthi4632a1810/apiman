import { useEffect, useRef, useState } from "react";
import type { Visit } from "./assistantContext";
import { visiblePane } from "./useGuideHistory";

export type Suggestion = { text: string; action: string; prompt: string };
const minutes = (ms: number) => Math.max(1, Math.floor(ms / 60000));
const explain = "What is this screen?";
export function useGuideSuggestions(
  open: boolean,
  enabled: boolean,
  current: Visit,
  key: string,
) {
  const [bubble, show] = useState<Suggestion>();
  const [muted, mute] = useState(() => localStorage.getItem(key) === "off");
  const lastShown = useRef(0);
  const lastActivity = useRef(Date.now());
  const changes = useRef<number[]>([]);
  const currentView = useRef(current);
  const changed = useRef(Date.now());
  const used = useRef(new Set<string>());
  useEffect(() => {
    if (currentView.current === current) return;
    const previous = currentView.current;
    currentView.current = current;
    if (previous.screen !== current.screen) changes.current = [];
    changed.current = Date.now();
    show(undefined);
    if (
      !open &&
      enabled &&
      current.report &&
      previous.report &&
      current.screen === previous.screen
    ) {
      changes.current = [
        ...changes.current.filter((t) => t > Date.now() - 60000),
        Date.now(),
      ];
    }
  }, [current, open, enabled]);
  useEffect(() => {
    show(undefined);
    used.current.clear();
    changes.current = [];
    lastActivity.current = Date.now();
    if (open || !enabled || muted) return;
    let hiddenAt = 0,
      waiting = 0,
      expires = 0;
    const offer = (
      kind: string,
      text: string,
      action: string,
      prompt: string,
    ) => {
      const now = Date.now();
      if (
        document.hidden ||
        used.current.has(kind) ||
        (lastShown.current && now - lastShown.current < 90000)
      )
        return;
      used.current.add(kind);
      lastShown.current = now;
      expires = now + 24000;
      show({ text, action, prompt });
    };
    const activity = () => {
      lastActivity.current = Date.now();
      used.current.delete("idle");
    };
    const visibility = () => {
      if (document.hidden) {
        hiddenAt = Date.now();
        show(undefined);
        return;
      }
      const gap = Date.now() - hiddenAt;
      if (hiddenAt && gap >= 180000)
        offer(
          "return",
          "Welcome back! This tab was in the background for " +
            minutes(gap) +
            " minutes. Want a quick recap?",
          "Catch me up",
          "Show my steps",
        );
      hiddenAt = 0;
      activity();
    };
    const tick = () => {
      if (document.hidden) return;
      const now = Date.now(),
        idle = now - lastActivity.current,
        stable = now - changed.current;
      if (expires && expires <= now) {
        expires = 0;
        show(undefined);
      }
      const pane = document.querySelector(visiblePane);
      const alert = pane?.querySelector<HTMLElement>(
        '[role="alert"]:not([hidden]),.cp-error,.auth-alert',
      );
      const loading = pane?.querySelector('[aria-busy="true"]');
      if (!loading) waiting = 0;
      else if (!waiting) waiting = now;
      if (!navigator.onLine)
        offer(
          "offline",
          "Your browser reports it’s offline. Recent changes may not have loaded.",
          "What can I do?",
          "Help with this connection",
        );
      else if (alert && alert.getClientRects().length)
        offer(
          "error",
          "Something didn’t work on this page. Want help checking the error?",
          "Check error",
          "Explain this screen error",
        );
      else if (waiting && now - waiting >= 8000)
        offer(
          "slow",
          "This view is taking longer than usual to load. Want help checking it?",
          "Check loading",
          "Help with this connection",
        );
      else if (
        changes.current.filter((t) => now - t <= 60000).length >= 4 &&
        stable >= 2500
      )
        offer(
          "search",
          "Looking for something specific? Tell me what you need and I’ll help narrow the filters.",
          "Ask for help",
          "",
        );
      else if (idle >= 180000)
        offer(
          "idle",
          "Still there? It’s been " +
            minutes(idle) +
            " minutes since your last action. Want to pick up where you left off?",
          "Recap my steps",
          "Show my steps",
        );
      else if (
        currentView.current.report &&
        innerWidth < 660 &&
        stable >= 18000 &&
        pane?.querySelector(".traffic-scroll")
      )
        offer(
          "mobile",
          "This table is wide for your screen. A desktop gives you more room, or I can summarize it here.",
          "Summarize",
          explain,
        );
      else if (
        currentView.current.report &&
        stable >= 45000 &&
        idle < 90000 &&
        !loading
      )
        offer(
          "report",
          "Would a PDF summary of these filters help?",
          "Create PDF",
          "Make a PDF of this view",
        );
    };
    document.addEventListener("visibilitychange", visibility);
    const events = ["pointerdown", "pointermove", "keydown", "scroll"] as const;
    for (const type of events)
      document.addEventListener(type, activity, {
        passive: true,
        capture: true,
      });
    const timer = setInterval(tick, 1000);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", visibility);
      for (const type of events)
        document.removeEventListener(type, activity, true);
    };
  }, [open, enabled, muted]);
  return {
    bubble,
    dismiss: () => show(undefined),
    muted,
    toggle: () => {
      localStorage.setItem(key, muted ? "on" : "off");
      mute(!muted);
    },
  };
}
