import { trackRead } from "./LiveSync";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Check, Copy, X } from "lucide-react";
import type { ControlFailure, ControlResult } from "./controlPlane";
import { peekAnalyticsCache, type ProviderAppItem } from "./watiAnalytics";

export type App = ProviderAppItem;
export type Context = {
  app: App;
  org: string;
  csrf: string;
  permissions: string[];
  expire: () => void;
  updateTotals: () => void;
};
export const origin =
  window.location.port === "1008" || window.location.port === "5173"
    ? `${window.location.protocol}//${window.location.hostname}:2008`
    : window.location.origin;
export function useResource<T>(
  load: () => Promise<ControlResult<T>>,
  expire: () => void,
  preserve = false,
  peekKey?: string,
  displayKey = peekKey,
) {
  const [revision, setRevision] = useState(0);
  const reload = useCallback(() => setRevision((v) => v + 1), []);
  const peek = peekKey ? peekAnalyticsCache<T>(peekKey) : undefined;
  const [state, setState] = useState<{ key?: string; result?: ControlResult<T> }>(() => ({
    key: displayKey,
    result: peek,
  }));
  // Show a cached result immediately. Load or refresh in parallel with any moving label.
  const result = state.key === displayKey ? state.result : peek;
  useLayoutEffect(() => {
    let current = true;
    const cached = peekKey ? peekAnalyticsCache<T>(peekKey) : undefined;
    if (cached || !preserve) setState({ key: displayKey, result: cached });
    trackRead(load()).then((value) => {
      if (!current) return;
      if (!value.ok && value.code === "UNAUTHENTICATED") expire();
      else setState({ key: displayKey, result: value });
    });
    return () => {
      current = false;
    };
  }, [load, expire, revision, preserve, peekKey, displayKey]);
  return {
    data: result?.ok ? result.data : undefined,
    error: result && !result.ok ? result : undefined,
    loading: !result,
    reload,
  };
}

export function Alert({ error, text }: { error?: ControlFailure; text?: string }) {
  if (!error && !text) return null;
  return (
    <div className="wa-error" role="alert">
      {text ?? error?.message}
      {error?.requestId && <small>Request ID {error.requestId}</small>}
    </div>
  );
}
export function Clip({ label, value }: { label: string; value: string }) {
  const [note, setNote] = useState("");
  useEffect(() => {
    if (note) {
      const t = setTimeout(() => setNote(""), 2200);
      return () => clearTimeout(t);
    }
  }, [note]);
  return (
    <button
      type="button"
      className="wa-link"
      aria-label={label}
      onClick={async () => {
        try {
          await navigator.clipboard.writeText(value);
          setNote("Copied");
        } catch {
          setNote("Select and copy manually");
        }
      }}
    >
      {note === "Copied" ? <Check /> : <Copy />}
      <span aria-live="polite">{note || label}</span>
    </button>
  );
}

export function Modal({
  title,
  close,
  children,
  busy = false,
}: {
  title: string;
  close: () => void;
  children: ReactNode;
  busy?: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const el = ref.current!;
    el.showModal();
    return () => el.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className="wa-modal"
      aria-label={title}
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) close();
      }}
    >
      <div className="wa-row">
        <h2>{title}</h2>
        <button type="button" className="wa-icon" aria-label="Close" disabled={busy} onClick={close}>
          <X />
        </button>
      </div>
      {children}
    </dialog>
  );
}

export function Pager({
  page,
  more,
  change,
}: {
  page: number;
  more: boolean;
  change: (page: number) => void;
}) {
  if (!more && page === 1) return null;
  return (
    <div className="wa-pager">
      <button disabled={page === 1} onClick={() => change(page - 1)}>
        Previous
      </button>
      <span>Page {page}</span>
      <button disabled={!more} onClick={() => change(page + 1)}>
        Next
      </button>
    </div>
  );
}
