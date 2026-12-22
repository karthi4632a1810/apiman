import { useLiveRefresh } from "./LiveSync";
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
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
  WatiWebhookFeed,
  type Operation,
} from "./AnalyticsBreakdown";
import { getSeriesKeysForProvider, providerNames as providers, type ServiceSeriesKey } from "./providers";
import {
  bucketWindow,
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
  type WatiChannelFilter,
  type WatiDeliverySummary,
} from "./watiAnalytics";
import "./analytics.css";

type WindowSelection = { period: Period | "custom"; range: TimeRange };
const periods = [
  ["today","Today"],["yesterday","Yesterday"],["week","7 days"],["lastMonth","Last month"],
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
            key={key} data-period={key}
            aria-pressed={period === key}
            onClick={() => choose(key)}
          >
            {name}
          </button>
        ))}
      </div>
      <div className="traffic-dates">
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
      </div>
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

function ReportTotals({data,webhooks,appId}: {data:AnalyticsSummary;webhooks:boolean;appId?:string}) {
  if(!webhooks) return <Totals totals={data.totals} appId={appId}/>;
  const {webhookEvents,eventStatuses}=data.watiDelivery;
  return <>
    <dl className="traffic-totals">
      {[["Incoming events",webhookEvents],["Delivered",eventStatuses.delivered],["Read",eventStatuses.read],
        ["Failed",eventStatuses.failed],["Webhook API calls",data.totals.totalCalls]].map(([label,n])=>
        <div key={label}><dt>{label}</dt><dd>{(n??0).toLocaleString()}</dd></div>)}
    </dl>
    <p className="traffic-note">APIMAN receives shared delivery events. The sender’s application tracks message delivery. Webhook API calls count requests to manage webhooks.</p>
  </>;
}

function WatiDeliveryStrip({ delivery }: { delivery: WatiDeliverySummary }) {
  return (
    <div className="traffic-wati-strip" role="group" aria-label="WATI live delivery status">
      <span className="traffic-status-chip">
        <span>Queued</span>
        <b>{delivery.queued.toLocaleString()}</b>
      </span>
      <span className="traffic-status-chip" data-tone="sent">
        <span>Sent</span>
        <b>{delivery.sent.toLocaleString()}</b>
      </span>
      <span className="traffic-status-chip" data-tone="delivered">
        <span>Delivered</span>
        <b>{delivery.delivered.toLocaleString()}</b>
      </span>
      <span className="traffic-status-chip" data-tone="read">
        <span>Read</span>
        <b>{delivery.read.toLocaleString()}</b>
      </span>
      <span className="traffic-status-chip" data-tone="replied">
        <span>Replied</span>
        <b>{delivery.replied.toLocaleString()}</b>
      </span>
      <span className="traffic-status-chip" data-tone="failed">
        <span>Failed</span>
        <b>{delivery.failed.toLocaleString()}</b>
      </span>
      <span className="traffic-status-chip" data-tone="delivered">
        <span>Webhook events</span>
        <b>{delivery.webhookEvents.toLocaleString()}</b>
      </span>
    </div>
  );
}

type Props = {
  org: string;
  expire: () => void;
  application?: { applicationId: string; name: string };
  initial?: WindowSelection;
  initialProvider?: string;
  initialWatiSent?: boolean;
  initialWatiWebhook?: boolean;
  watiCatalog?: Operation[];
  apps?: ApplicationSummary[];
  shared?: boolean;
  section?: "trend" | "breakdown" | "calls";
  active?: boolean;
  onServiceThemeChange?: (serviceSlug: string) => void;
};

export function CallAnalytics({
  org,
  expire,
  application,
  initial,
  initialProvider,
  initialWatiSent = true,
  initialWatiWebhook = true,
  watiCatalog,
  apps,
  shared,
  section,
  active = true,
  onServiceThemeChange,
}: Props) {
  const wati = !!watiCatalog;
  const [app, setApp] = useState(application?.applicationId ?? "");
  const [provider, setProvider] = useState(wati ? "wati" : (initialProvider ?? ""));
  const [operation, setOperation] = useState<Operation>();
  const [watiSent, setWatiSent] = useState(initialWatiSent);
  const [watiWebhook, setWatiWebhook] = useState(initialWatiWebhook);
  const [selection, select] = useState<WindowSelection>(
    () => initial ?? { period: "today", range: preset("today") },
  );
  const { range, period } = selection;
  function drill(bucket:string) {
    select({period:"custom", range:bucketWindow(range,bucket)});
  }
  const top = useRef<HTMLDivElement>(null);
  const effectiveProvider = operation ? "wati" : provider || undefined;
  const isWati = effectiveProvider === "wati";
  const watiChannel: WatiChannelFilter | undefined =
    isWati && !operation
      ? watiSent && watiWebhook
        ? "sent_webhook"
        : watiSent
          ? "sent"
          : watiWebhook
            ? "webhook"
            : "all"
      : undefined;
  const seriesKeys: ServiceSeriesKey[] | undefined = useMemo(() => {
    if (!effectiveProvider) return undefined;
    if (effectiveProvider === "wati") {
      if (operation) return ["wati_sent"];
      if (watiSent && watiWebhook) return ["wati_sent", "wati_webhook", "wati_events"];
      if (watiSent) return ["wati_sent"];
      if (watiWebhook) return ["wati_webhook", "wati_events"];
      return ["wati_sent", "wati_webhook", "wati_events"];
    }
    return getSeriesKeysForProvider(effectiveProvider);
  }, [effectiveProvider, operation, watiSent, watiWebhook]);

  const filters = useMemo(
    () => ({
      applicationId: app || undefined,
      providerSlug: effectiveProvider,
      operation: operation?.id,
      watiChannel,
      range,
    }),
    [app, effectiveProvider, operation, watiChannel, range],
  );
  useEffect(() => {
    if (active) {
      onServiceThemeChange?.(effectiveProvider ?? "");
    }
  }, [active, effectiveProvider, onServiceThemeChange]);
  const load = useCallback(() => fetchAnalyticsSummary(org, filters), [org, filters]);
  const summaryKey = analyticsSummaryKey(org, filters);
  // Only retain rows while moving the end of the same time preset.
  const viewKey = JSON.stringify([org, app, effectiveProvider, operation?.id, watiChannel, period, period === "custom" && range]);
  const { data, loading, error, reload } = useResource(load, expire, true, summaryKey, viewKey);
  useLiveRefresh(org, active, () => {
    if (top.current?.closest("[hidden]")) return;
    select(prev => ({period: prev.period, range: prev.period === "custom" ? {...prev.range} : preset(prev.period)}));
  });
  const sharedAppId = shared ? application?.applicationId : undefined;
  function showTrend() {
    top.current?.scrollIntoView({ block: "start" });
    top.current?.focus({ preventScroll: true });
  }
  function selectProvider(slug: string) {
    setProvider(slug);
    setOperation(undefined);
    if (slug === "wati") {
      setWatiSent(true);
      setWatiWebhook(true);
    }
  }
  const [statusFilter,setStatusFilter]=useState("");
  const [initialOutcome,setInitialOutcome]=useState<"all"|"success"|"failed">("all");
  useEffect(()=>{
    if(!active) return;
    function apply(event:Event){
      if(!top.current || top.current.closest("[hidden]"))return;
      const d=(event as CustomEvent).detail;
      if(d.applicationId!==undefined) setApp(d.applicationId??"");
      if(d.providerSlug!==undefined) selectProvider(d.providerSlug??"");
      setOperation(d.operationInfo);
      if(typeof d.watiSent==="boolean") setWatiSent(d.watiSent);
      else if(d.watiChannel) setWatiSent(d.watiChannel!=="webhook" && d.watiChannel!=="all");
      if(typeof d.watiWebhook==="boolean") setWatiWebhook(d.watiWebhook);
      else if(d.watiChannel) setWatiWebhook(d.watiChannel!=="sent" && d.watiChannel!=="all");
      if(d.statusFilter!==undefined || d.eventStatus!==undefined) {
        setStatusFilter(d.statusFilter ?? d.eventStatus ?? "");
      }
      if(d.outcome!==undefined) setInitialOutcome(d.outcome);
      if(d.period && d.range) select({period:d.period,range:d.range});
    }
    const snapshot={...filters,period,operationInfo:operation,outcome:initialOutcome,
      statusFilter,section,appName:app?(application?.name??apps?.find(a=>a.id===app)?.name):undefined};
    function inspect(event:Event){
      if(top.current && !top.current.closest("[hidden]"))(event as CustomEvent).detail.read(snapshot);
    }
    if(top.current && !top.current.closest("[hidden]"))window.dispatchEvent(new CustomEvent("apiman-view",{detail:snapshot}));
    window.addEventListener("apiman-inspect",inspect);
    window.addEventListener("apiman-filter",apply);
    return ()=>{
      window.removeEventListener("apiman-filter",apply);
      window.removeEventListener("apiman-inspect",inspect);
    };
  },[active,apps,filters,period,operation,initialOutcome,statusFilter,app,shared,section,application?.name]);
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
          <div className="traffic-actions-row">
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
                onChange={(e) => selectProvider(e.target.value)}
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
                <option value="">
                  {watiChannel === "sent_webhook" ? "SENT + WEBHOOK (Default)" : "All WATI APIs"}
                </option>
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
          {isWati && !operation && (
            <div className="traffic-wati-checks" role="group" aria-label="WATI traffic focus">
              <label
                className="traffic-wati-check"
                data-checked={watiSent}
                style={{ "--check-color": "var(--svc-wati-sent)" } as CSSProperties}
                title="Outgoing WATI messages"
              >
                <input
                  type="checkbox"
                  aria-label="Message sends" checked={watiSent}
                  onChange={(e) => setWatiSent(e.target.checked)}
                />
                <i className="traffic-wati-dot" aria-hidden />
                <span>SENT</span>
              </label>
              <label
                className="traffic-wati-check"
                data-checked={watiWebhook}
                style={{ "--check-color": "var(--svc-wati-webhook)" } as CSSProperties}
                title="Track /api/ext/v3/webhooks & incoming WATI webhook events"
              >
                <input
                  type="checkbox"
                  aria-label="Webhook activity" checked={watiWebhook}
                  onChange={(e) => setWatiWebhook(e.target.checked)}
                />
                <i className="traffic-wati-dot" aria-hidden />
                <span>WEBHOOK</span>
              </label>
            </div>
          )}
        </div>
      </div>
      <div className="traffic-context">
        <span>
          Showing {describeRange(range, period === "custom")} · {timezone}
          {isWati && !operation && watiChannel !== "all" && (
            <>
              {" · Focus: "}
              {watiChannel === "sent_webhook"
                ? "Message sends and webhook activity"
                : watiChannel === "sent"
                  ? "Message sends"
                  : "Incoming events and webhook API calls"}
            </>
          )}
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
              <ReportTotals data={data} webhooks={watiChannel==="webhook"} appId={sharedAppId} />
              {isWati && watiChannel!=="webhook" && <WatiDeliveryStrip delivery={data.watiDelivery} />}
              {sharedAppId ? (
                <SharedElement
                  name={`traffic-graph-${sharedAppId}`}
                  when="traffic"
                  motion="shared-graph"
                >
                  <div className="traffic-graph">
                    <CallChart drill={drill}
                      series={fillSeries(data.series, range)}
                      serviceSeries={data.serviceSeries}
                      seriesKeys={seriesKeys}
                      interval={range.interval}
                      shared
                    />
                  </div>
                </SharedElement>
              ) : (
                <CallChart drill={drill}
                  series={fillSeries(data.series, range)}
                  serviceSeries={data.serviceSeries}
                  seriesKeys={seriesKeys}
                  interval={range.interval}
                />
              )}
              {!filters.providerSlug && (
                <ProviderBreakdown
                  data={data}
                  choose={(slug) => {
                    selectProvider(slug);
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
                <RecentCalls onOutcome={setInitialOutcome} initialOutcome={initialOutcome} key={viewKey+initialOutcome} org={org} expire={expire} filters={filters} />
              ) : (
                <p className="traffic-message">No calls in this period.</p>
              )}
              {isWati && !operation && watiWebhook && <WatiWebhookFeed key={viewKey} statusFilter={statusFilter} setStatusFilter={setStatusFilter} org={org} expire={expire} filters={filters} />}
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
              <ReportTotals data={data} webhooks={watiChannel==="webhook"} appId={sharedAppId} />
              {isWati && watiChannel!=="webhook" && <WatiDeliveryStrip delivery={data.watiDelivery} />}
              {sharedAppId ? (
                <SharedElement
                  name={`traffic-graph-${sharedAppId}`}
                  when="traffic"
                  motion="shared-graph"
                >
                  <div className="traffic-graph">
                    <CallChart drill={drill}
                      series={fillSeries(data.series, range)}
                      serviceSeries={data.serviceSeries}
                      seriesKeys={seriesKeys}
                      interval={range.interval}
                      shared
                    />
                  </div>
                </SharedElement>
              ) : (
                <CallChart drill={drill}
                  series={fillSeries(data.series, range)}
                  serviceSeries={data.serviceSeries}
                  seriesKeys={seriesKeys}
                  interval={range.interval}
                />
              )}
              {!filters.providerSlug && (
                <ProviderBreakdown
                  data={data}
                  choose={(slug) => {
                    selectProvider(slug);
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
          {data.totals.totalCalls > 0 && <RecentCalls onOutcome={setInitialOutcome} initialOutcome={initialOutcome} key={viewKey+initialOutcome} org={org} expire={expire} filters={filters} />}
          {isWati && !operation && watiWebhook && <WatiWebhookFeed key={viewKey} statusFilter={statusFilter} setStatusFilter={setStatusFilter} org={org} expire={expire} filters={filters} />}
          <p className="traffic-note">
            Recorded gateway calls across all connections.{" "}
            {(!filters.providerSlug || filters.providerSlug === "wati") &&
              "WATI sends update automatically from /webhook events."}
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
  onServiceThemeChange,
}: {
  activeOrg: OrganizationMembership;
  active?: boolean;
  onSessionInvalid: () => void;
  onServiceThemeChange?: (serviceSlug: string) => void;
}) {
  const org = activeOrg.organizationId;
  const getApps = useCallback(() => listApplications(org), [org]);
  const apps = useResource(getApps, onSessionInvalid, true);
  useLiveRefresh(org, active, apps.reload, true);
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
        <CallAnalytics
          org={org}
          expire={onSessionInvalid}
          apps={apps.data ?? []}
          active={active}
          onServiceThemeChange={onServiceThemeChange}
        />
      </div>
    </section>
  );
}
