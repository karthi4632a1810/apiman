import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ChevronDown, ChevronRight, ChevronUp, Settings } from "lucide-react";
import type { AuditTrackFn } from "./auditTracker";
import {
  listApplicationServices,
  setApplicationServices,
  type ApplicationServiceItem,
  type ApplicationSummary,
  type ControlFailure,
} from "./controlPlane";
import { isAllowedProviderSlug, type ProviderCatalogItem, type ProviderConnectionSummary } from "./providers";
import { SharedElement } from "./viewTransition";
import { RateLimitModal, formatRateLimitSummary } from "./RateLimitModal";

export function AppServicesSection({
  organizationId,
  csrfToken,
  application,
  providers,
  connections,
  canManageApps,
  canManagePolicies,
  onServicesChanged,
  onOpenService,
  onFailure,
  onTrack,
  active = true,
}: {
  organizationId: string;
  csrfToken: string;
  application: ApplicationSummary;
  providers: ProviderCatalogItem[];
  connections: ProviderConnectionSummary[];
  canManageApps: boolean;
  canManagePolicies: boolean;
  onServicesChanged: () => Promise<void> | void;
  onOpenService?: (service: ApplicationServiceItem) => void;
  onFailure: (failure: ControlFailure) => void;
  onTrack?: AuditTrackFn;
  active?: boolean;
}) {
  const [services, setServices] = useState<ApplicationServiceItem[]>([]);
  const [optimisticIds, setOptimisticIds] = useState<string[] | null>(null);
  const [loading, setLoading] = useState(true);
  const [savingServices, setSavingServices] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);

  const desiredIdsRef = useRef<string[] | null>(null);
  const flushingRef = useRef(false);

  const [editingService, setEditingService] = useState<ApplicationServiceItem | null>(null);

  const loadServices = useCallback(async (silent = false) => {
    if (!silent) setLoading(true);
    const res = await listApplicationServices(organizationId, application.id);
    if (res.ok) {
      setServices(res.data.filter((s) => isAllowedProviderSlug(s.providerSlug)));
    } else if (!silent) {
      setServices([]);
      onFailure(res);
    }
    if (!silent) setLoading(false);
  }, [organizationId, application.id, onFailure]);

  const wasActiveRef = useRef(active);
  useEffect(() => {
    const wasActive = wasActiveRef.current;
    wasActiveRef.current = active;
    if (active && !wasActive) {
      void loadServices(true);
    }
  }, [active, loadServices]);

  useLayoutEffect(() => {
    setPickerOpen(false);
    setEditingService(null);
    setOptimisticIds(null);
    desiredIdsRef.current = null;
    void loadServices();
  }, [loadServices]);

  const activeProviders = providers.filter((p) => p.status === "active" && isAllowedProviderSlug(p.slug));
  const currentIds = optimisticIds ?? services.map((s) => s.providerId);
  const selectedIds = new Set(currentIds);

  async function applySelection(nextProviderIds: string[]) {
    if (!canManageApps) return;
    const targetAppId = application.id;
    setOptimisticIds(nextProviderIds);
    desiredIdsRef.current = nextProviderIds;
    if (flushingRef.current) return;

    flushingRef.current = true;
    setSavingServices(true);
    try {
      while (desiredIdsRef.current !== null) {
        const batch = desiredIdsRef.current;
        desiredIdsRef.current = null;
        const res = await setApplicationServices(
          organizationId,
          targetAppId,
          batch,
          csrfToken,
        );
        if (!res.ok) {
          onFailure(res);
          desiredIdsRef.current = null;
          setOptimisticIds(null);
          return;
        }
        if (desiredIdsRef.current === null) {
          setServices(res.data);
          setOptimisticIds(null);
          await onServicesChanged();
        }
      }
    } finally {
      flushingRef.current = false;
      setSavingServices(false);
    }
  }

  function handleToggleProvider(providerId: string) {
    const provider = providers.find((p) => p.id === providerId);
    const enabledNext = !selectedIds.has(providerId);
    const base = optimisticIds ?? services.map((s) => s.providerId);
    const nextIds = enabledNext
      ? [...base, providerId]
      : base.filter((id) => id !== providerId);
    onTrack?.({
      eventType: "action_click",
      menu: "applications",
      serviceSlug: provider?.slug,
      applicationId: application.id,
      actionLabel: `${enabledNext ? "Enabled" : "Disabled"} ${provider?.displayName ?? "service"} for ${application.name}`,
    });
    void applySelection(nextIds);
  }

  return (
    <div className="cp-subblock">
      <div className="cp-panel-header">
        <div>
          <h3>Services &amp; Rate Limits</h3>
          <span className="cp-muted">
            Select multiple services for {application.name} or leave none selected
          </span>
        </div>
        <span>{services.length ? `${services.length} selected` : "Nothing selected"}</span>
      </div>

      <div className="cp-multiselect">
        <button
          type="button"
          className="cp-multiselect-trigger"
          aria-expanded={pickerOpen}
          aria-label="Select application services"
          disabled={!canManageApps && !activeProviders.length}
          onClick={() => setPickerOpen((open) => !open)}
        >
          <span className="cp-chip-list">
            {services.length ? (
              services.map((svc) => (
                <span key={svc.providerId} className="cp-chip">
                  {svc.providerName}
                </span>
              ))
            ) : (
              <span className="cp-muted">
                Nothing selected — choose services (WATI, Sarvam AI, OpenRouter, Google Gemini...)
              </span>
            )}
          </span>
          {pickerOpen ? <ChevronUp size={16} aria-hidden /> : <ChevronDown size={16} aria-hidden />}
        </button>

        {pickerOpen && (
          <div className="cp-multiselect-menu" role="group" aria-label="Available services">
            <div className="cp-multiselect-bar">
              <span>{savingServices ? "Saving services..." : `${services.length} of ${activeProviders.length} selected`}</span>
              {canManageApps && (
                <div className="cp-multiselect-actions">
                  <button
                    type="button"
                    className="cp-link"
                    disabled={savingServices || activeProviders.length === 0}
                    onClick={() => void applySelection(activeProviders.map((p) => p.id))}
                  >
                    Select all
                  </button>
                  <button
                    type="button"
                    className="cp-link"
                    disabled={savingServices || services.length === 0}
                    onClick={() => void applySelection([])}
                  >
                    Clear selection
                  </button>
                </div>
              )}
            </div>

            {activeProviders.map((provider) => {
              const checked = selectedIds.has(provider.id);
              const activeConn = connections.find(
                (c) => c.providerSlug === provider.slug && c.status === "active",
              );
              return (
                <label key={provider.id} className="cp-service-option">
                  <span className="cp-service-option-main">
                    <input
                      type="checkbox"
                      checked={checked}
                      disabled={!canManageApps}
                      onChange={() => handleToggleProvider(provider.id)}
                    />
                    <strong>{provider.displayName}</strong>
                  </span>
                  <span className="pill" style={{ color: activeConn ? "var(--good)" : "var(--muted)" }}>
                    {activeConn ? activeConn.name : "Not configured"}
                  </span>
                </label>
              );
            })}
            {!activeProviders.length && (
              <p className="cp-muted">No active services available in catalog.</p>
            )}
          </div>
        )}
      </div>

      {loading ? (
        <p className="cp-muted">Loading application services...</p>
      ) : services.length > 0 ? (
        <div className="cp-services-table-wrap">
          <table className="cp-services-table">
            <thead>
              <tr>
                <th>Service Name</th>
                <th className="num">Total API Calls</th>
                <th className="num">Success</th>
                <th className="num">Failed</th>
                <th className="num">Rate Limit</th>
              </tr>
            </thead>
            <tbody>
              {services.map((svc) => (
                <tr
                  key={svc.id}
                  className={onOpenService ? "cp-row-clickable" : undefined}
                  onClick={() => onOpenService?.(svc)}
                >
                  <td>
                    {onOpenService ? (
                      <button
                        type="button"
                        id={`open-service-${svc.id}`}
                        className="cp-app-open-btn"
                        onClick={(e) => {
                          e.stopPropagation();
                          onOpenService(svc);
                        }}
                      >
                        <div className="cp-service-cell">
                          <div className="cp-service-name-row">
                            <SharedElement name={`app-service-title-${svc.id}`} when="drill">
                              <strong>{svc.providerName}</strong>
                            </SharedElement>
                            <span
                              className="pill"
                              style={{
                                color:
                                  svc.connectionStatus === "active"
                                    ? "var(--good)"
                                    : "var(--warn)",
                              }}
                            >
                              {svc.connectionName ?? "Not configured"}
                            </span>
                            <ChevronRight size={14} className="cp-row-chevron" aria-hidden />
                          </div>
                          <code>{svc.gatewayPathPrefix}</code>
                        </div>
                      </button>
                    ) : (
                      <div className="cp-service-cell">
                        <div className="cp-service-name-row">
                          <strong>{svc.providerName}</strong>
                          <span
                            className="pill"
                            style={{
                              color:
                                svc.connectionStatus === "active"
                                  ? "var(--good)"
                                  : "var(--warn)",
                            }}
                          >
                            {svc.connectionName ?? "Not configured"}
                          </span>
                        </div>
                        <code>{svc.gatewayPathPrefix}</code>
                      </div>
                    )}
                  </td>
                  <td className="num cp-num">{svc.totalCalls.toLocaleString()}</td>
                  <td className="num cp-num ok">{svc.successCalls.toLocaleString()}</td>
                  <td className={`num cp-num ${svc.failedCalls > 0 ? "bad" : ""}`}>
                    {svc.failedCalls.toLocaleString()}
                  </td>
                  <td className="num" onClick={(e) => e.stopPropagation()}>
                    <div className="cp-rate-cell">
                      {svc.rateLimit ? (
                        <span className="cp-rate-pill">{formatRateLimitSummary(svc.rateLimit)}</span>
                      ) : (
                        <span className="cp-muted">Unlimited</span>
                      )}
                      <button
                        type="button"
                        className="cp-icon-btn"
                        aria-label={`Edit rate limit for ${svc.providerName}`}
                        title={
                          canManagePolicies
                            ? `Configure rate limit for ${svc.providerName}`
                            : "Requires owner, admin, or super admin policy permissions"
                        }
                        disabled={!canManagePolicies}
                        onClick={() => {
                          onTrack?.({
                            eventType: "action_click",
                            menu: "applications",
                            serviceSlug: svc.providerSlug,
                            applicationId: application.id,
                            actionLabel: `Open rate limit modal for ${svc.providerName}`,
                          });
                          setEditingService(svc);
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
          No services selected for {application.name}. Choose services above to view API call totals and set rate limits.
        </p>
      )}

      {editingService && (
        <RateLimitModal
          title={`Rate Limit · ${editingService.providerName}`}
          subtitleLabel={application.name}
          routePrefix={editingService.gatewayPathPrefix}
          serviceAssignmentId={editingService.id}
          initialLimit={editingService.rateLimit}
          organizationId={organizationId}
          csrfToken={csrfToken}
          canManagePolicies={canManagePolicies}
          onSaved={loadServices}
          onClose={() => setEditingService(null)}
          onFailure={onFailure}
        />
      )}
    </div>
  );
}
