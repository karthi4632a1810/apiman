import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { clearAnalyticsCache } from "./watiAnalytics";

type Change = "traffic" | "catalog";
const changes = new EventTarget();
let pendingReads = 0;
export function trackRead<T>(request: Promise<T>) {
  pendingReads++;
  return request.finally(() => {
    pendingReads--;
  });
}
export function useLiveRefresh(
  org: string,
  active: boolean,
  refresh: () => void,
  catalogOnly = false,
) {
  const latest = useRef(refresh);
  useLayoutEffect(() => {
    latest.current = refresh;
  });
  useEffect(() => {
    if (!active) return;
    const update = (event: Event) => {
      const detail = (event as CustomEvent<{ org: string; kind: Change }>)
        .detail;
      if (detail.org === org && (!catalogOnly || detail.kind === "catalog"))
        latest.current();
    };
    changes.addEventListener("change", update);
    return () => changes.removeEventListener("change", update);
  }, [org, active, catalogOnly]);
}

export function LiveSync({ org }: { org: string }) {
  const [status, setStatus] = useState("Connecting");
  useEffect(() => {
    let stopped = false,
      socket: WebSocket | undefined,
      retry = 0,
      watchdog = 0,
      flush = 0,
      attempt = 0,
      last = 0;
    let pending: Change | undefined;
    let connected = false;
    function publish() {
      flush = 0;
      if (document.hidden || !pending) return;
      // Leave the inspected record and partially typed dates alone.
      if (
        pendingReads ||
        document.querySelector(
          "dialog.call-dialog[open],.traffic-range-inline input:focus",
        )
      ) {
        flush = window.setTimeout(publish, 400);
        return;
      }
      last = Date.now();
      const kind = pending;
      pending = undefined;
      clearAnalyticsCache();
      changes.dispatchEvent(
        new CustomEvent("change", { detail: { org, kind } }),
      );
    }
    function queue(kind: Change) {
      if (pending !== "catalog") pending = kind;
      if (!flush)
        flush = window.setTimeout(
          publish,
          Math.max(100, 1500 - (Date.now() - last)),
        );
    }
    function reconnect() {
      if (stopped) return;
      connected = false;
      setStatus("Polling");
      clearTimeout(watchdog);
      clearTimeout(retry);
      retry = window.setTimeout(
        connect,
        Math.min(30000, 1000 * 2 ** attempt++) + Math.random() * 500,
      );
    }
    function connect() {
      if (stopped || document.hidden) return;
      clearTimeout(retry);
      const url = new URL(
        "/api/v1/organizations/" + encodeURIComponent(org) + "/live",
        location.origin,
      );
      url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
      try {
        const ws = new WebSocket(url);
        socket = ws;
        watchdog = window.setTimeout(() => ws.close(), 10000);
        ws.onmessage = (event) => {
          if (stopped || ws !== socket) return;
          if (event.data === "ready") {
            clearTimeout(watchdog);
            connected = true;
            attempt = 0;
            setStatus("Live");
            queue("catalog");
          } else if (event.data === "traffic" || event.data === "catalog")
            queue(event.data);
        };
        ws.onclose = () => {
          if (socket === ws) reconnect();
        };
      } catch {
        reconnect();
      }
    }
    function resume() {
      if (document.hidden) return;
      queue("catalog");
      if (!socket || socket.readyState === WebSocket.CLOSED) connect();
    }
    connect();
    const fallback = setInterval(() => {
      if (!connected && !document.hidden) queue("catalog");
    }, 15000);
    // Roll the calendar forward even during a quiet night.
    let day = new Date().toDateString();
    const midnight = setInterval(() => {
      const next = new Date().toDateString();
      if (day !== next) {
        day = next;
        queue("traffic");
      }
    }, 15000);
    document.addEventListener("visibilitychange", resume);
    window.addEventListener("online", resume);
    return () => {
      stopped = true;
      clearInterval(midnight);
      clearInterval(fallback);
      clearTimeout(retry);
      clearTimeout(flush);
      clearTimeout(watchdog);
      document.removeEventListener("visibilitychange", resume);
      window.removeEventListener("online", resume);
      socket?.close();
    };
  }, [org]);
  return (
    <span
      className="sync-status"
      data-live={status === "Live"}
      title={
        status === "Polling"
          ? "WebSocket unavailable. Checking every 15 seconds."
          : "Dashboard sync"
      }
    >
      {status}
    </span>
  );
}
