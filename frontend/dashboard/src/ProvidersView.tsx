import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ArrowLeft, ChevronRight, CircleAlert, RefreshCw, Search, Settings } from "lucide-react";
import { changeView, SharedElement } from "./viewTransition";
import type { AuthSession, OrganizationMembership } from "./auth";
import type { AuditTrackFn } from "./auditTracker";
import {
  listOrganizationServices,
  listServiceApplications,
  type ControlFailure,
  type OrgServiceSummary,
  type ServiceApplicationUsageItem,
} from "./controlPlane";
import { RateLimitModal, formatRateLimitSummary } from "./RateLimitModal";
import { CallAnalytics } from "./WatiAnalyticsViews";
import { WatiApplicationWorkspace } from "./WatiAppsView";
import { Clip, origin } from "./WatiControls";
import { isAllowedProviderSlug } from "./providers";
import type { ProviderAppItem } from "./watiAnalytics";

function toProviderAppItem(
  organizationId: string,
  service: OrgServiceSummary,
  app: ServiceApplicationUsageItem,
): ProviderAppItem {
  return {
    applicationId: app.applicationId,
    organizationId,
    name: app.applicationName,
    slug: app.applicationSlug,
    status: app.applicationStatus,
    providerSlug: service.slug,
    providerConnectionId: app.providerConnectionId ?? "",
    connectionName: app.connectionName ?? service.connectionName ?? "Service connection",
    connectionStatus: app.connectionStatus ?? service.connectionStatus ?? "disabled",
    gatewayPathPrefix: app.gatewayPathPrefix,
    hasPasswordKey: app.hasPasswordKey,
    lastUsedAt: app.lastUsedAt,
    totalCalls: app.totalCalls,
    successCalls: app.successCalls,
    failedCalls: app.failedCalls,
    createdAt: app.createdAt,
  };
}

function AppStatus({ app }: { app: ServiceApplicationUsageItem }) {
  return (
    <span className={`pill ${app.applicationStatus === "active" ? "good" : "bad"}`}>
      {app.applicationStatus}
    </span>
  );
}

function AppLimit({ app }: { app: ServiceApplicationUsageItem }) {
  return app.rateLimit ? (
    <span className="cp-rate-pill">{formatRateLimitSummary(app.rateLimit)}</span>
  ) : (
    <span className="cp-muted">Unlimited</span>
  );
}

export function ProvidersView({
  session,
  activeOrg,
  active = true,
  onSessionInvalid,
  onTrack,
  onServiceThemeChange,
}: {
  session: AuthSession;
  activeOrg: OrganizationMembership;
  active?: boolean;
  onSessionInvalid: () => void;
  onTrack?: AuditTrackFn;
  onServiceThemeChange?: (serviceSlug: string) => void;
}) {
  const [services, setServices] = useState<OrgServiceSummary[]>([]);
  const [selectedServiceId, setSelectedServiceId] = useState<string | null>(null);
  const [appUsages, setAppUsages] = useState<ServiceApplicationUsageItem[]>([]);
  const [openedAppId, setOpenedAppId] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [loading, setLoading] = useState(true);
  const [appsLoading, setAppsLoading] = useState(false);
  const [failure, setFailure] = useState<ControlFailure | null>(null);
  const [editingAppUsage, setEditingAppUsage] = useState<ServiceApplicationUsageItem | null>(null);

  const canManagePolicies = activeOrg.permissions.includes("policies:manage");
  const canReadApps = activeOrg.permissions.includes("applications:read");
  const canViewUsage = activeOrg.permissions.includes("usage:read");

  const handleFailure = useCallback(
    (res: ControlFailure) => {
      if (res.code === "UNAUTHENTICATED") {
        onSessionInvalid();
        return;
      }
      setFailure(res);
    },
    [onSessionInvalid],
  );

  const loadServices = useCallback(async (silent = false) => {
    if (!silent) {
      setLoading(true);
      setFailure(null);
    }
    const res = await listOrganizationServices(activeOrg.organizationId);
    if (!silent) setLoading(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    const allowed = res.data.filter((s) => isAllowedProviderSlug(s.slug));
    setServices(allowed);
    setSelectedServiceId((prev) =>
      prev && allowed.some((s) => s.id === prev) ? prev : (allowed[0]?.id ?? null),
    );
  }, [activeOrg.organizationId, handleFailure]);

  const loadServiceApplications = useCallback(
    async (serviceId: string | null, silent = false) => {
      if (!serviceId || !canReadApps) {
        setAppUsages([]);
        return;
      }
      if (!silent) setAppsLoading(true);
      const res = await listServiceApplications(activeOrg.organizationId, serviceId);
      if (!silent) setAppsLoading(false);
      if (!res.ok) {
        if (!silent) setAppUsages([]);
        handleFailure(res);
        return;
      }
      setAppUsages(res.data);
    },
    [activeOrg.organizationId, canReadApps, handleFailure],
  );

  const wasActiveRef = useRef(active);
  useEffect(() => {
    const wasActive = wasActiveRef.current;
    wasActiveRef.current = active;
    if (active && !wasActive) {
      void loadServices(true);
      if (selectedServiceId) {
        void loadServiceApplications(selectedServiceId, true);
      }
    }
  }, [active, loadServices, loadServiceApplications, selectedServiceId]);

  useLayoutEffect(() => {
    setEditingAppUsage(null);
    setOpenedAppId(null);
    void loadServices();
  }, [loadServices]);

  useLayoutEffect(() => {
    setEditingAppUsage(null);
    setOpenedAppId(null);
    void loadServiceApplications(selectedServiceId);
  }, [selectedServiceId, loadServiceApplications]);

  const selectedService = services.find((s) => s.id === selectedServiceId) ?? null;
  useEffect(() => {
    if (active) {
      onServiceThemeChange?.(selectedService?.slug ?? "");
    }
  }, [active, selectedService?.slug, onServiceThemeChange]);
  const openedApp =
    openedAppId !== null
      ? (appUsages.find((item) => item.applicationId === openedAppId) ?? null)
      : null;

  const needle = search.trim().toLowerCase();
  // Keep all services in the left list in their own order.
  const filteredServices = needle
    ? services.filter(
        (svc) =>
          svc.displayName.toLowerCase().includes(needle) ||
          svc.slug.toLowerCase().includes(needle) ||
          svc.category.toLowerCase().includes(needle),
      )
    : services;

  const heading = useRef<HTMLHeadingElement>(null);
  const returnTo = useRef<{ row: string; y: number } | null>(null);

  // On small screens the table and title can be more than a viewport apart.
  // Position the destination before the browser measures the shared elements.
  useLayoutEffect(() => {
    const origin = returnTo.current;
    if (!origin) return;
    if (openedAppId) {
      heading.current?.focus({ preventScroll: true });
      if (heading.current && heading.current.getBoundingClientRect().top < 0) {
        heading.current.scrollIntoView({ block: "start", behavior: "instant" });
      }
    } else {
      window.scrollTo({ top: origin.y, behavior: "instant" });
      document.getElementById(origin.row)?.focus({ preventScroll: true });
      returnTo.current = null;
    }
  }, [openedAppId]);

  function openApplicationWorkspace(app: ServiceApplicationUsageItem) {
    if (!selectedService) return;
    returnTo.current = { row: `open-app-${app.id}`, y: window.scrollY };
    changeView("drill", () => setOpenedAppId(app.applicationId));
    onTrack?.({
      eventType: "app_open",
      menu: "services",
      serviceSlug: selectedService.slug,
      applicationId: app.applicationId,
      actionLabel: `Opened ${app.applicationName} on ${selectedService.displayName}`,
    });
  }

  return (
    <div className="cp-section">
      <div className="intro cp-intro">
        <div>
          {openedApp && selectedService ? (
            <h1 ref={heading} tabIndex={-1} className="service-workspace-title">
              <SharedElement name={`app-title-${openedApp.id}`} when="drill" motion="shared-label app-title">
                <span>{openedApp.applicationName}</span>
              </SharedElement>
              {" · "}
              <SharedElement name={`service-${selectedService.id}`} when="drill">
                <span>{selectedService.displayName}</span>
              </SharedElement>
            </h1>
          ) : (
            <h1>Services</h1>
          )}
          <p className="cp-lead">
            {openedApp && selectedService
              ? `Service endpoints, usage analytics, and limits for ${openedApp.applicationName} on ${selectedService.displayName}.`
              : `Inspect available gateway services, connected status, and per-application call analytics for ${activeOrg.organizationName}.`}
          </p>
        </div>
        <div className="cp-actions">
          {openedApp && selectedService && (
            <button
              type="button"
              className="cp-secondary"
              onClick={() => {
                onTrack?.({
                  eventType: "action_click",
                  menu: "services",
                  serviceSlug: selectedService.slug,
                  applicationId: openedApp.applicationId,
                  actionLabel: `Back to ${selectedService.displayName}`,
                });
                changeView("drill", () => setOpenedAppId(null));
              }}
            >
              <ArrowLeft size={15} aria-hidden />
              Back to {selectedService.displayName}
            </button>
          )}
          <button
            type="button"
            className="cp-secondary"
            onClick={() => {
              onTrack?.({
                eventType: "action_click",
                menu: "services",
                serviceSlug: selectedService?.slug,
                applicationId: openedApp?.applicationId,
                actionLabel: "Refresh services",
              });
              void loadServices();
              if (selectedServiceId) void loadServiceApplications(selectedServiceId);
            }}
            disabled={loading || appsLoading}
          >
            <RefreshCw size={15} aria-hidden />
            Refresh
          </button>
        </div>
      </div>

      {failure && (
        <div className="auth-alert cp-alert" role="alert">
          <CircleAlert size={16} aria-hidden />
          <div>
            <p>{failure.message}</p>
            {failure.requestId && <small className="auth-request-id">Request ID: {failure.requestId}</small>}
          </div>
        </div>
      )}

      {openedApp && selectedService ? (
        <div className="cp-service-workspace">
          <div className="cp-panel cp-service-workspace-head">
            <div className="cp-app-header">
              <div>
                <div className="cp-app-title">
                  <h2>{openedApp.applicationName}</h2>
                  <AppStatus app={openedApp} />
                  <span className="pill">{selectedService.displayName}</span>
                  <span
                    className={`pill ${
                      (openedApp.connectionStatus ?? selectedService.connectionStatus) === "active"
                        ? "good"
                        : ""
                    }`}
                  >
                    {openedApp.connectionName ?? selectedService.connectionName ?? "Not configured"}
                  </span>
                </div>
                <p className="cp-muted">
                  Endpoint base: <code>{origin + openedApp.gatewayPathPrefix}</code> ·{" "}
                  {openedApp.totalCalls.toLocaleString()} total · {openedApp.successCalls.toLocaleString()} success ·{" "}
                  {openedApp.failedCalls.toLocaleString()} failed
                </p>
              </div>
              <div className="cp-rate-cell">
                <AppLimit app={openedApp} />
                <button
                  type="button"
                  className="cp-secondary"
                  disabled={!canManagePolicies}
                  onClick={() => {
                    onTrack?.({
                      eventType: "action_click",
                      menu: "services",
                      serviceSlug: selectedService.slug,
                      applicationId: openedApp.applicationId,
                      actionLabel: `Open rate limit for ${openedApp.applicationName}`,
                    });
                    setEditingAppUsage(openedApp);
                  }}
                >
                  <Settings size={15} aria-hidden />
                  Rate limit
                </button>
              </div>
            </div>
          </div>

          {selectedService.slug === "wati" && openedApp.providerConnectionId ? (
            <WatiApplicationWorkspace
              key={`${openedApp.applicationId}-${openedApp.providerConnectionId}`}
              context={{
                app: toProviderAppItem(activeOrg.organizationId, selectedService, openedApp),
                org: activeOrg.organizationId,
                csrf: session.csrfToken,
                permissions: activeOrg.permissions,
                expire: onSessionInvalid,
                updateTotals: () => void loadServiceApplications(selectedServiceId),
              }}
              assignments={[toProviderAppItem(activeOrg.organizationId, selectedService, openedApp)]}
              onTrack={onTrack}
            />
          ) : (
            <div className="cp-panel">
              <div className="cp-app-header" style={{ paddingBottom: "14px" }}>
                <div>
                  <h3>Gateway Route</h3>
                  <p className="cp-muted">Send requests with your application Bearer password.</p>
                </div>
                <div className="wa">
                  <Clip label="Copy base URL" value={origin + openedApp.gatewayPathPrefix} />
                </div>
              </div>
              {selectedService.slug === "wati" && !openedApp.providerConnectionId && (
                <p className="cp-muted" style={{ marginBottom: "12px" }}>
                  This WATI service does not have an active upstream connection configured yet.
                </p>
              )}
              {canViewUsage ? (
                <div className="wa wa-embedded">
                  <CallAnalytics
                    org={activeOrg.organizationId}
                    expire={onSessionInvalid}
                    application={{
                      applicationId: openedApp.applicationId,
                      name: openedApp.applicationName,
                    }}
                  />
                </div>
              ) : (
                <p className="cp-empty">Analytics permission is required to view call charts.</p>
              )}
            </div>
          )}
        </div>
      ) : (
        <div className="cp-grid">
          <aside className="cp-panel" aria-label="Services">
            <div className="cp-panel-header">
              <h2>Services</h2>
              <span>{services.length} total</span>
            </div>

            <div className="cp-search-wrap">
              <Search size={15} className="cp-search-icon" aria-hidden />
              <input
                type="search"
                className="cp-search-input"
                aria-label="Search services"
                placeholder="Search services..."
                value={search}
                onChange={(e) => setSearch(e.target.value)}
              />
            </div>

            <div className="cp-list" style={{ marginTop: "12px" }}>
              {filteredServices.map((svc) => (
                <button
                  key={svc.id}
                  type="button"
                  className={`cp-list-item ${svc.id === selectedServiceId ? "selected" : ""}`}
                  aria-pressed={svc.id === selectedServiceId}
                  onClick={() => {
                    if (svc.id !== selectedServiceId) {
                      setAppsLoading(canReadApps);
                      setSelectedServiceId(svc.id);
                    }
                    onTrack?.({
                      eventType: "service_open",
                      menu: "services",
                      serviceSlug: svc.slug,
                      actionLabel: `Selected ${svc.displayName}`,
                    });
                  }}
                >
                  <div>
                    <strong>{svc.displayName}</strong>
                    <small>
                      {svc.category.toUpperCase()} · {svc.applicationCount} app(s) ·{" "}
                      {svc.totalCalls.toLocaleString()} call(s)
                    </small>
                  </div>
                  <span
                    className={`pill ${svc.connectionStatus === "active" ? "good" : ""}`}
                    style={svc.connectionStatus === "active" ? undefined : { color: "var(--muted)" }}
                  >
                    {svc.connectionStatus === "active" ? "Connected" : "Not configured"}
                  </span>
                </button>
              ))}
              {!loading && !filteredServices.length && (
                <p className="cp-empty">
                  {needle
                    ? `No services matching "${search.trim()}".`
                    : "No services available."}
                </p>
              )}
            </div>
          </aside>

          <section className="cp-panel" aria-label="Service details and application usage">
            {!selectedService ? (
              <p className="cp-empty">Select a service on the left to view applications using it.</p>
            ) : (
              <>
                <div className="cp-app-header">
                  <div>
                    <div className="cp-app-title">
                      <SharedElement name={`service-${selectedService.id}`} when={["pick", "drill"]}>
                        <h2>{selectedService.displayName}</h2>
                      </SharedElement>
                      <span className="pill">{selectedService.category}</span>
                      <span
                        className={`pill ${selectedService.connectionStatus === "active" ? "good" : ""}`}
                        style={
                          selectedService.connectionStatus === "active"
                            ? undefined
                            : { color: "var(--warn)" }
                        }
                      >
                        {selectedService.connectionName ?? "Not configured"}
                      </span>
                    </div>
                    <p className="cp-muted">
                      Route: <code>/{selectedService.slug}/&lt;app&gt;/api/</code>
                      {selectedService.defaultBaseUrl ? (
                        <>
                          {" "}
                          · Upstream: <code>{selectedService.defaultBaseUrl}</code>
                        </>
                      ) : null}
                    </p>
                  </div>
                </div>

                <div className="cp-subblock">
                  <div className="cp-panel-header">
                    <div>
                      <h3>Applications using {selectedService.displayName}</h3>
                      <span className="cp-muted">
                        Click an application to open its {selectedService.displayName} screen, or adjust rate limits.
                      </span>
                    </div>
                    <span>{appUsages.length} application(s)</span>
                  </div>

                  {appsLoading ? (
                    <p className="cp-muted">Loading application usage...</p>
                  ) : appUsages.length > 0 ? (
                    <div className="cp-services-table-wrap">
                      <table className="cp-services-table">
                        <thead>
                          <tr>
                            <th>Application Name</th>
                            <th className="num">Total API Calls</th>
                            <th className="num">Success</th>
                            <th className="num">Failed</th>
                            <th className="num">Rate Limit</th>
                          </tr>
                        </thead>
                        <tbody>
                          {appUsages.map((app) => (
                            <tr
                              key={app.id}
                              className="cp-row-clickable"
                              onClick={() => openApplicationWorkspace(app)}
                            >
                              <td>
                                <button
                                  type="button"
                                  id={`open-app-${app.id}`}
                                  className="cp-app-open-btn"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    openApplicationWorkspace(app);
                                  }}
                                >
                                  <div className="cp-service-cell">
                                    <div className="cp-service-name-row">
                                      <SharedElement name={`app-title-${app.id}`} when="drill" motion="shared-label app-title">
                                        <strong>{app.applicationName}</strong>
                                      </SharedElement>
                                      <AppStatus app={app} />
                                      <ChevronRight size={14} className="cp-row-chevron" aria-hidden />
                                    </div>
                                    <code>{app.gatewayPathPrefix}</code>
                                  </div>
                                </button>
                              </td>
                              <td className="num cp-num">{app.totalCalls.toLocaleString()}</td>
                              <td className="num cp-num ok">{app.successCalls.toLocaleString()}</td>
                              <td className={`num cp-num ${app.failedCalls > 0 ? "bad" : ""}`}>
                                {app.failedCalls.toLocaleString()}
                              </td>
                              <td className="num" onClick={(e) => e.stopPropagation()}>
                                <div className="cp-rate-cell">
                                  <AppLimit app={app} />
                                  <button
                                    type="button"
                                    className="cp-icon-btn"
                                    aria-label={`Edit rate limit for ${app.applicationName}`}
                                    title={
                                      canManagePolicies
                                        ? `Configure rate limit for ${app.applicationName}`
                                        : "Requires owner, admin, or super admin policy permissions"
                                    }
                                    disabled={!canManagePolicies}
                                    onClick={() => {
                                      onTrack?.({
                                        eventType: "action_click",
                                        menu: "services",
                                        serviceSlug: selectedService.slug,
                                        applicationId: app.applicationId,
                                        actionLabel: `Open rate limit modal for ${app.applicationName}`,
                                      });
                                      setEditingAppUsage(app);
                                    }}
                                  >
                                    <Settings size={15} aria-hidden />
                                  </button>
                                </div>
                              </td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  ) : (
                    <p className="cp-empty">
                      No applications are using {selectedService.displayName} yet. Select this service inside an
                      application on Applications.
                    </p>
                  )}
                </div>
              </>
            )}
          </section>
        </div>
      )}

      {editingAppUsage && (
        <RateLimitModal
          title={`Rate Limit · ${editingAppUsage.applicationName}`}
          subtitleLabel={editingAppUsage.providerName}
          routePrefix={editingAppUsage.gatewayPathPrefix}
          serviceAssignmentId={editingAppUsage.id}
          initialLimit={editingAppUsage.rateLimit}
          organizationId={activeOrg.organizationId}
          csrfToken={session.csrfToken}
          canManagePolicies={canManagePolicies}
          onSaved={() => {
            onTrack?.({
              eventType: "action_click",
              menu: "services",
              serviceSlug: selectedService?.slug,
              applicationId: editingAppUsage.applicationId,
              actionLabel: `Saved rate limit for ${editingAppUsage.applicationName}`,
            });
            void loadServiceApplications(selectedServiceId);
          }}
          onClose={() => setEditingAppUsage(null)}
          onFailure={handleFailure}
        />
      )}
    </div>
  );
}
