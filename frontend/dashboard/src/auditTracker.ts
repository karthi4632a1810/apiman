import { useCallback, useEffect, useRef, useState } from "react";
import {
  recordAuditActivity,
  sendAuditActivityKeepalive,
  type AuditActivityInput,
  type AuditMenu,
} from "./controlPlane";

export type AuditTrackEvent = Omit<AuditActivityInput, "menu" | "tabState"> & {
  menu?: AuditMenu;
};

export type AuditTrackFn = (event: AuditTrackEvent) => void;

const IDLE_TIMEOUT_MS = 60_000;
const HEARTBEAT_INTERVAL_MS = 15_000;

export function formatDurationCompact(totalSeconds: number): string {
  const secs = Math.max(0, Math.floor(totalSeconds));
  const hours = Math.floor(secs / 3600);
  const mins = Math.floor((secs % 3600) / 60);
  const rem = secs % 60;
  if (hours > 0) return `${hours}h ${mins}m ${rem}s`;
  if (mins > 0) return `${mins}m ${rem}s`;
  return `${rem}s`;
}

export function formatDurationWithMinutes(totalSeconds: number): string {
  const secs = Math.max(0, Math.floor(totalSeconds));
  const compact = formatDurationCompact(secs);
  if (secs < 60) return compact;
  const mins = (secs / 60).toFixed(1);
  return `${compact} (${mins} min)`;
}

export function useAuditActivity({
  organizationId,
  csrfToken,
  menu,
  enabled,
}: {
  organizationId?: string;
  csrfToken?: string;
  menu: AuditMenu;
  enabled: boolean;
}) {
  const initialState: "live" | "inactive" =
    typeof document !== "undefined" && document.hidden ? "inactive" : "live";
  const [tabState, setTabState] = useState<"live" | "inactive">(initialState);
  const [activitySeq, setActivitySeq] = useState(0);

  const stateRef = useRef<"live" | "inactive">(initialState);
  const menuRef = useRef<AuditMenu>(menu);
  const orgRef = useRef<string | undefined>(organizationId);
  const csrfRef = useRef<string | undefined>(csrfToken);
  const enabledRef = useRef<boolean>(enabled);

  menuRef.current = menu;
  orgRef.current = organizationId;
  csrfRef.current = csrfToken;
  enabledRef.current = enabled;

  const send = useCallback((payload: AuditActivityInput, keepalive = false) => {
    const org = orgRef.current;
    const csrf = csrfRef.current;
    if (!enabledRef.current || !org || !csrf) return;
    if (keepalive) {
      sendAuditActivityKeepalive(org, payload, csrf);
      return;
    }
    void recordAuditActivity(org, payload, csrf).then((res) => {
      if (res.ok && res.data.eventsWritten > 0 && enabledRef.current) {
        setActivitySeq((seq) => seq + 1);
      }
    });
  }, []);

  const track = useCallback<AuditTrackFn>(
    (event) => {
      send({
        ...event,
        menu: event.menu ?? menuRef.current,
        tabState: stateRef.current,
      });
    },
    [send],
  );

  const flushSessionEnd = useCallback(() => {
    send(
      {
        eventType: "session_end",
        menu: menuRef.current,
        tabState: stateRef.current,
      },
      true,
    );
  }, [send]);

  // Report menu entry & dwell transitions whenever current menu or org changes.
  useEffect(() => {
    if (!enabled || !organizationId || !csrfToken) return;
    send({
      eventType: "menu_enter",
      menu,
      tabState: stateRef.current,
    });
  }, [enabled, organizationId, csrfToken, menu, send]);

  // Track tab visibility, idle timeout, heartbeat, and unload flush.
  useEffect(() => {
    if (!enabled || !organizationId || !csrfToken) return;
    let idleTimer: number | undefined;
    let lastInteraction = Date.now();

    const updateState = (next: "live" | "inactive", reason: string) => {
      if (stateRef.current === next) return;
      stateRef.current = next;
      setTabState(next);
      send(
        {
          eventType: "tab_state",
          menu: menuRef.current,
          tabState: next,
          actionLabel: reason,
        },
        next === "inactive",
      );
    };

    const scheduleIdleCheck = () => {
      if (idleTimer !== undefined) window.clearTimeout(idleTimer);
      idleTimer = window.setTimeout(() => {
        if (!document.hidden && Date.now() - lastInteraction >= IDLE_TIMEOUT_MS - 250) {
          updateState("inactive", "No user activity detected");
        }
      }, IDLE_TIMEOUT_MS);
    };

    const onVisibility = () => {
      if (document.hidden) {
        if (idleTimer !== undefined) window.clearTimeout(idleTimer);
        updateState("inactive", "Browser tab hidden");
      } else {
        lastInteraction = Date.now();
        updateState("live", "Returned to active tab");
        scheduleIdleCheck();
      }
    };

    const onActivity = () => {
      const now = Date.now();
      if (now - lastInteraction < 1000 && stateRef.current === "live") return;
      lastInteraction = now;
      if (!document.hidden) {
        if (stateRef.current === "inactive") {
          updateState("live", "User interaction resumed");
        }
        scheduleIdleCheck();
      }
    };

    const onPageHide = () => {
      flushSessionEnd();
    };

    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("pointerdown", onActivity, { passive: true });
    window.addEventListener("keydown", onActivity, { passive: true });
    window.addEventListener("mousemove", onActivity, { passive: true });
    window.addEventListener("scroll", onActivity, { passive: true });
    window.addEventListener("pagehide", onPageHide);
    scheduleIdleCheck();

    const heartbeat = window.setInterval(() => {
      send({
        eventType: "heartbeat",
        menu: menuRef.current,
        tabState: stateRef.current,
      });
    }, HEARTBEAT_INTERVAL_MS);

    return () => {
      if (idleTimer !== undefined) window.clearTimeout(idleTimer);
      window.clearInterval(heartbeat);
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("pointerdown", onActivity);
      window.removeEventListener("keydown", onActivity);
      window.removeEventListener("mousemove", onActivity);
      window.removeEventListener("scroll", onActivity);
      window.removeEventListener("pagehide", onPageHide);
    };
  }, [enabled, organizationId, csrfToken, send, flushSessionEnd]);

  return { tabState, track, flushSessionEnd, activitySeq };
}
