import { useLiveRefresh } from "./LiveSync";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { ArrowLeft, ChartSpline, ChevronRight, History, Search, Send, Table2, Webhook } from "lucide-react";
import { changeView, SharedElement } from "./viewTransition";
import { ProviderMark } from "./CallButton";
import { Sparkline } from "./CallCharts";
import {
  providerNames,
  SERVICE_LINE_META,
  SERVICE_SERIES_ORDER,
  type ProviderSlug,
  type ServiceSeriesKey,
} from "./providers";
import { fillSeries, preset, successRate, sumCalls } from "./analyticsTime";
import {
  fetchApplicationTraffic,
  prefetchAnalyticsRequests,
  prefetchAnalyticsSummary,
  type ApplicationTraffic as AppTraffic,
  type TimeRange,
  type WatiChannelFilter,
} from "./watiAnalytics";
import { CallAnalytics } from "./WatiAnalyticsViews";
import { LoadError } from "./AnalyticsBreakdown";
import { useResource } from "./WatiControls";

type Props = {
  org: string;
  expire: () => void;
  checkedAt?: number;
  active?: boolean;
  onServiceThemeChange?: (serviceSlug: string) => void;
};

type TrafficPeriod = "today" | "yesterday" | "week" | "day";

type Detail = {
  app: AppTraffic;
  range: TimeRange;
  period: TrafficPeriod;
  providerSlug?: string;
  watiSent?: boolean;
  watiWebhook?: boolean;
};

const RAIL_SERVICES: readonly { slug: ProviderSlug; colorVar: string }[] = [
  { slug: "wati", colorVar: "var(--svc-wati-sent)" },
  { slug: "gemini", colorVar: "var(--svc-gemini)" },
  { slug: "groq", colorVar: "var(--svc-groq)" },
  { slug: "openrouter", colorVar: "var(--svc-openrouter)" },
  { slug: "sarvam", colorVar: "var(--svc-sarvam)" },
];

type DetailSection = "trend" | "breakdown" | "calls";

const detailSections = [
  { id: "trend", label: "Trends", Icon: ChartSpline },
  { id: "breakdown", label: "API breakdown", Icon: Table2 },
  { id: "calls", label: "Recent calls", Icon: History },
] as const;

function AppName({ app }: { app: AppTraffic }) {
  return (
    <SharedElement name={`traffic-identity-${app.applicationId}`} when="traffic" motion="shared-identity">
      <span className="traffic-identity">
        <span className="traffic-initials" aria-hidden>
          {app.name.slice(0, 2).toUpperCase()}
        </span>
        <span>
          <strong>{app.name}</strong>
          <small>{app.slug}</small>
        </span>
      </span>
    </SharedElement>
  );
}

function AppDetailPage({
  detail,
  org,
  expire,
  active = true,
  onServiceThemeChange,
  back,
}: Props & { detail: Detail; back: () => void }) {
  const [section, setSection] = useState<DetailSection>("trend");
  useEffect(()=>{
    if(!active)return;
    const restore=(e:Event)=>{const s=(e as CustomEvent).detail.section;if(s)setSection(s)};
    window.addEventListener("apiman-filter",restore);
    return ()=>window.removeEventListener("apiman-filter",restore);
  },[active]);
  const railRef = useRef<HTMLElement>(null);
  const gliderRef = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    const host = railRef.current;
    const indicator = gliderRef.current;
    if (!host || !indicator) return;
    const measure = () => {
      const active = host.querySelector<HTMLButtonElement>("button.active");
      if (!active) {
        indicator.style.opacity = "0";
        return;
      }
      indicator.style.width = `${active.offsetWidth}px`;
      indicator.style.height = `${active.offsetHeight}px`;
      indicator.style.transform = `translate3d(${active.offsetLeft}px, ${active.offsetTop}px, 0)`;
      indicator.style.opacity = "1";
    };
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, [section]);
  useEffect(() => {
    const el = gliderRef.current;
    if (!el) return;
    el.classList.remove("is-drop");
    void el.offsetWidth;
    el.classList.add("is-drop");
  }, [section]);
  return (
    <section className="traffic traffic-page traffic-detail" aria-label={detail.app.name + " analytics"}>
      <div className="traffic-heading traffic-detail-head">
        <div className="traffic-detail-title">
          <button
            type="button"
            className="traffic-icon"
            aria-label="Back to application traffic"
            title="Back to overview"
            onClick={back}
          >
            <ArrowLeft size={19} aria-hidden />
          </button>
          <AppName app={detail.app} />
        </div>
      </div>
      <div className="traffic-detail-layout">
        <div className="traffic-detail-body">
          <SharedElement
            name={`traffic-box-${detail.app.applicationId}`}
            when="traffic"
            motion="shared-box"
          >
            <div className="traffic-panel">
              <CallAnalytics
                org={org}
                expire={expire}
                active={active}
                onServiceThemeChange={onServiceThemeChange}
                application={detail.app}
                initial={detail}
                initialProvider={detail.providerSlug}
                initialWatiSent={detail.watiSent}
                initialWatiWebhook={detail.watiWebhook}
                shared
                section={section}
              />
            </div>
          </SharedElement>
        </div>
        <nav className="workspace-nav traffic-rail" ref={railRef} aria-label="Application analytics sections">
          <span className="workspace-nav-glider" ref={gliderRef} aria-hidden />
          {detailSections.map(({ id, label, Icon }) => (
            <button
              key={id}
              type="button"
              className={section === id ? "active" : ""}
              aria-label={label}
              title={label}
              aria-pressed={section === id}
              onClick={() => setSection(id)}
            >
              <Icon size={18} aria-hidden />
            </button>
          ))}
        </nav>
      </div>
    </section>
  );
}

export function ApplicationTraffic({
  org,
  expire,
  checkedAt,
  active = true,
  onServiceThemeChange,
}: Props) {
  const [period, setPeriod] = useState<TrafficPeriod>("today");
  const [search, setSearch] = useState("");
  const [serviceFilter, setServiceFilter] = useState<ProviderSlug | "">("");
  const [watiSent, setWatiSent] = useState(true);
  const [watiWebhook, setWatiWebhook] = useState(true);
  const [selected, setSelected] = useState<Detail>();
  const activeWatiChannel: WatiChannelFilter | undefined =
    serviceFilter === "wati"
      ? watiSent && watiWebhook
        ? "sent_webhook"
        : watiSent
          ? "sent"
          : watiWebhook
            ? "webhook"
            : "all"
      : undefined;
  const activeSeriesKeys: ServiceSeriesKey[] | undefined = useMemo(() => {
    if (!serviceFilter) return undefined;
    if (serviceFilter === "wati") {
      if (watiSent && watiWebhook) return ["wati_sent", "wati_webhook", "wati_events"];
      if (watiSent) return ["wati_sent"];
      if (watiWebhook) return ["wati_webhook", "wati_events"];
      return [];
    }
    return [serviceFilter];
  }, [serviceFilter, watiSent, watiWebhook]);
  const visibleLegendKeys = activeSeriesKeys ?? SERVICE_SERIES_ORDER;
  useEffect(() => {
    if (active && !selected) {
      onServiceThemeChange?.(serviceFilter);
    }
  }, [active, selected, serviceFilter, onServiceThemeChange]);
  const returnScroll = useRef<number | null>(null);
  const load = useCallback(async () => {
    // Each completed health check refreshes traffic. Use the current time when
    // returning to Overview, even if automatic health checks are paused.
    const range = preset(period);
    const result = await fetchApplicationTraffic(org, range);
    return result.ok ? { ok: true as const, data: { items: result.data, range, period } } : result;
  }, [org, checkedAt, period]);
  const { data, loading, error, reload } = useResource(load, expire, true);
  useEffect(()=>{
    if(!active)return;
    if(!selected)window.dispatchEvent(new CustomEvent("apiman-overview",{detail:period}));
    function restore(e:Event){
      const {report,overviewPeriod}=(e as CustomEvent).detail;
      if(!report){setSelected(undefined);setPeriod(overviewPeriod??"today");return}
      const app=data?.items.find(a=>a.applicationId===report.applicationId);
      if(app)setSelected({
        app,
        range:report.range,
        period,
        providerSlug:report.providerSlug,
        watiSent:report.watiSent,
        watiWebhook:report.watiWebhook,
      });
    }
    window.addEventListener("apiman-restore-overview",restore);
    return ()=>window.removeEventListener("apiman-restore-overview",restore);
  },[active,selected,period,data]);
  useLiveRefresh(org, active, reload);
  const wasActive = useRef(active);
  useEffect(() => {
    if (active && !wasActive.current) reload();
    wasActive.current = active;
  }, [active, reload]);
  // Warm only the row being opened, not every application on each event.
  function warm(applicationId: string) {
    if (!data || period !== data.period) return;
    const filters = {
      applicationId,
      providerSlug: serviceFilter || undefined,
      watiChannel: activeWatiChannel,
      range: data.range,
    };
    prefetchAnalyticsSummary(org, filters);
    prefetchAnalyticsRequests(org, { ...filters, outcome: "all", limit: 21 });
  }
  function selectService(slug: ProviderSlug) {
    if (serviceFilter === slug) {
      setServiceFilter("");
      return;
    }
    setServiceFilter(slug);
    if (slug === "wati") {
      setWatiSent(true);
      setWatiWebhook(true);
    }
  }
  useLayoutEffect(() => {
    if (selected) {
      if (returnScroll.current === null) returnScroll.current = window.scrollY;
      window.scrollTo({ top: 0, behavior: "instant" });
    } else if (returnScroll.current !== null) {
      window.scrollTo({ top: returnScroll.current, behavior: "instant" });
      returnScroll.current = null;
    }
  }, [selected]);

  if (selected) {
    return (
      <AppDetailPage
        org={org}
        expire={expire}
        checkedAt={checkedAt}
        active={active}
        onServiceThemeChange={onServiceThemeChange}
        detail={selected}
        back={() => changeView("traffic", () => setSelected(undefined))}
      />
    );
  }

  const rows = data?.items.filter((a) =>
    (a.name + " " + a.slug).toLowerCase().includes(search.trim().toLowerCase()),
  );
  return (
    <section className="traffic traffic-overview" aria-labelledby="application-traffic-title">
      <div className="traffic-heading">
        <h2 id="application-traffic-title">
          Application traffic {data && <small>{data.items.length}</small>}
        </h2>
        <div className="traffic-actions">
          {((data?.items.length ?? 0) > 5 || search) && (
            <label className="traffic-search">
              <Search size={15} aria-hidden />
              <input
                type="search"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                aria-label="Find an application"
                placeholder="Find an application"
              />
            </label>
          )}
          <div className="traffic-switch">
            <button aria-pressed={period === "today"} onClick={() => setPeriod("today")}>
              Today
            </button>
            <button aria-pressed={period === "yesterday"} onClick={() => setPeriod("yesterday")}>
              Yesterday
            </button>
            <button aria-pressed={period === "week"} onClick={() => setPeriod("week")}>
              7 days
            </button>
            <button aria-pressed={period === "day"} onClick={() => setPeriod("day")}>
              30 days
            </button>
          </div>
        </div>
      </div>
      <div className="traffic-overview-layout">
        <div className="traffic-detail-body">
          <div className="traffic-panel" aria-busy={loading || (data && period !== data.period)}>
            {error && <LoadError error={error} retry={reload} />}
            {(loading || (data && period !== data.period)) && (
              <p className="traffic-message" role="status">
                Loading daily calls…
              </p>
            )}
            {data &&
              period === data.period &&
              (!rows?.length ? (
                <p className="traffic-message">
                  {data.items.length
                    ? "No applications match your search."
                    : "Create an application to track its gateway calls here."}
                </p>
              ) : (
                <>
                  <div className="traffic-service-bar" aria-label="Service line colors">
                    {visibleLegendKeys.length > 0 ? (
                      visibleLegendKeys.map((key) => {
                        const spec = SERVICE_LINE_META[key];
                        return (
                          <span key={spec.key} className="traffic-service-chip">
                            <i style={{ background: spec.cssVar }} aria-hidden />
                            {spec.label}
                          </span>
                        );
                      })
                    ) : (
                      <span className="traffic-service-chip">
                        WATI · Turn on Send or Webhook icons to display traffic
                      </span>
                    )}
                  </div>
                  <div className="traffic-row traffic-columns" aria-hidden>
                    <span>Application</span>
                    <SharedElement name="traffic-label-daily" when="traffic" motion="shared-label">
                      <span>Daily calls</span>
                    </SharedElement>
                    <SharedElement name="traffic-label-total" when="traffic" motion="shared-label">
                      <span>Total calls</span>
                    </SharedElement>
                    <SharedElement name="traffic-label-success" when="traffic" motion="shared-label">
                      <span>Succeeded</span>
                    </SharedElement>
                    <SharedElement name="traffic-label-failed" when="traffic" motion="shared-label">
                      <span>Failed</span>
                    </SharedElement>
                    <SharedElement name="traffic-label-rate" when="traffic" motion="shared-label">
                      <span>Success rate</span>
                    </SharedElement>
                  </div>
                  <div className="traffic-apps">
                    {rows.map((app) => {
                      const activePoints = activeSeriesKeys
                        ? app.serviceSeries.filter((pt) =>
                            activeSeriesKeys.includes(pt.seriesKey as ServiceSeriesKey),
                          )
                        : app.serviceSeries;
                      // Exclude incoming webhook callbacks (wati_events) from API call totals,
                      // matching the Overview table definition while still plotting their line.
                      const callPoints = activePoints.filter((pt) => pt.seriesKey !== "wati_events");
                      const totals = activeSeriesKeys
                        ? callPoints.reduce(
                            (acc, pt) => ({
                              totalCalls: acc.totalCalls + pt.totalCalls,
                              successCalls: acc.successCalls + pt.successCalls,
                              failedCalls: acc.failedCalls + pt.failedCalls,
                            }),
                            { totalCalls: 0, successCalls: 0, failedCalls: 0 },
                          )
                        : sumCalls(app.series);
                      const hasPlot =
                        totals.totalCalls > 0 || activePoints.some((s) => s.totalCalls > 0);
                      return (
                        <SharedElement
                          key={app.applicationId}
                          name={`traffic-box-${app.applicationId}`}
                          when="traffic"
                          motion="shared-box"
                        >
                        <button
                          className="traffic-row"
                          onMouseEnter={() => warm(app.applicationId)}
                          onFocus={() => warm(app.applicationId)}
                          aria-label={`${app.name}, ${totals.totalCalls} calls, ${totals.successCalls} succeeded, ${totals.failedCalls} failed. Open analytics`}
                          onClick={() =>
                            changeView("traffic", () =>
                              setSelected({
                                app,
                                range: data.range,
                                period,
                                providerSlug: serviceFilter || undefined,
                                watiSent,
                                watiWebhook,
                              }),
                            )
                          }
                        >
                          <AppName app={app} />
                          {hasPlot ? (
                            <SharedElement
                              name={`traffic-graph-${app.applicationId}`}
                              when="traffic"
                              motion="shared-graph"
                            >
                              <Sparkline
                                interval={data.range.interval}
                                series={fillSeries(app.series, data.range)}
                                serviceSeries={app.serviceSeries}
                                seriesKeys={activeSeriesKeys}
                              />
                            </SharedElement>
                          ) : (
                            <span className="traffic-idle">No calls</span>
                          )}
                          <span>
                            <small>Total calls</small>
                            <SharedElement
                              name={`traffic-total-${app.applicationId}`}
                              when="traffic"
                              motion="shared-count"
                            >
                              <b>{totals.totalCalls.toLocaleString()}</b>
                            </SharedElement>
                          </span>
                          <span className="traffic-green">
                            <small>Succeeded</small>
                            <SharedElement
                              name={`traffic-success-${app.applicationId}`}
                              when="traffic"
                              motion="shared-count"
                            >
                              <span className="traffic-count-value">{totals.successCalls.toLocaleString()}</span>
                            </SharedElement>
                          </span>
                          <span className={totals.failedCalls ? "traffic-red" : ""}>
                            <small>Failed</small>
                            <SharedElement
                              name={`traffic-failed-${app.applicationId}`}
                              when="traffic"
                              motion="shared-count"
                            >
                              <span className="traffic-count-value">{totals.failedCalls.toLocaleString()}</span>
                            </SharedElement>
                          </span>
                          <span>
                            <small>Success rate</small>
                            <SharedElement
                              name={`traffic-rate-${app.applicationId}`}
                              when="traffic"
                              motion="shared-count"
                            >
                              <span className="traffic-count-value">{successRate(totals)}</span>
                            </SharedElement>
                          </span>
                          <ChevronRight size={17} aria-hidden />
                        </button>
                        </SharedElement>
                      );
                    })}
                  </div>
                </>
              ))}
          </div>
        </div>
        <aside className="traffic-service-rail" aria-label="Filter applications by service">
          {serviceFilter === "wati" && (
            <div className="traffic-wati-rail-toggles" role="group" aria-label="WATI traffic channels">
              <button
                type="button"
                className="traffic-wati-rail-btn"
                style={{ "--rail-color": "var(--svc-wati-sent)" } as CSSProperties}
                aria-label="WATI Send messages"
                aria-pressed={watiSent}
                title={watiSent ? "Send active — click to hide" : "Send inactive — click to show"}
                onClick={() => setWatiSent((v) => !v)}
              >
                <Send size={15} aria-hidden />
              </button>
              <button
                type="button"
                className="traffic-wati-rail-btn"
                style={{ "--rail-color": "var(--svc-wati-webhook)" } as CSSProperties}
                aria-label="WATI Webhooks"
                aria-pressed={watiWebhook}
                title={watiWebhook ? "Webhook active — click to hide" : "Webhook inactive — click to show"}
                onClick={() => setWatiWebhook((v) => !v)}
              >
                <Webhook size={15} aria-hidden />
              </button>
              <span className="traffic-service-rail-sep" aria-hidden />
            </div>
          )}
          <div className="traffic-service-rail-list" role="group" aria-label="Services">
            {RAIL_SERVICES.map(({ slug, colorVar }) => {
              const activeSvc = serviceFilter === slug;
              const label = providerNames[slug] ?? slug;
              return (
                <button
                  key={slug}
                  type="button"
                  className={"traffic-service-rail-btn" + (activeSvc ? " active" : "")}
                  style={{ "--rail-color": colorVar } as CSSProperties}
                  aria-label={label}
                  aria-pressed={activeSvc}
                  title={activeSvc ? `${label} (click to show all services)` : `Filter by ${label}`}
                  onClick={() => selectService(slug)}
                >
                  <ProviderMark slug={slug} />
                </button>
              );
            })}
          </div>
        </aside>
      </div>
    </section>
  );
}
