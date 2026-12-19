import { CallButton, ProviderMark } from "./CallButton";
import { useCallback, useEffect, useState } from "react";
import { ChevronRight, RefreshCw } from "lucide-react";
import { fetchAnalyticsRequests } from "./watiAnalytics";
import { DeliveryBadge } from "./AnalyticsBreakdown";
import { Alert, Clip, Pager, useResource, type Context, type App } from "./WatiControls";
import type { Endpoint } from "./wati";

export function Calls({
  ctx,
  initial,
  catalog,
  assignments,
}: {
  ctx: Context;
  initial: string;
  catalog: Endpoint[];
  assignments: App[];
}) {
  const [op, setOp] = useState(initial);
  const [outcome, setOutcome] = useState<"all" | "success" | "failed">("all");
  const [cursors, setCursors] = useState<string[]>([]);
  const [auto, setAuto] = useState(false);
  const [all, setAll] = useState(false);
  const [tick, setTick] = useState(0);
  const beforeId = cursors.at(-1);
  const { org, app } = ctx;
  const load = useCallback(
    () =>
      fetchAnalyticsRequests(org, {
        providerSlug: "wati",
        applicationId: all ? undefined : app.applicationId,
        outcome,
        operation: op,
        beforeId,
        limit: 21,
      }),
    [org, app.applicationId, outcome, op, beforeId, tick, all],
  );
  const { data, error, loading, reload } = useResource(load, ctx.expire);
  const latest = data?.[0]?.id;
  const { updateTotals } = ctx;
  useEffect(() => {
    if (latest && !beforeId) updateTotals();
  }, [latest, beforeId, updateTotals]);
  useEffect(() => {
    if (!auto || beforeId || loading || error) return;
    const timer = setTimeout(() => setTick((v) => v + 1), 15000);
    return () => clearTimeout(timer);
  }, [auto, beforeId, loading, error]);
  return (
    <>
      <div className="wa-tools">
        <select
          aria-label="Call source"
          value={all ? "all" : "app"}
          onChange={(e) => {
            setAll(e.target.value === "all");
            setCursors([]);
          }}
        >
          <option value="app">{app.name}</option>
          <option value="all">All applications</option>
        </select>
        <select
          value={op}
          aria-label="Filter calls by API"
          onChange={(e) => {
            setOp(e.target.value);
            setCursors([]);
          }}
        >
          <option value="">All APIs</option>
          {catalog.map((api) => (
            <option key={api.id} value={api.id}>
              {api.name}
            </option>
          ))}
        </select>
        <select
          value={outcome}
          aria-label="Filter by outcome"
          onChange={(e) => {
            setOutcome(e.target.value as typeof outcome);
            setCursors([]);
          }}
        >
          <option value="all">All results</option>
          <option value="success">Successful</option>
          <option value="failed">Failed</option>
        </select>
        <label className="wa-check">
          <input
            type="checkbox"
            checked={auto}
            onChange={(e) => {
              setAuto(e.target.checked);
              setCursors([]);
            }}
          />
          Live · 15s
        </label>
        <button
          className="wa-icon"
          aria-label="Refresh calls"
          onClick={() => {
            setCursors([]);
            reload();
          }}
          disabled={loading}
        >
          <RefreshCw />
        </button>
      </div>
      <Alert error={error} />
      {loading && <p className="wa-empty">Fetching calls…</p>}
      {data?.length === 0 && <p className="wa-empty">No matching calls from {all ? "any application" : app.name}.</p>}
      {data?.slice(0, 20).map((r) => {
        const operation = catalog.find((a) => a.path === r.routePath && a.method === r.method);
        return (
          <details key={r.id} className="wa-call">
            <summary>
              <ChevronRight />
              <span className={r.success && r.deliveryStatus !== "failed" ? "wa-ok" : "wa-bad"}>
                {r.httpStatus} {r.success ? "OK" : "Failed"}
              </span>
              <DeliveryBadge status={r.deliveryStatus} detail={r.deliveryFailedDetail} />
              <span>
                <strong><ProviderMark slug="wati" /> {operation?.name ?? r.routePath}</strong>
                <small>
                  {r.applicationSlug} {r.templateName && " · " + r.templateName}
                </small>
              </span>
              <time>{new Date(r.createdAt).toLocaleString()}</time>
              <span>{r.latencyMs} ms</span>
            </summary>
            <div className="wa-detail">
              <CallButton row={r} />
              <div>
                <strong>{r.applicationId === app.applicationId ? app.name : r.applicationSlug}</strong> ·{" "}
                {assignments.find((a) => a.providerConnectionId === r.providerConnectionId)?.connectionName ??
                  r.providerConnectionId ??
                  "Connection unresolved"}
              </div>
              <code>
                {r.method} {r.routePath}
              </code>
              <p>
                {r.upstreamStatus
                  ? `WATI returned HTTP ${r.upstreamStatus}`
                  : r.httpStatus === 429
                    ? "Blocked before forwarding"
                    : "No upstream status"}{" "}
                {r.errorCode && " · " + r.errorCode}
              </p>
              {(r.deliveryFailedDetail || r.failureReason || r.lastWebhookEvent) && (
                <p>
                  {r.deliveryFailedDetail ?? r.failureReason ?? ""}
                  {r.lastWebhookEvent ? ` (${r.lastWebhookEvent})` : ""}
                </p>
              )}
              {(r.watiMessageId || r.watiLocalMessageId) && (
                <div className="wa-row">
                  <code>{r.watiMessageId ?? r.watiLocalMessageId}</code>
                  <Clip label="Copy WATI ID" value={(r.watiMessageId ?? r.watiLocalMessageId)!} />
                </div>
              )}
              <div className="wa-row">
                <code>{r.requestId}</code>
                <Clip label="Copy request ID" value={r.requestId} />
              </div>
              <div className="wa-row">
                <code>{r.correlationId}</code>
                <Clip label="Copy correlation ID" value={r.correlationId} />
              </div>
            </div>
          </details>
        );
      })}
      {data && (
        <Pager
          page={cursors.length + 1}
          more={data.length > 20}
          change={(n) =>
            setCursors(n > cursors.length + 1 ? [...cursors, data[19].id] : cursors.slice(0, -1))
          }
        />
      )}
      <p className="wa-foot">
        Authenticated gateway calls from {all ? "all applications" : app.name} across all connections,
        updated with live WATI webhook delivery outcomes.
      </p>
    </>
  );
}
