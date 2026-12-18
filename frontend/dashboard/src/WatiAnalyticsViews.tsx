import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { RefreshCw, X } from "lucide-react";
import type { OrganizationMembership } from "./auth";
import { listApplications, type ApplicationSummary } from "./controlPlane";
import { CallChart } from "./CallCharts";
import { SharedElement } from "./viewTransition";
import {
  Breakdown,
  LoadError,
  ProviderBreakdown,
  RecentCalls,
  type Operation,
} from "./AnalyticsBreakdown";
import { providerNames as providers } from "./providers";
import {
  customRange,
  describeRange,
  fillSeries,
  localMinute,
  preset,
  successRate,
  timezone,
  type Period,
} from "./analyticsTime";
import { useResource } from "./WatiControls";
import {
  analyticsSummaryKey,
  fetchAnalyticsSummary,
  invalidateAnalyticsSummary,
  type AnalyticsSummary,
  type TimeRange,
} from "./watiAnalytics";
import "./analytics.css";

type WindowSelection = { period: Period | "custom"; range: TimeRange };
const periods = [
  ["day", "Daily"],
  ["month", "Monthly"],
  ["year", "Yearly"],
] as const;

function RangePicker({
  selection,
  select,
}: {
  selection: WindowSelection;
  select: (selection: WindowSelection) => void;
}) {
  const { period, range } = selection;
  const [error, setError] = useState("");
  const [draft, setDraft] = useState(() => ({
    from: localMinute(new Date(range.from)),
    to: localMinute(new Date(Date.parse(range.to) - 1)),
  }));
  useEffect(() => {
    setDraft({
      from: localMinute(new Date(range.from)),
      to: localMinute(new Date(Date.parse(range.to) - 1)),
    });
    setError("");
  }, [range.from, range.to]);
  function choose(next: Period) {
    setError("");
    select({ period: next, range: preset(next) });
  }
  function changeField(field: "from" | "to", value: string) {
    const next = { ...draft, [field]: value };
    setDraft(next);
    if (next.from.length !== 16 || next.to.length !== 16) {
      setError("");
      return;
    }
    const result = customRange(next.from, next.to);
    if (typeof result === "string") {
      setError(result);
      return;
    }
    setError("");
    select({ period: "custom", range: result });
  }
  return (
    <div className="traffic-range-inline">
      <div className="traffic-switch" role="group" aria-label="Chart interval">
        {periods.map(([key, name]) => (
          <button
            key={key}
            aria-pressed={period === key || (period === "week" && key === "day")}
            onClick={() => choose(key)}
          >
            {name}
          </button>
        ))}
      </div>
      <label>
        From
        <input
          type="datetime-local"
          name="from"
          aria-label="From date and time"
          value={draft.from}
          onChange={(e) => changeField("from", e.target.value)}
        />
      </label>
      <label>
        To
        <input
          type="datetime-local"
          name="to"
          aria-label="To date and time"
          value={draft.to}
          onChange={(e) => changeField("to", e.target.value)}
        />
      </label>
      {error && <span role="alert">{error}</span>}
    </div>
  );
}

function CountValue({
  appId,
  kind,
  children,
}: {
  appId?: string;
  kind: "total" | "success" | "failed" | "rate";
  children: ReactNode;
}) {
  if (!appId) return <>{children}</>;
  return (
    <SharedElement name={`traffic-${kind}-${appId}`} when="traffic" motion="shared-count">
      <span className="traffic-count-value">{children}</span>
    </SharedElement>
  );
}

function TotalLabel({ appId, kind, children }: { appId?: string; kind: string; children: ReactNode }) {
  if (!appId) return <>{children}</>;
  return (
    <SharedElement name={`traffic-label-${kind}`} when="traffic" motion="shared-label">
      <span>{children}</span>
    </SharedElement>
  );
}

function Totals({ totals, appId }: { totals: AnalyticsSummary["totals"]; appId?: string }) {
  return (
    <dl className="traffic-totals">
      <div>
        <dt>
          <TotalLabel appId={appId} kind="total">Total calls</TotalLabel>
        </dt>
        <dd>
          <CountValue appId={appId} kind="total">
            {totals.totalCalls.toLocaleString()}
          </CountValue>
        </dd>
      </div>
      <div>
        <dt>
          <TotalLabel appId={appId} kind="success">Succeeded</TotalLabel>
        </dt>
        <dd className="traffic-green">
          <CountValue appId={appId} kind="success">
            {totals.successCalls.toLocaleString()}
          </CountValue>
        </dd>
      </div>
      <div>
        <dt>
          <TotalLabel appId={appId} kind="failed">Failed</TotalLabel>
        </dt>
        <dd className="traffic-red">
          <CountValue appId={appId} kind="failed">
            {totals.failedCalls.toLocaleString()}
          </CountValue>
        </dd>
      </div>
      <div>
        <dt>
          <TotalLabel appId={appId} kind="rate">Success rate</TotalLabel>
        </dt>
        <dd>
          <CountValue appId={appId} kind="rate">
            {successRate(totals)}
          </CountValue>
        </dd>
      </div>
      <div>
        <dt>Avg latency</dt>
        <dd>
          {totals.totalCalls ? (
            <>
              {totals.avgLatencyMs.toLocaleString()} <small>ms</small>
            </>
          ) : (
            "—"
          )}
        </dd>
      </div>
    </dl>
  );
}

type Props = {
  org: string;
  expire: () => void;
  application?: { applicationId: string; name: string };
  initial?: WindowSelection;
  watiCatalog?: Operation[];
  apps?: ApplicationSummary[];
  shared?: boolean;
  section?: "trend" | "breakdown" | "calls";
  active?: boolean;
};

export function CallAnalytics({
  org,
  expire,
  application,
  initial,
  watiCatalog,
  apps,
  shared,
  section,
  active = true,
}: Props) {
  const wati = !!watiCatalog;
  const [app, setApp] = useState(application?.applicationId ?? "");
  const [provider, setProvider] = useState(wati ? "wati" : "");
  const [operation, setOperation] = useState<Operation>();
  const [selection, select] = useState<WindowSelection>(
    () => initial ?? { period: "day", range: preset("day") },
  );
  const { range, period } = selection;
  const top = useRef<HTMLDivElement>(null);
  const filters = useMemo(
    () => ({
      applicationId: app || undefined,
      providerSlug: operation ? "wati" : provider || undefined,
      operation: operation?.id,
      range,
    }),
    [app, provider, operation, range],
  );
  const load = useCallback(() => fetchAnalyticsSummary(org, filters), [org, filters]);
  const summaryKey = analyticsSummaryKey(org, filters);
  const { data, loading, error, reload } = useResource(load, expire, false, summaryKey);
  const sharedAppId = shared ? application?.applicationId : undefined;
  function showTrend() {
    top.current?.scrollIntoView({ block: "start" });
    top.current?.focus({ preventScroll: true });
  }
  const refresh = useCallback(() => {
    invalidateAnalyticsSummary(org, filters);
    if (period === "custom") reload();
    else select({ period, range: preset(period) });
  }, [org, filters, period, reload]);
  const wasActive = useRef(active);
  useEffect(() => {
    if (active && !wasActive.current) refresh();
    wasActive.current = active;
  }, [active, refresh]);
  return (
    <div className="traffic traffic-report" ref={top} tabIndex={-1} aria-busy={loading}>
      <div className="traffic-toolbar">
        <RangePicker selection={selection} select={select} />
        <div className="traffic-actions">
          {apps && (
            <select value={app} aria-label="Filter application" onChange={(e) => setApp(e.target.value)}>
              <option value="">All applications</option>
              {apps.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name}
                </option>
              ))}
            </select>
          )}
          {wati && application && (
            <select value={app} aria-label="WATI analytics source" onChange={(e) => setApp(e.target.value)}>
              <option value={application.applicationId}>{application.name}</option>
              <option value="">All applications</option>
            </select>
          )}
          {!wati && (
            <select
              value={filters.providerSlug ?? ""}
              aria-label="Filter provider"
              onChange={(e) => {
                setProvider(e.target.value);
                setOperation(undefined);
              }}
            >
              <option value="">All providers</option>
              {Object.entries(providers).map(([slug, name]) => (
                <option key={slug} value={slug}>
                  {name}
                </option>
              ))}
              {provider && !Object.hasOwn(providers, provider) && (
                <option value={provider}>{provider}</option>
              )}
            </select>
          )}
          {watiCatalog && (
            <select
              value={operation?.id ?? ""}
              aria-label="Filter analytics by API"
              onChange={(e) => setOperation(watiCatalog.find((op) => op.id === e.target.value))}
            >
              <option value="">All WATI APIs</option>
              {watiCatalog.map((op) => (
                <option key={op.id} value={op.id}>
                  {op.name}
                </option>
              ))}
            </select>
          )}
          <button
            className="traffic-icon"
            onClick={refresh}
            disabled={loading}
            title="Refresh analytics"
            aria-label="Refresh analytics"
          >
            <RefreshCw size={15} aria-hidden />
          </button>
        </div>
      </div>
      <div className="traffic-context">
        <span>
          Showing {describeRange(range, period === "custom")} · {timezone}
        </span>
        {operation && (
          <button onClick={() => setOperation(undefined)} aria-label={"Clear " + operation.name + " filter"}>
            {operation.name}
            <X size={13} />
          </button>
        )}
      </div>
      {error && <LoadError error={error} retry={reload} />}
      {loading && (
        <p className="traffic-message" role="status">
          Loading analytics…
        </p>
      )}
      {data && (section ? (
        <div className="traffic-switch-pane" key={section}>
          {section === "trend" && (
            <div className="traffic-split-main">
              <Totals totals={data.totals} appId={sharedAppId} />
              {sharedAppId ? (
                <SharedElement
                  name={`traffic-graph-${sharedAppId}`}
                  when="traffic"
                  motion="shared-graph"
                >
                  <div className="traffic-graph">
                    <CallChart
                      series={fillSeries(data.series, range)}
                      interval={range.interval}
                      shared
                    />
                  </div>
                </SharedElement>
              ) : (
                <CallChart series={fillSeries(data.series, range)} interval={range.interval} />
              )}
              {!filters.providerSlug && (
                <ProviderBreakdown
                  data={data}
                  choose={(slug) => {
                    setProvider(slug);
                    showTrend();
                  }}
                />
              )}
            </div>
          )}
          {section === "breakdown" &&
            (data.totals.totalCalls > 0 ? (
              <Breakdown
                data={data}
                singleApp={!!app}
                choose={(op) => {
                  setOperation(op);
                  showTrend();
                }}
              />
            ) : (
              <p className="traffic-message">No calls in this period.</p>
            ))}
          {section === "calls" && (
            <>
              {data.totals.totalCalls > 0 ? (
                <RecentCalls org={org} expire={expire} filters={filters} />
              ) : (
                <p className="traffic-message">No calls in this period.</p>
              )}
              <p className="traffic-note">
                Recorded gateway calls across all connections.{" "}
                {(!filters.providerSlug || filters.providerSlug === "wati") &&
                  "WATI batches count once. Success doesn’t confirm delivery. Dashboard template actions appear in Audit."}
              </p>
            </>
          )}
        </div>
      ) : (
        <>
          <div className="traffic-split">
            <div className="traffic-split-main">
              <Totals totals={data.totals} appId={sharedAppId} />
              {sharedAppId ? (
                <SharedElement
                  name={`traffic-graph-${sharedAppId}`}
                  when="traffic"
                  motion="shared-graph"
                >
                  <div className="traffic-graph">
                    <CallChart
                      series={fillSeries(data.series, range)}
                      interval={range.interval}
                      shared
                    />
                  </div>
                </SharedElement>
              ) : (
                <CallChart series={fillSeries(data.series, range)} interval={range.interval} />
              )}
              {!filters.providerSlug && (
                <ProviderBreakdown
                  data={data}
                  choose={(slug) => {
                    setProvider(slug);
                    showTrend();
                  }}
                />
              )}
            </div>
            {data.totals.totalCalls > 0 && (
              <div className="traffic-split-side">
                <Breakdown
                  data={data}
                  singleApp={!!app}
                  choose={(op) => {
                    setOperation(op);
                    showTrend();
                  }}
                />
              </div>
            )}
          </div>
          {data.totals.totalCalls > 0 && <RecentCalls org={org} expire={expire} filters={filters} />}
          <p className="traffic-note">
            Recorded gateway calls across all connections.{" "}
            {(!filters.providerSlug || filters.providerSlug === "wati") &&
              "WATI batches count once. Success doesn’t confirm delivery. Dashboard template actions appear in Audit."}
          </p>
        </>
      ))}
    </div>
  );
}

export function AnalyticsView({
  activeOrg,
  active = true,
  onSessionInvalid,
}: {
  activeOrg: OrganizationMembership;
  active?: boolean;
  onSessionInvalid: () => void;
}) {
  const org = activeOrg.organizationId;
  const getApps = useCallback(() => listApplications(org), [org]);
  const apps = useResource(getApps, onSessionInvalid, true);
  const wasActive = useRef(active);
  useEffect(() => {
    if (active && !wasActive.current) apps.reload();
    wasActive.current = active;
  }, [active, apps.reload]);
  return (
    <section className="traffic traffic-page" aria-label="Gateway analytics">
      <div className="intro">
        <h1>Call analytics</h1>
      </div>
      {apps.error && <LoadError error={apps.error} retry={apps.reload} />}
      <div className="traffic-panel">
        <CallAnalytics org={org} expire={onSessionInvalid} apps={apps.data ?? []} active={active} />
      </div>
    </section>
  );
}
