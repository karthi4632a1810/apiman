import { useState, useRef, useEffect } from "react";
import { createPortal } from "react-dom";
import {
  ChevronRight,
  MessageCircleMore,
  Sparkle,
  Waypoints,
  AudioLines,
  X,
} from "lucide-react";
import { providerNames } from "./providers";
import type { RequestLogItem } from "./watiAnalytics";
import { callSections, modelName } from "./callPresentation";
import "./callDetails.css";

export function ProviderMark({ slug }: { slug: string }) {
  const Icon =
    slug === "wati"
      ? MessageCircleMore
      : slug === "gemini"
        ? Sparkle
        : slug === "openrouter"
          ? Waypoints
          : slug === "sarvam"
            ? AudioLines
            : null;
  return (
    <span className="provider-mark" data-provider={slug} aria-hidden="true">
      {Icon ? (
        <Icon size={17} fill={slug === "gemini" ? "currentColor" : "none"} />
      ) : slug === "groq" ? (
        "g"
      ) : (
        slug.slice(0, 1).toUpperCase()
      )}
    </span>
  );
}
function provider(slug: string) {
  return Object.hasOwn(providerNames, slug) ? providerNames[slug] : slug;
}
export function CallButton({
  row: r,
  full = false,
}: {
  row: RequestLogItem;
  full?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const topic = r.templateName || modelName(r.exchange, r.routePath);
  return (
    <>
      <button
        type="button"
        className={"inspect-call" + (full ? " full" : "")}
        onClick={() => setOpen(true)}
        aria-haspopup="dialog"
        title="View call details"
      >
        <ProviderMark slug={r.providerSlug} />
        <span>
          <b>
            {provider(r.providerSlug)} · {r.applicationSlug}
          </b>
          {full && (
            <small>
              {new Date(r.createdAt).toLocaleString()}
              {topic && " · " + topic}
            </small>
          )}
          {full && r.documentMatch && <small>{r.documentMatch}</small>}
        </span>
        {full && <strong data-ok={r.success}>{r.httpStatus}</strong>}
        <ChevronRight size={14} />
      </button>
      {open &&
        createPortal(
          <CallDialog row={r} close={() => setOpen(false)} />,
          document.body,
        )}
    </>
  );
}
function CallDialog({
  row: r,
  close,
}: {
  row: RequestLogItem;
  close: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const el = ref.current!;
    el.showModal();
    return () => el.close();
  }, []);
  const { exchange, ...trace } = r;
  const model = modelName(exchange, r.routePath);
  const sections = exchange ? callSections(exchange, r.providerSlug) : [];
  return (
    <dialog
      ref={ref}
      className="call-dialog"
      aria-labelledby="call-heading"
      onCancel={close}
      onClick={(e) => {
        if (e.target === ref.current) close();
      }}
    >
      <header>
        <ProviderMark slug={r.providerSlug} />
        <h2 id="call-heading">
          {provider(r.providerSlug)} · {r.applicationSlug}
        </h2>
        <button type="button" aria-label="Close call details" onClick={close}>
          <X size={18} />
        </button>
      </header>
      <article>
        <div className="call-stats">
          <strong data-ok={r.success}>HTTP {r.httpStatus}</strong>
          {r.upstreamStatus != null && <span>Upstream {r.upstreamStatus}</span>}
          <span>{r.latencyMs} ms</span>
          <time>{new Date(r.createdAt).toLocaleString()}</time>
        </div>
        <p>
          {r.method} {r.routePath}
        </p>
        {r.templateName && (
          <p>
            Template · <b>{r.templateName}</b>
          </p>
        )}
        {model && (
          <p>
            Model · <b>{model}</b>
          </p>
        )}
        {r.deliveryStatus && (
          <p>
            Delivery · {r.deliveryStatus} {r.lastWebhookEvent}{" "}
            {r.webhookReceivedAt &&
              new Date(r.webhookReceivedAt).toLocaleString()}
          </p>
        )}
        {[
          r.errorCode,
          r.failureReason,
          r.deliveryFailedCode,
          r.deliveryFailedDetail,
        ]
          .filter(Boolean)
          .map((x, i) => (
            <p className="call-error" key={i}>
              {x}
            </p>
          ))}
        {!exchange || !Object.keys(exchange).length ? (
          <p className="call-note">
            {r.canViewExchange === false ? (
              <>
                Your role can see call metadata only. An organization owner or
                admin can check whether the request and reply were saved.
              </>
            ) : r.canViewExchange === true ? (
              <>
                APIMAN has no saved request or reply for this call. Check that
                the gateway runs with <code>APIMAN_CAPTURE_JSON=1</code> for
                future calls. Enabling capture won’t recover this one.
              </>
            ) : (
              <>
                Request and reply unavailable. The server didn’t indicate
                whether this is a recording or access issue.
              </>
            )}
          </p>
        ) : (
          <>
            {r.templateName &&
              !(exchange.request as Record<string, unknown> | undefined)
                ?.templateBody && (
                <p className="call-note">
                  Template text wasn’t captured for this send.
                </p>
              )}
            {sections.map(({ label, text }, i) => (
              <section key={i}>
                <h3>{label}</h3>
                <pre>{text}</pre>
              </section>
            ))}
            {exchange.streamed === true && (
              <p>
                Stream capture includes visible text from the first result only.
              </p>
            )}
            {(["request", "response"] as const).map((k) =>
              exchange[k] != null ? (
                <details key={k} open={!sections.length}>
                  <summary>
                    {k === "request" ? "Request" : "Response"} JSON
                  </summary>
                  <pre>{JSON.stringify(exchange[k], null, 2)}</pre>
                </details>
              ) : (
                <p key={k}>No {k} body recorded.</p>
              ),
            )}
            <p className="call-note">
              Capture is limited to 32 KiB per JSON body. Large, empty or
              unsupported bodies may be missing. Sensitive fields are masked.
            </p>
          </>
        )}
        <details>
          <summary>Call metadata and trace IDs</summary>
          <pre>{JSON.stringify(trace, null, 2)}</pre>
        </details>
      </article>
    </dialog>
  );
}
