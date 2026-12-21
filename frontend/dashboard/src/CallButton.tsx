import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  AudioLines,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  CircleAlert,
  Clock,
  Code2,
  Copy,
  Cpu,
  Download,
  FileJson,
  Info,
  MessageCircleMore,
  Sparkle,
  Waypoints,
  X,
} from "lucide-react";
import { providerNames } from "./providers";
import type { RequestLogItem } from "./watiAnalytics";
import { callSections, modelName } from "./callPresentation";
import "./callDetails.css";

type DialogTab = "overview" | "request" | "response" | "metadata";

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

function formatJsonText(raw: string): { text: string; isJson: boolean } {
  const trimmed = raw.trim();
  if (!trimmed || (trimmed[0] !== "{" && trimmed[0] !== "[")) {
    return { text: raw, isJson: false };
  }
  try {
    return { text: JSON.stringify(JSON.parse(trimmed), null, 2), isJson: true };
  } catch {
    return { text: raw, isJson: false };
  }
}

function formatSecondsMs(value: unknown): string | null {
  if (typeof value !== "number" || !Number.isFinite(value)) return null;
  return `${Math.round(value * 1000)} ms`;
}

function parseUsageSummary(raw: string) {
  try {
    const o = JSON.parse(raw) as Record<string, unknown>;
    if (!o || typeof o !== "object" || Array.isArray(o)) return null;
    const num = (k: string) =>
      typeof o[k] === "number" && Number.isFinite(o[k]) ? (o[k] as number) : undefined;
    const prompt = num("prompt_tokens") ?? num("promptTokenCount") ?? num("input_tokens");
    const completion =
      num("completion_tokens") ?? num("candidatesTokenCount") ?? num("output_tokens");
    const total = num("total_tokens") ?? num("totalTokenCount");
    const queueTime = formatSecondsMs(o.queue_time);
    const promptTime = formatSecondsMs(o.prompt_time);
    const completionTime = formatSecondsMs(o.completion_time);
    const totalTime = formatSecondsMs(o.total_time);
    if (
      prompt === undefined &&
      completion === undefined &&
      total === undefined &&
      !totalTime
    ) {
      return null;
    }
    return {
      prompt,
      completion,
      total: total ?? (prompt !== undefined && completion !== undefined ? prompt + completion : undefined),
      queueTime,
      promptTime,
      completionTime,
      totalTime,
      raw,
    };
  } catch {
    return null;
  }
}

function roleTone(label: string): string {
  const k = label.toLowerCase();
  if (k === "system") return "system";
  if (k === "user" || k === "input") return "user";
  if (k === "assistant" || k === "reply" || k === "streamed reply") return "assistant";
  if (k === "tool") return "tool";
  if (k.includes("error")) return "error";
  if (k === "message preview" || k === "template body" || k === "message") return "message";
  return "default";
}

function CopyTextButton({
  value,
  label = "Copy",
  compact = false,
}: {
  value: string;
  label?: string;
  compact?: boolean;
}) {
  const [copied, setCopied] = useState(false);
  async function handleCopy() {
    try {
      await navigator.clipboard.writeText(value);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      // Ignore clipboard failure silently on restricted origins.
    }
  }
  return (
    <button
      type="button"
      className={"call-action-btn" + (compact ? " compact" : "") + (copied ? " copied" : "")}
      onClick={() => void handleCopy()}
      aria-label={copied ? "Copied" : label}
      title={copied ? "Copied" : label}
    >
      {copied ? <Check size={13} aria-hidden /> : <Copy size={13} aria-hidden />}
      {!compact && <span>{copied ? "Copied" : label}</span>}
    </button>
  );
}

function downloadJson(filename: string, data: unknown) {
  const blob = new Blob([JSON.stringify(data, null, 2)], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
}

function SectionCard({ label, text }: { label: string; text: string }) {
  const tone = roleTone(label);
  const formatted = useMemo(() => formatJsonText(text), [text]);
  const isLong = formatted.text.length > 900 || formatted.text.split("\n").length > 18;
  const [expanded, setExpanded] = useState(tone !== "system" && !isLong);

  return (
    <section className="call-card" data-tone={tone}>
      <div className="call-card-head">
        <span className="call-role-pill" data-tone={tone}>
          {label}
        </span>
        <div className="call-card-actions">
          {formatted.isJson && <span className="call-mini-tag">JSON</span>}
          <CopyTextButton value={formatted.text} label={`Copy ${label}`} compact />
          {(isLong || tone === "system") && (
            <button
              type="button"
              className="call-action-btn compact"
              onClick={() => setExpanded((v) => !v)}
              aria-expanded={expanded}
              title={expanded ? "Collapse" : "Expand"}
            >
              {expanded ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
            </button>
          )}
        </div>
      </div>
      {expanded ? (
        <pre className={formatted.isJson ? "call-code" : "call-prose"}>
          {formatted.text}
        </pre>
      ) : (
        <button
          type="button"
          className="call-collapsed-preview"
          onClick={() => setExpanded(true)}
        >
          <span>{text.replace(/\s+/g, " ").slice(0, 140)}{text.length > 140 ? "…" : ""}</span>
          <em>Show full {label.toLowerCase()}</em>
        </button>
      )}
    </section>
  );
}

function UsageCard({ raw }: { raw: string }) {
  const usage = useMemo(() => parseUsageSummary(raw), [raw]);
  if (!usage) return <SectionCard label="Usage" text={raw} />;
  const inputShare =
    usage.prompt !== undefined && usage.total && usage.total > 0
      ? Math.round((usage.prompt / usage.total) * 100)
      : null;

  return (
    <section className="call-card call-usage-card">
      <div className="call-card-head">
        <span className="call-role-pill" data-tone="usage">
          Token Usage &amp; Timing
        </span>
        <CopyTextButton value={raw} label="Copy usage JSON" compact />
      </div>
      <div className="call-usage-grid">
        {usage.total !== undefined && (
          <div className="call-usage-stat primary">
            <small>Total tokens</small>
            <strong>{usage.total.toLocaleString()}</strong>
          </div>
        )}
        {usage.prompt !== undefined && (
          <div className="call-usage-stat">
            <small>Prompt / Input</small>
            <strong>{usage.prompt.toLocaleString()}</strong>
          </div>
        )}
        {usage.completion !== undefined && (
          <div className="call-usage-stat">
            <small>Completion / Output</small>
            <strong>{usage.completion.toLocaleString()}</strong>
          </div>
        )}
        {usage.totalTime && (
          <div className="call-usage-stat">
            <small>Model time</small>
            <strong>{usage.totalTime}</strong>
          </div>
        )}
        {usage.queueTime && (
          <div className="call-usage-stat">
            <small>Queue time</small>
            <strong>{usage.queueTime}</strong>
          </div>
        )}
        {usage.promptTime && (
          <div className="call-usage-stat">
            <small>Prompt time</small>
            <strong>{usage.promptTime}</strong>
          </div>
        )}
        {usage.completionTime && (
          <div className="call-usage-stat">
            <small>Completion time</small>
            <strong>{usage.completionTime}</strong>
          </div>
        )}
      </div>
      {inputShare !== null && (
        <div className="call-usage-bar-wrap">
          <div className="call-usage-bar" aria-hidden>
            <i className="in" style={{ width: `${inputShare}%` }} />
            <i className="out" style={{ width: `${100 - inputShare}%` }} />
          </div>
          <div className="call-usage-bar-legend">
            <span>Input {inputShare}%</span>
            <span>Output {100 - inputShare}%</span>
          </div>
        </div>
      )}
    </section>
  );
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

export function CallDialog({
  row: r,
  close,
  initialTab = "overview",
}: {
  row: RequestLogItem;
  close: () => void;
  initialTab?: DialogTab;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const [tab, setTab] = useState<DialogTab>(initialTab);
  useEffect(() => {
    const el = ref.current!;
    el.showModal();
    return () => el.close();
  }, []);

  const { exchange, ...trace } = r;
  const hasExchange = Boolean(exchange && Object.keys(exchange).length > 0);
  const hasRequest = exchange?.request != null;
  const hasResponse = exchange?.response != null;
  const model = modelName(exchange, r.routePath);
  const sections = useMemo(
    () => (exchange ? callSections(exchange, r.providerSlug) : []),
    [exchange, r.providerSlug],
  );
  const finishReasons = sections.filter(
    (s) => s.label.toLowerCase() === "finish reason",
  );
  const usageSection = sections.find((s) => s.label.toLowerCase() === "usage");
  const usageParsed = usageSection ? parseUsageSummary(usageSection.text) : null;
  const mainSections = sections.filter(
    (s) =>
      s.label.toLowerCase() !== "finish reason" &&
      s.label.toLowerCase() !== "usage",
  );
  const errors = [
    r.errorCode,
    r.failureReason,
    r.deliveryFailedCode,
    r.deliveryFailedDetail,
  ].filter((x): x is string => Boolean(x));

  const metaRows: Array<[string, string | number | null | undefined]> = [
    ["Request ID", r.requestId],
    ["Correlation ID", r.correlationId],
    ["Application", r.applicationSlug],
    ["Provider", provider(r.providerSlug)],
    ["Endpoint", `${r.method} ${r.routePath}`],
    ["Mode", r.mode],
    ["HTTP Status", r.httpStatus],
    ["Upstream Status", r.upstreamStatus],
    ["Latency", `${r.latencyMs} ms`],
    ["Template", r.templateName],
    ["Model", model || null],
    ["Delivery Status", r.deliveryStatus],
    ["Last Webhook Event", r.lastWebhookEvent],
    [
      "Webhook Received",
      r.webhookReceivedAt ? new Date(r.webhookReceivedAt).toLocaleString() : null,
    ],
    ["WATI Message ID", r.watiMessageId],
    ["Local Message ID", r.watiLocalMessageId],
    ["WhatsApp Message ID", r.whatsappMessageId],
    ["Created At", new Date(r.createdAt).toLocaleString()],
  ];

  const visibleMeta = metaRows.filter(
    (entry): entry is [string, string | number] =>
      entry[1] !== null && entry[1] !== undefined && entry[1] !== "",
  );

  const tabs: Array<{ id: DialogTab; label: string; disabled?: boolean }> = [
    { id: "overview", label: "Overview" },
    { id: "request", label: "Request JSON", disabled: !hasRequest },
    { id: "response", label: "Response JSON", disabled: !hasResponse },
    { id: "metadata", label: "Metadata" },
  ];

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
      <div className="call-dialog-shell">
        <header className="call-head">
          <div className="call-head-title">
            <ProviderMark slug={r.providerSlug} />
            <div className="call-head-meta">
              <h2 id="call-heading">
                {provider(r.providerSlug)} · {r.applicationSlug}
              </h2>
              <div className="call-head-sub">
                <code>
                  {r.method} {r.routePath}
                </code>
                {model && (
                  <span className="call-chip">
                    <Cpu size={11} aria-hidden />
                    {model}
                  </span>
                )}
                {r.templateName && (
                  <span className="call-chip">{r.templateName}</span>
                )}
              </div>
            </div>
          </div>
          <div className="call-head-actions">
            <CopyTextButton value={r.requestId} label="Copy ID" />
            <button
              type="button"
              className="call-close-btn"
              aria-label="Close call details"
              onClick={close}
            >
              <X size={17} />
            </button>
          </div>
        </header>

        <div className="call-kpi-strip">
          <div className="call-kpi">
            <small>Status</small>
            <div className="call-kpi-val">
              <span className="call-status-pill" data-ok={r.success}>
                HTTP {r.httpStatus}
              </span>
              {r.upstreamStatus != null && r.upstreamStatus !== r.httpStatus && (
                <span className="call-sub-tag">Up {r.upstreamStatus}</span>
              )}
            </div>
          </div>
          <div className="call-kpi">
            <small>Latency</small>
            <strong>
              <Clock size={12} aria-hidden />
              {r.latencyMs.toLocaleString()} ms
            </strong>
          </div>
          {usageParsed?.total !== undefined && (
            <div className="call-kpi">
              <small>Tokens</small>
              <strong>{usageParsed.total.toLocaleString()}</strong>
            </div>
          )}
          {finishReasons.length > 0 && (
            <div className="call-kpi">
              <small>Finish</small>
              <span className="call-sub-tag accent">{finishReasons[0].text}</span>
            </div>
          )}
          {r.deliveryStatus && (
            <div className="call-kpi">
              <small>Delivery</small>
              <span className="delivery-badge" data-status={r.deliveryStatus.toLowerCase()}>
                {r.deliveryStatus}
              </span>
            </div>
          )}
          <div className="call-kpi call-kpi-time">
            <small>Recorded</small>
            <time>{new Date(r.createdAt).toLocaleString()}</time>
          </div>
        </div>

        <nav className="call-tabs" role="tablist" aria-label="Call detail sections">
          {tabs.map((t) => (
            <button
              key={t.id}
              type="button"
              role="tab"
              aria-selected={tab === t.id}
              disabled={t.disabled}
              onClick={() => setTab(t.id)}
            >
              {t.id === "request" || t.id === "response" ? (
                <FileJson size={13} aria-hidden />
              ) : t.id === "metadata" ? (
                <Info size={13} aria-hidden />
              ) : (
                <Code2 size={13} aria-hidden />
              )}
              {t.label}
            </button>
          ))}
        </nav>

        <article className="call-body">
          {errors.length > 0 && (
            <div className="call-error-box" role="alert">
              <CircleAlert size={15} aria-hidden />
              <div>
                {errors.map((err, i) => (
                  <p key={i}>{err}</p>
                ))}
              </div>
            </div>
          )}

          {tab === "overview" && (
            <>
              {!hasExchange ? (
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
                <div className="call-overview-stack">
                  {r.templateName &&
                    !(exchange?.request as Record<string, unknown> | undefined)
                      ?.templateBody && (
                      <p className="call-note">
                        Template text wasn’t captured for this send.
                      </p>
                    )}
                  {usageSection && <UsageCard raw={usageSection.text} />}
                  {mainSections.map(({ label, text }, i) => (
                    <SectionCard key={`${label}-${i}`} label={label} text={text} />
                  ))}
                  {!mainSections.length && !usageSection && (
                    <p className="call-note">
                      No structured message preview was detected. Open the{" "}
                      <strong>Request JSON</strong> or{" "}
                      <strong>Response JSON</strong> tabs to inspect the raw payload.
                    </p>
                  )}
                  {exchange?.streamed === true && (
                    <p className="call-note">
                      Stream capture includes visible text from the first result only.
                    </p>
                  )}
                  <p className="call-footnote">
                    Capture limit is 32 KiB per JSON body. Sensitive fields are masked automatically.
                  </p>
                </div>
              )}
            </>
          )}

          {tab === "request" && hasRequest && (
            <div className="call-json-pane">
              <div className="call-json-toolbar">
                <span>Request payload</span>
                <div>
                  <CopyTextButton
                    value={JSON.stringify(exchange?.request, null, 2)}
                    label="Copy JSON"
                  />
                  <button
                    type="button"
                    className="call-action-btn"
                    onClick={() =>
                      downloadJson(`apiman-${r.providerSlug}-request-${r.id}.json`, exchange?.request)
                    }
                  >
                    <Download size={13} aria-hidden />
                    <span>Download</span>
                  </button>
                </div>
              </div>
              <pre className="call-code call-code-tall">
                {JSON.stringify(exchange?.request, null, 2)}
              </pre>
            </div>
          )}

          {tab === "response" && hasResponse && (
            <div className="call-json-pane">
              <div className="call-json-toolbar">
                <span>Response payload</span>
                <div>
                  <CopyTextButton
                    value={JSON.stringify(exchange?.response, null, 2)}
                    label="Copy JSON"
                  />
                  <button
                    type="button"
                    className="call-action-btn"
                    onClick={() =>
                      downloadJson(`apiman-${r.providerSlug}-response-${r.id}.json`, exchange?.response)
                    }
                  >
                    <Download size={13} aria-hidden />
                    <span>Download</span>
                  </button>
                </div>
              </div>
              <pre className="call-code call-code-tall">
                {JSON.stringify(exchange?.response, null, 2)}
              </pre>
            </div>
          )}

          {tab === "metadata" && (
            <div className="call-meta-pane">
              <dl className="call-meta-grid">
                {visibleMeta.map(([k, v]) => (
                  <div key={k} className="call-meta-row">
                    <dt>{k}</dt>
                    <dd>
                      <code>{String(v)}</code>
                      <CopyTextButton value={String(v)} label={`Copy ${k}`} compact />
                    </dd>
                  </div>
                ))}
              </dl>
              <details className="call-raw-meta">
                <summary>Raw metadata JSON</summary>
                <pre className="call-code">{JSON.stringify(trace, null, 2)}</pre>
              </details>
            </div>
          )}
        </article>
      </div>
    </dialog>
  );
}
