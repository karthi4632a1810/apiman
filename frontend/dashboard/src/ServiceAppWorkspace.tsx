import { useEffect, useState, type RefObject } from "react";
import { ArrowLeft, RefreshCw, Settings } from "lucide-react";
import { SharedElement } from "./viewTransition";
import type { AuthSession, OrganizationMembership } from "./auth";
import type { AuditTrackFn } from "./auditTracker";
import type { AppServiceRateLimit, ControlFailure } from "./controlPlane";
import { RateLimitModal, formatRateLimitSummary } from "./RateLimitModal";
import { CallAnalytics } from "./WatiAnalyticsViews";
import { WatiApplicationWorkspace } from "./WatiAppsView";
import { Clip, origin } from "./WatiControls";
import type { ProviderAppItem } from "./watiAnalytics";

export type ServiceAppTarget = {
  assignmentId: string;
  applicationId: string;
  applicationName: string;
  applicationSlug: string;
  applicationStatus: "active" | "suspended" | "archived";
  hasPasswordKey: boolean;
  lastUsedAt: string | null;
  providerId: string;
  providerSlug: string;
  providerName: string;
  providerConnectionId: string | null;
  connectionName: string | null;
  connectionStatus: string | null;
  gatewayPathPrefix: string;
  totalCalls: number;
  successCalls: number;
  failedCalls: number;
  rateLimit: AppServiceRateLimit | null;
  createdAt: string;
};

export function RateLimitBadge({ limit }: { limit: AppServiceRateLimit | null }) {
  return limit ? (
    <span className="cp-rate-pill">{formatRateLimitSummary(limit)}</span>
  ) : (
    <span className="cp-muted">Unlimited</span>
  );
}

function toProviderAppItem(organizationId: string, target: ServiceAppTarget): ProviderAppItem {
  return {
    applicationId: target.applicationId,
    organizationId,
    name: target.applicationName,
    slug: target.applicationSlug,
    status: target.applicationStatus,
    providerSlug: target.providerSlug,
    providerConnectionId: target.providerConnectionId ?? "",
    connectionName: target.connectionName ?? "Service connection",
    connectionStatus: target.connectionStatus ?? "disabled",
    gatewayPathPrefix: target.gatewayPathPrefix,
    hasPasswordKey: target.hasPasswordKey,
    lastUsedAt: target.lastUsedAt,
    totalCalls: target.totalCalls,
    successCalls: target.successCalls,
    failedCalls: target.failedCalls,
    createdAt: target.createdAt,
  };
}

export function ServiceAppWorkspace({
  session,
  activeOrg,
  target,
  backLabel,
  auditMenu,
  refreshing = false,
  headingRef,
  appTransitionName,
  serviceTransitionName,
  onBack,
  onRefresh,
  onFailure,
  onSessionInvalid,
  onTrack,
  onServiceThemeChange,
}: {
  session: AuthSession;
  activeOrg: OrganizationMembership;
  target: ServiceAppTarget;
  backLabel: string;
  auditMenu: "services" | "applications";
  refreshing?: boolean;
  headingRef?: RefObject<HTMLHeadingElement | null>;
  appTransitionName: string;
  serviceTransitionName: string;
  onBack: () => void;
  onRefresh: () => void;
  onFailure: (failure: ControlFailure) => void;
  onSessionInvalid: () => void;
  onTrack?: AuditTrackFn;
  onServiceThemeChange?: (serviceSlug: string) => void;
}) {
  const [editingLimit, setEditingLimit] = useState(false);
  const canManagePolicies = activeOrg.permissions.includes("policies:manage");
  const canViewUsage = activeOrg.permissions.includes("usage:read");
  const providerApp = toProviderAppItem(activeOrg.organizationId, target);
  const useWatiWorkspace = target.providerSlug === "wati" && Boolean(target.providerConnectionId);

  useEffect(() => {
    if (useWatiWorkspace) {
      onServiceThemeChange?.("wati");
    }
  }, [useWatiWorkspace, onServiceThemeChange]);

  return (
    <>
      <div className="intro cp-intro">
        <div className="cp-intro-back">
          <button
            type="button"
            className="cp-back-btn"
            aria-label={backLabel}
            title={backLabel}
            onClick={onBack}
          >
            <ArrowLeft size={19} aria-hidden />
          </button>
          <div>
            <h1 ref={headingRef} tabIndex={-1} className="service-workspace-title">
              <SharedElement name={appTransitionName} when="drill" motion="shared-label app-title">
                <span>{target.applicationName}</span>
              </SharedElement>
              {" · "}
              <SharedElement name={serviceTransitionName} when="drill">
                <span>{target.providerName}</span>
              </SharedElement>
            </h1>
            <p className="cp-lead">
              Service endpoints, usage analytics, and limits for {target.applicationName} on {target.providerName}.
            </p>
          </div>
        </div>
        <div className="cp-actions">
          <button
            type="button"
            className="cp-secondary"
            onClick={onRefresh}
            disabled={refreshing}
          >
            <RefreshCw size={15} aria-hidden />
            Refresh
          </button>
        </div>
      </div>

      <div className="cp-service-workspace">
        <div className="cp-panel cp-service-workspace-head">
          <div className="cp-app-header">
            <div>
              <div className="cp-app-title">
                <h2>{target.applicationName}</h2>
                <span className={`pill ${target.applicationStatus === "active" ? "good" : "bad"}`}>
                  {target.applicationStatus}
                </span>
                <span className="pill">{target.providerName}</span>
                <span
                  className={`pill ${target.connectionStatus === "active" ? "good" : ""}`}
                >
                  {target.connectionName ?? "Not configured"}
                </span>
              </div>
              <p className="cp-muted">
                Endpoint base: <code>{origin + target.gatewayPathPrefix}</code> ·{" "}
                {target.totalCalls.toLocaleString()} total · {target.successCalls.toLocaleString()} success ·{" "}
                {target.failedCalls.toLocaleString()} failed
              </p>
            </div>
            <div className="cp-rate-cell">
              <RateLimitBadge limit={target.rateLimit} />
              <button
                type="button"
                className="cp-secondary"
                disabled={!canManagePolicies}
                onClick={() => {
                  onTrack?.({
                    eventType: "action_click",
                    menu: auditMenu,
                    serviceSlug: target.providerSlug,
                    applicationId: target.applicationId,
                    actionLabel: `Open rate limit for ${target.applicationName}`,
                  });
                  setEditingLimit(true);
                }}
              >
                <Settings size={15} aria-hidden />
                Rate limit
              </button>
            </div>
          </div>
        </div>

        {useWatiWorkspace ? (
          <WatiApplicationWorkspace
            key={`${target.applicationId}-${target.providerConnectionId}`}
            context={{
              app: providerApp,
              org: activeOrg.organizationId,
              csrf: session.csrfToken,
              permissions: activeOrg.permissions,
              expire: onSessionInvalid,
              updateTotals: onRefresh,
            }}
            assignments={[providerApp]}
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
                <Clip label="Copy base URL" value={origin + target.gatewayPathPrefix} />
              </div>
            </div>
            {target.providerSlug === "wati" && !target.providerConnectionId && (
              <p className="cp-muted" style={{ marginBottom: "12px" }}>
                This WATI service does not have an active upstream connection configured yet.
              </p>
            )}
            {canViewUsage ? (
              <div className="wa wa-embedded">
                <CallAnalytics
                  key={`${target.providerSlug}-${target.applicationId}`}
                  org={activeOrg.organizationId}
                  expire={onSessionInvalid}
                  initialProvider={target.providerSlug}
                  application={{
                    applicationId: target.applicationId,
                    name: target.applicationName,
                  }}
                  onServiceThemeChange={onServiceThemeChange}
                />
              </div>
            ) : (
              <p className="cp-empty">Analytics permission is required to view call charts.</p>
            )}
          </div>
        )}
      </div>

      {editingLimit && (
        <RateLimitModal
          title={`Rate Limit · ${target.applicationName}`}
          subtitleLabel={target.providerName}
          routePrefix={target.gatewayPathPrefix}
          serviceAssignmentId={target.assignmentId}
          initialLimit={target.rateLimit}
          organizationId={activeOrg.organizationId}
          csrfToken={session.csrfToken}
          canManagePolicies={canManagePolicies}
          onSaved={() => {
            onTrack?.({
              eventType: "action_click",
              menu: auditMenu,
              serviceSlug: target.providerSlug,
              applicationId: target.applicationId,
              actionLabel: `Saved rate limit for ${target.applicationName}`,
            });
            onRefresh();
          }}
          onClose={() => setEditingLimit(false)}
          onFailure={onFailure}
        />
      )}
    </>
  );
}
