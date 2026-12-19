import { useCallback, useState } from "react";
import { ChevronRight, Search } from "lucide-react";
import { changeView, TabIndicator } from "./viewTransition";
import { successRate } from "./analyticsTime";
import { Pager, useResource } from "./WatiControls";
import {
  analyticsRequestsKey,
  fetchAnalyticsRequests,
  fetchWatiWebhookEvents,
  watiWebhooksKey,
  type AnalyticsFilters,
  type AnalyticsSummary,
  type ApiUsage,
  type ProviderUsage,
} from "./watiAnalytics";
import type { ControlFailure } from "./controlPlane";
import { SERVICE_LINE_META, getSeriesKeysForProvider, providerNames, providerSlugs } from "./providers";

const providerName = (slug: string) => (Object.hasOwn(providerNames, slug) ? providerNames[slug] : slug);

export function LoadError({ error, retry }: { error: ControlFailure; retry: () => void }) {
  const message =
    error.code === "NOT_FOUND" || error.code === "INVALID_RESPONSE"
      ? "Analytics are unavailable. Check that the management API is up to date."
      : error.code === "INVALID_REQUEST"
        ? "Check the selected time range and filters."
        : error.message;
  return (
    <div role="alert" className="traffic-message">
      {message} <button onClick={retry}>Retry</button>
      {error.requestId && <small>Request ID {error.requestId}</small>}
    </div>
  );
}

export function DeliveryBadge({
  status,
  detail,
}: {
  status: string | null | undefined;
  detail?: string | null;
}) {
  if (!status) return null;
  const key = status.toLowerCase();
  const label = key.charAt(0).toUpperCase() + key.slice(1);
  return (
    <span className="delivery-badge" data-status={key} title={detail ?? undefined}>
      {label}
    </span>
  );
}

export function ProviderBreakdown({
  data,
  choose,
}: {
  data: AnalyticsSummary;
  choose: (provider: string) => void;
}) {
  const bySlug = new Map(data.byProvider.map((p) => [p.providerSlug, p]));
  const total = data.totals.totalCalls;
  return (
    <div className="traffic-providers" role="group" aria-label="Calls by provider">
      {providerSlugs.map((slug) => {
        const p = bySlug.get(slug);
        const totalCalls = p?.totalCalls ?? 0;
        const successCalls = p?.successCalls ?? 0;
        const failedCalls = p?.failedCalls ?? 0;
        const lineKeys = getSeriesKeysForProvider(slug);
        return (
          <button key={slug} onClick={() => choose(slug)}>
            <span>
              <span className="provider-swatches" aria-hidden>
                {lineKeys.map((k) => (
                  <i
                    key={k}
                    className="provider-swatch"
                    style={{ background: SERVICE_LINE_META[k].cssVar }}
                    title={SERVICE_LINE_META[k].label}
                  />
                ))}
              </span>
              {providerName(slug)} <b>{totalCalls.toLocaleString()}</b> <ChevronRight size={14} />
            </span>
            <span className="traffic-share" aria-hidden>
              <i style={{ width: total ? (successCalls / total) * 100 + "%" : "0%" }} />
              <i style={{ width: total ? (failedCalls / total) * 100 + "%" : "0%" }} />
            </span>
            <small>
              {successCalls.toLocaleString()} succeeded · {failedCalls.toLocaleString()} failed
            </small>
          </button>
        );
      })}
    </div>
  );
}

function UsageCells({ row }: { row: ProviderUsage }) {
  return (
    <>
      <td data-label="Calls">
        <b>{row.totalCalls.toLocaleString()}</b>
      </td>
      <td data-label="Succeeded" className="traffic-green">
        {row.successCalls.toLocaleString()}
      </td>
      <td data-label="Failed" className={row.failedCalls ? "traffic-red" : ""}>
        {row.failedCalls.toLocaleString()}
      </td>
      <td data-label="Success rate">{successRate(row)}</td>
      <td data-label="Avg latency">{Math.round(row.avgLatencyMs).toLocaleString()} ms</td>
    </>
  );
}

export type Operation = { id: string; name: string };

function apiName(r: ApiUsage) {
  return r.operationName || (r.providerSlug === "wati" ? "Other WATI API" : providerName(r.providerSlug));
}

export function Breakdown({
  data,
  choose,
  singleApp,
}: {
  data: AnalyticsSummary;
  choose: (operation: Operation) => void;
  singleApp: boolean;
}) {
  const [tab, setTab] = useState("APIs");
  const [search, setSearch] = useState("");
  const { byEndpoint, byTemplate, byApplication, byFailure } = data;
  const items = byEndpoint.filter((r) =>
    `${apiName(r)} ${r.method} ${r.routePath}`.toLowerCase().includes(search.trim().toLowerCase()),
  );
  const tabs = ["APIs", ...(singleApp ? [] : ["Applications"]), "Templates", "Failures"];
  return (
    <section className="traffic-section" aria-label="Call breakdown">
      <div className="traffic-heading">
        <div className="traffic-tabs">
          {tabs.map((t) => (
            <button
              key={t}
              aria-pressed={tab === t}
              onClick={() => {
                if (tab !== t) changeView("tab", () => setTab(t));
              }}
            >
              {t}
              {tab === t && <TabIndicator name="breakdown-tab" />}
            </button>
          ))}
        </div>
        {tab === "APIs" && (byEndpoint.length > 5 || search) && (
          <label className="traffic-search">
            <Search size={15} aria-hidden />
            <input
              type="search"
              aria-label="Find an API"
              placeholder="Find an API"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
          </label>
        )}
      </div>
      <div className="traffic-scroll">
        <table className={"traffic-table " + (tab === "Failures" ? "traffic-failures" : "traffic-usage")}>
          <thead>
            {tab === "Failures" ? (
              <tr>
                <th>Error code</th>
                <th>Reason</th>
                <th>Count</th>
                <th>Last seen</th>
              </tr>
            ) : (
              <tr>
                <th>
                  {tab === "APIs" ? "API operation" : tab === "Applications" ? "Application" : "Template"}
                </th>
                <th>Calls</th>
                <th>Succeeded</th>
                <th>Failed</th>
                <th>Success rate</th>
                <th>Avg latency</th>
              </tr>
            )}
          </thead>
          <tbody>
            {tab === "APIs" &&
              items.map((r) => (
                <tr key={JSON.stringify([r.providerSlug, r.method, r.routePath])}>
                  <td>
                    {r.operationId ? (
                      <button
                        className="traffic-link"
                        onClick={() => choose({ id: r.operationId!, name: apiName(r) })}
                      >
                        {apiName(r)} <ChevronRight size={14} />
                      </button>
                    ) : (
                      <strong>{apiName(r)}</strong>
                    )}
                    <code>
                      {r.method} {r.routePath}
                    </code>
                  </td>
                  <UsageCells row={r} />
                </tr>
              ))}
            {tab === "Templates" &&
              byTemplate.map((r) => (
                <tr key={r.providerSlug + ":" + r.templateName}>
                  <td>
                    {r.templateName}
                    <small>Last call {new Date(r.lastCalledAt).toLocaleString()}</small>
                  </td>
                  <UsageCells row={r} />
                </tr>
              ))}
            {tab === "Applications" &&
              byApplication.map((r) => (
                <tr key={JSON.stringify([r.providerSlug, r.applicationId, r.applicationSlug])}>
                  <td>
                    {r.applicationSlug}
                    <small>{providerName(r.providerSlug)}</small>
                  </td>
                  <UsageCells row={r} />
                </tr>
              ))}
            {tab === "Failures" &&
              byFailure.map((r) => (
                <tr key={JSON.stringify([r.errorCode, r.failureReason])}>
                  <td>{r.errorCode}</td>
                  <td>{r.failureReason}</td>
                  <td data-label="Count" className="traffic-red">
                    {r.count.toLocaleString()}
                  </td>
                  <td data-label="Last seen">{new Date(r.lastSeenAt).toLocaleString()}</td>
                </tr>
              ))}
          </tbody>
        </table>
        {tab === "APIs" && !items.length && <p className="traffic-message">No matching APIs.</p>}
        {tab === "Templates" && !byTemplate.length && (
          <p className="traffic-message">No calls with a recorded template name.</p>
        )}
        {tab === "Failures" && !byFailure.length && (
          <p className="traffic-message">No failures in this period.</p>
        )}
      </div>
    </section>
  );
}

export function RecentCalls({
  initialOutcome="all",
  org,
  expire,
  filters,
}: {
  org: string;
  expire: () => void;
  initialOutcome?: "all"|"success"|"failed";
  filters: AnalyticsFilters;
}) {
  const [outcome, setOutcome] = useState<"all" | "success" | "failed">(initialOutcome);
  const [cursors, setCursors] = useState<string[]>([]);
  const beforeId = cursors.at(-1);
  const load = useCallback(
    () => fetchAnalyticsRequests(org, { ...filters, outcome, beforeId, limit: 21 }),
    [org, filters, outcome, beforeId],
  );
  const requestsKey = analyticsRequestsKey(org, { ...filters, outcome, beforeId, limit: 21 });
  const { data, loading, error, reload } = useResource(load, expire, false, requestsKey);
  return (
    <section className="traffic-section">
      <div className="traffic-heading">
        <h3>Recent gateway calls</h3>
        <select
          value={outcome}
          aria-label="Filter outcome"
          onChange={(e) => {
            setOutcome(e.target.value as typeof outcome);
            setCursors([]);
          }}
        >
          <option value="all">All outcomes</option>
          <option value="success">Succeeded only</option>
          <option value="failed">Failed only</option>
        </select>
      </div>
      {error && <LoadError error={error} retry={reload} />}
      {loading && (
        <p role="status" className="traffic-message">
          Loading calls…
        </p>
      )}
      {data &&
        (data.length ? (
          <>
            <div className="traffic-scroll">
              <table className="traffic-table traffic-recent">
                <thead>
                  <tr>
                    <th>Time</th>
                    <th>Application / API</th>
                    <th>Template</th>
                    <th>HTTP</th>
                    <th>Outcome</th>
                    <th>Latency</th>
                  </tr>
                </thead>
                <tbody>
                  {data.slice(0, 20).map((r) => (
                    <tr key={r.id}>
                      <td>{new Date(r.createdAt).toLocaleString()}</td>
                      <td>
                        {r.applicationSlug} · {providerName(r.providerSlug)}
                        <code>
                          {r.method} {r.routePath}
                        </code>
                      </td>
                      <td data-label="Template">{r.templateName ?? "—"}
                      {r.exchange && <details><summary>Request &amp; reply</summary><pre style={{whiteSpace:"pre-wrap",overflowWrap:"anywhere",maxWidth:"min(440px,65vw)",maxHeight:320,overflow:"auto"}}>{JSON.stringify(r.exchange,null,2)}</pre></details>}</td>
                      <td data-label="HTTP">{r.httpStatus}</td>
                      <td
                        data-label="Outcome"
                        className={r.success && r.deliveryStatus !== "failed" ? "traffic-green" : "traffic-red"}
                      >
                        <div style={{ display: "inline-flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                          <span>{r.success ? "Succeeded" : r.errorCode || "Failed"}</span>
                          <DeliveryBadge status={r.deliveryStatus} detail={r.deliveryFailedDetail} />
                        </div>
                        {(r.deliveryFailedDetail || r.failureReason) && (
                          <small>{r.deliveryFailedDetail ?? r.failureReason}</small>
                        )}
                        {!r.deliveryFailedDetail && !r.failureReason && r.lastWebhookEvent && (
                          <small>
                            {r.lastWebhookEvent}
                            {r.watiMessageId ? ` · ${r.watiMessageId}` : ""}
                          </small>
                        )}
                      </td>
                      <td data-label="Latency">{r.latencyMs} ms</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <Pager
              page={cursors.length + 1}
              more={data.length > 20}
              change={(n) =>
                setCursors(n > cursors.length + 1 ? [...cursors, data[19].id] : cursors.slice(0, -1))
              }
            />
          </>
        ) : (
          <p className="traffic-message">No calls match these filters.</p>
        ))}
    </section>
  );
}

export function WatiWebhookFeed({
  org,
  expire,
  filters,
}: {
  org: string;
  expire: () => void;
  filters: AnalyticsFilters;
}) {
  const [statusFilter, setStatusFilter] = useState("");
  const [includeUnmatched, setIncludeUnmatched] = useState(!filters.applicationId);
  const [cursors, setCursors] = useState<string[]>([]);
  const beforeId = cursors.at(-1);
  const query = {
    applicationId: filters.applicationId,
    includeUnmatched: filters.applicationId ? includeUnmatched : true,
    status: statusFilter || undefined,
    range: filters.range,
    beforeId,
    limit: 21,
  };
  const load = useCallback(
    () => fetchWatiWebhookEvents(org, query),
    [org, filters.applicationId, includeUnmatched, statusFilter, filters.range, beforeId],
  );
  const key = watiWebhooksKey(org, query);
  const { data, loading, error, reload } = useResource(load, expire, false, key);
  return (
    <section className="traffic-section">
      <div className="traffic-heading">
        <h3>WATI webhook delivery events</h3>
        <div className="traffic-wati-checks">
          {filters.applicationId && (
            <label className="traffic-wati-check" data-checked={includeUnmatched}>
              <input
                type="checkbox"
                checked={includeUnmatched}
                onChange={(e) => {
                  setIncludeUnmatched(e.target.checked);
                  setCursors([]);
                }}
              />
              <span>Include unmatched webhooks</span>
            </label>
          )}
          <select
            value={statusFilter}
            aria-label="Filter webhook delivery status"
            onChange={(e) => {
              setStatusFilter(e.target.value);
              setCursors([]);
            }}
          >
            <option value="">All webhook statuses</option>
            <option value="queued">Queued</option>
            <option value="sent">Sent</option>
            <option value="delivered">Delivered</option>
            <option value="read">Read</option>
            <option value="replied">Replied</option>
            <option value="failed">Failed</option>
          </select>
        </div>
      </div>
      {error && <LoadError error={error} retry={reload} />}
      {loading && (
        <p role="status" className="traffic-message">
          Loading WATI webhook events…
        </p>
      )}
      {data &&
        (data.length ? (
          <>
            <div className="traffic-scroll">
              <table className="traffic-table traffic-recent">
                <thead>
                  <tr>
                    <th>Received</th>
                    <th>Application / Event</th>
                    <th>Delivery</th>
                    <th>Template / IDs</th>
                    <th>Detail</th>
                  </tr>
                </thead>
                <tbody>
                  {data.slice(0, 20).map((ev) => (
                    <tr key={ev.id}>
                      <td>{new Date(ev.receivedAt).toLocaleString()}</td>
                      <td>
                        {ev.applicationSlug ?? "Global WATI"}
                        <code>{ev.eventType}</code>
                      </td>
                      <td data-label="Delivery">
                        <DeliveryBadge
                          status={ev.normalizedStatus ?? ev.statusString ?? ev.eventType}
                          detail={ev.failedDetail}
                        />
                      </td>
                      <td data-label="Template">
                        {ev.templateName ?? "—"}
                        {(ev.watiMessageId || ev.localMessageId || ev.whatsappMessageId) && (
                          <small>
                            {ev.watiMessageId ?? ev.whatsappMessageId ?? ev.localMessageId}
                          </small>
                        )}
                      </td>
                      <td
                        data-label="Detail"
                        className={ev.normalizedStatus === "failed" ? "traffic-red" : undefined}
                      >
                        {ev.failedDetail || ev.failedCode
                          ? `${ev.failedCode ? `[${ev.failedCode}] ` : ""}${ev.failedDetail ?? ""}`
                          : ev.statusString ?? "OK"}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <Pager
              page={cursors.length + 1}
              more={data.length > 20}
              change={(n) =>
                setCursors(n > cursors.length + 1 ? [...cursors, data[19].id] : cursors.slice(0, -1))
              }
            />
          </>
        ) : (
          <p className="traffic-message">No WATI webhook events recorded in this period.</p>
        ))}
    </section>
  );
}
