import { useLiveRefresh } from "./LiveSync";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import {
  Activity,
  Check,
  CircleAlert,
  Clock3,
  Eye,
  EyeOff,
  LockKeyhole,
  Plus,
  RefreshCw,
  ScrollText,
  Search,
  Trash2,
  Users,
} from "lucide-react";
import { changeView, SharedElement } from "./viewTransition";
import { AppServicesSection } from "./AppServicesSection";
import {
  formatDurationCompact,
  formatDurationWithMinutes,
  type AuditTrackFn,
} from "./auditTracker";
import type { AuthSession, OrganizationMembership, OrganizationRole } from "./auth";
import {
  issueApiKey,
  addMember,
  createApplication,
  createOrganization,
  deleteApplication,
  getAuditActivitySummary,
  listApplications,
  listApplicationServices,
  listAuditLogs,
  listMembers,
  listOrganizationServices,
  updateApplicationPassword,
  updateMember,
  type ApplicationServiceItem,
  type ApplicationSummary,
  type AuditActivitySummary,
  type AuditLogItem,
  type ControlFailure,
  type MemberItem,
  type OrgServiceSummary,
} from "./controlPlane";
import { ServiceAppWorkspace, type ServiceAppTarget } from "./ServiceAppWorkspace";
import {
  isAllowedProviderSlug,
  listProviderConnections,
  listProviders,
  type ProviderCatalogItem,
  type ProviderConnectionSummary,
} from "./providers";

function ErrorBanner({ failure }: { failure: ControlFailure | null }) {
  if (!failure) return null;
  return (
    <div className="auth-alert cp-alert" role="alert">
      <CircleAlert size={16} aria-hidden />
      <div>
        <p>{failure.message}</p>
        {failure.requestId && <small className="auth-request-id">Request ID: {failure.requestId}</small>}
      </div>
    </div>
  );
}

function toAppServiceTarget(
  app: ApplicationSummary,
  svc: ApplicationServiceItem,
): ServiceAppTarget {
  return {
    assignmentId: svc.id,
    applicationId: app.id,
    applicationName: app.name,
    applicationSlug: app.slug,
    applicationStatus: app.status,
    hasPasswordKey: app.hasPassword,
    lastUsedAt: null,
    providerId: svc.providerId,
    providerSlug: svc.providerSlug,
    providerName: svc.providerName,
    providerConnectionId: svc.providerConnectionId,
    connectionName: svc.connectionName,
    connectionStatus: svc.connectionStatus,
    gatewayPathPrefix: svc.gatewayPathPrefix,
    totalCalls: svc.totalCalls,
    successCalls: svc.successCalls,
    failedCalls: svc.failedCalls,
    rateLimit: svc.rateLimit,
    createdAt: svc.createdAt,
  };
}

function AssistantKey({app, csrf, fail}: {app: ApplicationSummary; csrf: string; fail: (error: ControlFailure) => void}) {
  const [secret, setSecret] = useState("");
  const [copyLabel, setCopyLabel] = useState("Copy key");
  const [pending, setPending] = useState(false);
  const env = app.environments.find((entry) => entry.name === "production" && entry.status === "active");
  if (!env) return null;
  async function issue(environmentId: string) {
    setPending(true);
    const result = await issueApiKey(app.organizationId, app.id, {
      environmentId, name: "APIMAN assistant", scopes: ["chat:groq", "chat:gemini"]
    }, csrf);
    setPending(false);
    if (result.ok) {setCopyLabel("Copy key");setSecret(result.data.secret);}
    else fail(result);
  }
  return <details className="cp-muted" onToggle={(e) => { if (!e.currentTarget.open) setSecret(""); }}>
    <summary>Assistant connection</summary>
    {secret ? <>
      <p>Save this key as APIMAN_ASSISTANT_KEY on the management server. It is shown once.</p>
      <input type="password" aria-label="Assistant key" readOnly autoComplete="off" value={secret}
        onFocus={(e) => e.currentTarget.select()} />
      <button type="button" className="cp-secondary" onClick={async () => {
        try {await navigator.clipboard.writeText(secret); setCopyLabel("Copied");}
        catch {setCopyLabel("Select the key and copy manually");}
      }}>{copyLabel}</button>
      <button type="button" className="cp-secondary" onClick={() => setSecret("")}>Hide permanently</button>
    </> : <>
      <p>This issues a production key for Groq and Gemini chat only. Store it on the management server.</p>
      <button type="button" className="cp-secondary" disabled={pending || app.status !== "active"}
        onClick={() => void issue(env.id)}>Issue assistant key</button>
    </>}
  </details>;
}

export function ApplicationsView({
  session,
  activeOrg,
  active = true,
  admin = false,
  onSessionInvalid,
  onTrack,
  onServiceThemeChange,
}: {
  session: AuthSession;
  activeOrg: OrganizationMembership;
  active?: boolean;
  admin?: boolean;
  onSessionInvalid: () => void;
  onTrack?: AuditTrackFn;
  onServiceThemeChange?: (serviceSlug: string) => void;
}) {
  const [apps, setApps] = useState<ApplicationSummary[]>([]);
  const [selectedAppId, setSelectedAppId] = useState<string | null>(null);
  const [providers, setProviders] = useState<ProviderCatalogItem[]>([]);
  const [connections, setConnections] = useState<ProviderConnectionSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<ControlFailure | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const [appName, setAppName] = useState("");
  const [appPassword, setAppPassword] = useState("");
  const [showCreatePwd, setShowCreatePwd] = useState(false);
  const [search, setSearch] = useState("");

  const [passwordOpen, setPasswordOpen] = useState(false);
  const [newPassword, setNewPassword] = useState("");
  const [showNewPwd, setShowNewPwd] = useState(false);
  const [passwordBusy, setPasswordBusy] = useState(false);
  const [passwordError, setPasswordError] = useState<string | null>(null);
  const [openedService, setOpenedService] = useState<ApplicationServiceItem | null>(null);
  const [refreshingService, setRefreshingService] = useState(false);
  const [workspaceThemeSlug, setWorkspaceThemeSlug] = useState<string | null>(null);
  const workspaceHeadingRef = useRef<HTMLHeadingElement>(null);
  const returnToRef = useRef<{ row: string; y: number } | null>(null);

  const canManageApps = activeOrg.permissions.includes("applications:manage");
  const canManageKeys = activeOrg.permissions.includes("api_keys:manage");
  const canReadProviders = activeOrg.permissions.includes("providers:read");
  const canManagePolicies = activeOrg.permissions.includes("policies:manage");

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

  const loadApps = useCallback(async () => {
    setLoading(true);
    setFailure(null);
    const [appsRes, providersRes, connectionsRes] = await Promise.all([
      listApplications(activeOrg.organizationId),
      listProviders(),
      canReadProviders
        ? listProviderConnections(activeOrg.organizationId)
        : Promise.resolve({ ok: true as const, data: [] as ProviderConnectionSummary[] }),
    ]);
    setLoading(false);
    if (!appsRes.ok) {
      handleFailure(appsRes);
      return;
    }
    if (providersRes.ok) {
      setProviders(providersRes.data.filter((p) => isAllowedProviderSlug(p.slug)));
    }
    if (connectionsRes.ok) {
      setConnections(connectionsRes.data.filter((c) => isAllowedProviderSlug(c.providerSlug)));
    }
    setApps(appsRes.data);
    setSelectedAppId((prev) =>
      prev && appsRes.data.some((a) => a.id === prev) ? prev : (appsRes.data[0]?.id ?? null),
    );
  }, [activeOrg.organizationId, canReadProviders, handleFailure]);

  useLayoutEffect(() => {
    setNotice(null);
    void loadApps();
  }, [loadApps]);

  useLiveRefresh(activeOrg.organizationId, active, () => void loadApps(), true);
  const wasActiveRef = useRef(active);
  useEffect(() => {
    const wasActive = wasActiveRef.current;
    wasActiveRef.current = active;
    if (active && !wasActive) {
      void loadApps();
    }
  }, [active, loadApps]);

  const selectedApp = apps.find((a) => a.id === selectedAppId) ?? null;

  useLayoutEffect(() => {
    setPasswordOpen(false);
    setNewPassword("");
    setShowNewPwd(false);
    setPasswordError(null);
    setOpenedService(null);
    setWorkspaceThemeSlug(null);
    returnToRef.current = null;
  }, [selectedApp?.id]);

  useEffect(() => {
    if (active) {
      onServiceThemeChange?.(openedService ? (workspaceThemeSlug ?? openedService.providerSlug) : "");
    }
  }, [active, openedService, workspaceThemeSlug, onServiceThemeChange]);

  useLayoutEffect(() => {
    const origin = returnToRef.current;
    if (!origin) return;
    if (openedService) {
      workspaceHeadingRef.current?.focus({ preventScroll: true });
      if (workspaceHeadingRef.current && workspaceHeadingRef.current.getBoundingClientRect().top < 0) {
        workspaceHeadingRef.current.scrollIntoView({ block: "start", behavior: "instant" });
      }
    } else {
      window.scrollTo({ top: origin.y, behavior: "instant" });
      document.getElementById(origin.row)?.focus({ preventScroll: true });
      returnToRef.current = null;
    }
  }, [openedService]);

  const refreshOpenedService = useCallback(async () => {
    if (!selectedApp || !openedService) return;
    setRefreshingService(true);
    const [, svcRes] = await Promise.all([
      loadApps(),
      listApplicationServices(activeOrg.organizationId, selectedApp.id),
    ]);
    setRefreshingService(false);
    if (svcRes.ok) {
      const updated = svcRes.data.find(
        (s) => s.id === openedService.id || s.providerId === openedService.providerId,
      );
      if (updated) setOpenedService(updated);
    }
  }, [activeOrg.organizationId, loadApps, openedService, selectedApp]);

  async function handleCreateApp(event: FormEvent) {
    event.preventDefault();
    const trimmedName = appName.trim();
    if (appPassword.length < 8 || appPassword.startsWith("apm_") || /\s/.test(appPassword)) {
      setFailure({
        ok: false,
        code: "INVALID_REQUEST",
        message: "Password must be at least 8 printable non-space characters and cannot start with apm_.",
      });
      return;
    }
    setBusy(true);
    setFailure(null);
    setNotice(null);
    const res = await createApplication(
      activeOrg.organizationId,
      {
        name: trimmedName,
        password: appPassword,
      },
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    setAppName("");
    setAppPassword("");
    setShowCreatePwd(false);
    setSelectedAppId(res.data.id);
    setNotice(`Created application "${res.data.name}". Select services below to enable API calls.`);
    await loadApps();
  }

  async function handleDeleteApp() {
    if (!selectedApp) return;
    if (!window.confirm(`Move "${selectedApp.name}" to Trash? You can restore it later from Trash.`)) {
      return;
    }
    setBusy(true);
    setFailure(null);
    setNotice(null);
    const res = await deleteApplication(
      activeOrg.organizationId,
      selectedApp.id,
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    setNotice(`Moved "${selectedApp.name}" to Trash.`);
    await loadApps();
  }

  async function handleChangePassword(event: FormEvent) {
    event.preventDefault();
    if (!selectedApp) return;
    if (newPassword.length < 8 || newPassword.startsWith("apm_") || /\s/.test(newPassword)) {
      setPasswordError(
        "Password must be at least 8 printable non-space characters and cannot start with apm_.",
      );
      return;
    }
    setPasswordBusy(true);
    setPasswordError(null);
    setNotice(null);
    const res = await updateApplicationPassword(
      activeOrg.organizationId,
      selectedApp.id,
      newPassword,
      session.csrfToken,
    );
    setPasswordBusy(false);
    if (!res.ok) {
      if (res.code === "UNAUTHENTICATED") {
        onSessionInvalid();
        return;
      }
      setPasswordError(
        res.code === "CONFLICT"
          ? "New password must differ from the current active password."
          : res.message,
      );
      return;
    }
    setPasswordOpen(false);
    setNewPassword("");
    setShowNewPwd(false);
    setNotice(`Updated Bearer password for "${selectedApp.name}".`);
    await loadApps();
  }

  const needle = search.trim().toLowerCase();
  const filteredApps = needle
    ? apps.filter(
        (app) =>
          app.name.toLowerCase().includes(needle) || app.slug.toLowerCase().includes(needle),
      )
    : apps;

  return (
    <div className="cp-section">
      <ErrorBanner failure={failure} />
      {notice && (
        <div className="cp-success cp-alert" role="status">
          <Check size={16} aria-hidden />
          <span>{notice}</span>
        </div>
      )}

      {selectedApp && openedService ? (
        <ServiceAppWorkspace
          session={session}
          activeOrg={activeOrg}
          target={toAppServiceTarget(selectedApp, openedService)}
          backLabel={`Back to ${selectedApp.name}`}
          auditMenu="applications"
          refreshing={loading || refreshingService}
          headingRef={workspaceHeadingRef}
          appTransitionName={`app-${selectedApp.id}`}
          serviceTransitionName={`app-service-title-${openedService.id}`}
          onBack={() => {
            onTrack?.({
              eventType: "action_click",
              menu: "applications",
              serviceSlug: openedService.providerSlug,
              applicationId: selectedApp.id,
              actionLabel: `Back to ${selectedApp.name}`,
            });
            setWorkspaceThemeSlug(null);
            changeView("drill", () => setOpenedService(null));
          }}
          onRefresh={() => {
            onTrack?.({
              eventType: "action_click",
              menu: "applications",
              serviceSlug: openedService.providerSlug,
              applicationId: selectedApp.id,
              actionLabel: `Refresh ${openedService.providerName} on ${selectedApp.name}`,
            });
            void refreshOpenedService();
          }}
          onFailure={handleFailure}
          onSessionInvalid={onSessionInvalid}
          onTrack={onTrack}
          onServiceThemeChange={(slug) => setWorkspaceThemeSlug(slug)}
        />
      ) : (
        <>
          <div className="intro cp-intro">
            <div>
              <h1>Applications</h1>
              <p className="cp-lead">
                Manage applications, service access, rate limits, and Bearer passwords for {activeOrg.organizationName}.
              </p>
            </div>
            <button type="button" className="cp-secondary" onClick={() => void loadApps()} disabled={loading}>
              <RefreshCw size={15} aria-hidden />
              Refresh
            </button>
          </div>

          <div className="cp-grid">
        <aside className="cp-panel" aria-label="Applications">
          <div className="cp-panel-header">
            <h2>Applications</h2>
            <span>{apps.length} total</span>
          </div>

          {canManageApps && (
            <form className="cp-form" onSubmit={handleCreateApp}>
              <div className="field">
                <label htmlFor="app-name">Application name</label>
                <input
                  id="app-name"
                  type="text"
                  required
                  disabled={busy}
                  placeholder="ipreport"
                  value={appName}
                  onChange={(e) => setAppName(e.target.value)}
                />
              </div>
              <div className="field">
                <label htmlFor="app-password">Password</label>
                <div className="cp-pass-wrap">
                  <input
                    id="app-password"
                    type={showCreatePwd ? "text" : "password"}
                    required
                    minLength={8}
                    autoComplete="new-password"
                    disabled={busy}
                    placeholder="Min 8 characters"
                    value={appPassword}
                    onChange={(e) => setAppPassword(e.target.value)}
                  />
                  <button
                    type="button"
                    className="cp-eye-btn"
                    aria-label={showCreatePwd ? "Hide password" : "Show password"}
                    onClick={() => setShowCreatePwd((v) => !v)}
                  >
                    {showCreatePwd ? <EyeOff size={15} aria-hidden /> : <Eye size={15} aria-hidden />}
                  </button>
                </div>
              </div>
              <button type="submit" className="cp-primary cp-btn-full" disabled={busy}>
                <Plus size={15} aria-hidden />
                Create application
              </button>
            </form>
          )}

          <div className="cp-search-box">
            <div className="cp-search-wrap">
              <Search size={15} className="cp-search-icon" aria-hidden />
              <input
                type="search"
                className="cp-search-input"
                aria-label="Search applications"
                placeholder="Search applications..."
                value={search}
                onChange={(e) => setSearch(e.target.value)}
              />
            </div>
          </div>

          <div className="cp-list">
            {filteredApps.map((app) => (
              <button
                key={app.id}
                type="button"
                className={`cp-list-item ${selectedApp?.id === app.id ? "selected" : ""}`}
                onClick={() => {
                  if (app.id !== selectedAppId) changeView(`pick-${app.id}`, () => setSelectedAppId(app.id));
                  onTrack?.({
                    eventType: "app_open",
                    menu: "applications",
                    applicationId: app.id,
                    actionLabel: `Opened ${app.name} in Applications`,
                  });
                }}
              >
                <div>
                  <SharedElement name={`app-${app.id}`} when={`pick-${app.id}`} disabled={app.id === selectedAppId}>
                    <strong>{app.name}</strong>
                  </SharedElement>
                  <small>
                    {app.slug} · {app.serviceCount} service(s)
                  </small>
                </div>
                <span className={`pill ${app.status === "active" ? "good" : "bad"}`}>
                  {app.status}
                </span>
              </button>
            ))}
            {!loading && !filteredApps.length && (
              <p className="cp-empty">
                {apps.length ? `No applications matching "${search.trim()}".` : "No applications yet in this organization."}
              </p>
            )}
          </div>
        </aside>

        <section className="cp-panel" aria-label="Application details and services">
          {!selectedApp ? (
            <p className="cp-empty">Select or create an application to configure services and credentials.</p>
          ) : (
            <>
              <div className="cp-app-header">
                <div>
                  <div className="cp-app-title">
                    <SharedElement name={`app-${selectedApp.id}`} when={`pick-${selectedApp.id}`}>
                      <h2>{selectedApp.name}</h2>
                    </SharedElement>
                    <span className={`pill ${selectedApp.status === "active" ? "good" : "bad"}`}>
                      {selectedApp.status}
                    </span>
                  </div>
                  <p className="cp-muted">
                    Slug: <code>{selectedApp.slug}</code> ·{" "}
                    {selectedApp.hasPassword ? "Bearer password configured" : "No password set"}
                  </p>
                </div>
                {canManageApps && (canManageKeys || admin) && (
                  <div className="cp-app-actions">
                    {canManageKeys && (
                      <button
                        type="button"
                        className="cp-secondary"
                        onClick={() => {
                          setPasswordOpen((open) => !open);
                          setPasswordError(null);
                          onTrack?.({
                            eventType: "action_click",
                            menu: "applications",
                            applicationId: selectedApp.id,
                            actionLabel: `Toggle password drawer for ${selectedApp.name}`,
                          });
                        }}
                      >
                        <LockKeyhole size={14} aria-hidden />
                        {selectedApp.hasPassword ? "Change password" : "Set password"}
                      </button>
                    )}
                    {admin && !selectedApp.isBuiltin && (
                      <button
                        type="button"
                        className="cp-secondary"
                        disabled={busy}
                        onClick={() => void handleDeleteApp()}
                      >
                        <Trash2 size={14} aria-hidden />
                        Delete
                      </button>
                    )}
                  </div>
                )}
              </div>

              {passwordOpen && canManageApps && canManageKeys && (
                <form className="cp-password-drawer" onSubmit={(e) => void handleChangePassword(e)}>
                  <div className="field">
                    <label htmlFor="change-app-password">New Bearer password</label>
                    <div className="cp-pass-wrap">
                      <input
                        id="change-app-password"
                        type={showNewPwd ? "text" : "password"}
                        required
                        minLength={8}
                        autoComplete="new-password"
                        disabled={passwordBusy}
                        placeholder="Min 8 printable non-space characters"
                        value={newPassword}
                        onChange={(e) => setNewPassword(e.target.value)}
                      />
                      <button
                        type="button"
                        className="cp-eye-btn"
                        aria-label={showNewPwd ? "Hide new password" : "Show new password"}
                        onClick={() => setShowNewPwd((v) => !v)}
                      >
                        {showNewPwd ? <EyeOff size={15} aria-hidden /> : <Eye size={15} aria-hidden />}
                      </button>
                    </div>
                  </div>
                  {passwordError && <p className="cp-muted" style={{ color: "var(--bad)" }}>{passwordError}</p>}
                  <div className="cp-inline-form">
                    <button type="submit" className="cp-primary" disabled={passwordBusy}>
                      {passwordBusy ? "Saving..." : "Save password"}
                    </button>
                    <button
                      type="button"
                      className="cp-secondary"
                      disabled={passwordBusy}
                      onClick={() => {
                        setPasswordOpen(false);
                        setPasswordError(null);
                        setNewPassword("");
                      }}
                    >
                      Cancel
                    </button>
                  </div>
                </form>
              )}

              {active && selectedApp.isBuiltin && activeOrg.role === "owner" && canManageKeys &&
                <AssistantKey key={`assistant-key-${selectedApp.id}`} app={selectedApp} csrf={session.csrfToken} fail={handleFailure} />}
              <AppServicesSection
                key={`app-services-${selectedApp.id}`}
                organizationId={activeOrg.organizationId}
                csrfToken={session.csrfToken}
                application={selectedApp}
                providers={providers}
                connections={connections}
                canManageApps={canManageApps}
                canManagePolicies={canManagePolicies}
                onServicesChanged={loadApps}
                onOpenService={(svc) => {
                  returnToRef.current = { row: `open-service-${svc.id}`, y: window.scrollY };
                  setWorkspaceThemeSlug(null);
                  changeView("drill", () => setOpenedService(svc));
                  onTrack?.({
                    eventType: "app_open",
                    menu: "applications",
                    serviceSlug: svc.providerSlug,
                    applicationId: selectedApp.id,
                    actionLabel: `Opened ${svc.providerName} on ${selectedApp.name}`,
                  });
                }}
                onFailure={handleFailure}
                onTrack={onTrack}
                active={active}
              />
            </>
          )}
        </section>
      </div>
        </>
      )}
    </div>
  );
}

export function MembersView({
  session,
  activeOrg,
  onSessionInvalid,
  onOrganizationsChanged,
}: {
  session: AuthSession;
  activeOrg: OrganizationMembership;
  onSessionInvalid: () => void;
  onOrganizationsChanged: () => Promise<void>;
}) {
  const [members, setMembers] = useState<MemberItem[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<ControlFailure | null>(null);

  const [email, setEmail] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [role, setRole] = useState<OrganizationRole>("developer");
  const [password, setPassword] = useState("");

  const [newOrgName, setNewOrgName] = useState("");
  const [newOrgSlug, setNewOrgSlug] = useState("");

  const canManageMembers = activeOrg.permissions.includes("members:manage");
  const isSuperAdmin = session.user.platformRole === "super_admin";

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

  const loadMembers = useCallback(async () => {
    setLoading(true);
    setFailure(null);
    const res = await listMembers(activeOrg.organizationId);
    setLoading(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    setMembers(res.data);
  }, [activeOrg.organizationId, handleFailure]);

  useEffect(() => {
    void loadMembers();
  }, [loadMembers]);

  async function handleAddMember(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setFailure(null);
    const res = await addMember(
      activeOrg.organizationId,
      {
        email: email.trim(),
        displayName: displayName.trim(),
        role,
        password: password || undefined,
      },
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    setEmail("");
    setDisplayName("");
    setPassword("");
    await loadMembers();
  }

  async function handleRoleChange(member: MemberItem, nextRole: OrganizationRole) {
    setBusy(true);
    setFailure(null);
    const res = await updateMember(
      activeOrg.organizationId,
      member.userId,
      { role: nextRole },
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    await loadMembers();
  }

  async function handleStatusToggle(member: MemberItem) {
    setBusy(true);
    setFailure(null);
    const res = await updateMember(
      activeOrg.organizationId,
      member.userId,
      { status: member.membershipStatus === "active" ? "disabled" : "active" },
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    await loadMembers();
  }

  async function handleCreateOrg(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setFailure(null);
    const res = await createOrganization(newOrgName.trim(), newOrgSlug.trim(), session.csrfToken);
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    setNewOrgName("");
    setNewOrgSlug("");
    await onOrganizationsChanged();
  }

  return (
    <div className="cp-section">
      <div className="intro cp-intro">
        <div>
          <h1>Members &amp; Organizations</h1>
          <p className="cp-lead">
            Manage tenant memberships and role assignments for {activeOrg.organizationName}.
          </p>
        </div>
        <button type="button" className="cp-secondary" onClick={() => void loadMembers()} disabled={loading}>
          <RefreshCw size={15} aria-hidden />
          Refresh
        </button>
      </div>

      <ErrorBanner failure={failure} />

      <div className="cp-grid">
        <section className="cp-panel" aria-label="Organization members">
          <div className="cp-panel-header">
            <h2>
              <Users size={17} aria-hidden /> Members
            </h2>
            <span>{members.length} total</span>
          </div>

          {canManageMembers && (
            <form className="cp-form" onSubmit={handleAddMember}>
              <div className="cp-form-row">
                <div className="field">
                  <label htmlFor="member-email">Email</label>
                  <input
                    id="member-email"
                    type="email"
                    required
                    disabled={busy}
                    value={email}
                    onChange={(e) => setEmail(e.target.value)}
                  />
                </div>
                <div className="field">
                  <label htmlFor="member-name">Display name</label>
                  <input
                    id="member-name"
                    type="text"
                    required
                    disabled={busy}
                    value={displayName}
                    onChange={(e) => setDisplayName(e.target.value)}
                  />
                </div>
              </div>
              <div className="cp-form-row">
                <div className="field">
                  <label htmlFor="member-role">Role</label>
                  <select
                    id="member-role"
                    disabled={busy}
                    value={role}
                    onChange={(e) => setRole(e.target.value as OrganizationRole)}
                  >
                    {activeOrg.role === "owner" && <option value="owner">Organization Owner</option>}
                    <option value="admin">Organization Admin</option>
                    <option value="developer">Developer</option>
                    <option value="analyst">Analyst</option>
                    <option value="viewer">Read Only</option>
                  </select>
                </div>
                <div className="field">
                  <label htmlFor="member-password">Initial password (optional, 12+ chars)</label>
                  <input
                    id="member-password"
                    type="password"
                    disabled={busy}
                    placeholder="Leave blank for invited"
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                  />
                </div>
              </div>
              <button type="submit" className="cp-primary" disabled={busy}>
                <Plus size={15} aria-hidden />
                Add member
              </button>
            </form>
          )}

          <div className="key-list">
            {members.map((member) => (
              <article key={member.userId} className="key-row">
                <div className="key-main">
                  <div className="key-title">
                    <strong>{member.displayName}</strong>
                    <span className={`pill ${member.membershipStatus === "active" ? "good" : "bad"}`}>
                      {member.membershipStatus}
                    </span>
                  </div>
                  <div className="key-meta">
                    <span>{member.email}</span>
                    <span>Account: {member.userStatus}</span>
                  </div>
                </div>
                {canManageMembers ? (
                  <div className="key-actions">
                    <select
                      aria-label={`Role for ${member.email}`}
                      disabled={busy || (member.role === "owner" && activeOrg.role !== "owner")}
                      value={member.role}
                      onChange={(e) => void handleRoleChange(member, e.target.value as OrganizationRole)}
                    >
                      {(activeOrg.role === "owner" || member.role === "owner") && (
                        <option value="owner">Organization Owner</option>
                      )}
                      <option value="admin">Organization Admin</option>
                      <option value="developer">Developer</option>
                      <option value="analyst">Analyst</option>
                      <option value="viewer">Read Only</option>
                    </select>
                    <button
                      type="button"
                      className="cp-secondary"
                      disabled={busy || (member.role === "owner" && activeOrg.role !== "owner")}
                      onClick={() => void handleStatusToggle(member)}
                    >
                      {member.membershipStatus === "active" ? "Disable" : "Enable"}
                    </button>
                  </div>
                ) : (
                  <span className="pill">{member.roleLabel}</span>
                )}
              </article>
            ))}
          </div>
        </section>

        {isSuperAdmin && (
          <section className="cp-panel" aria-label="Create organization">
            <div className="cp-panel-header">
              <h2>Create organization</h2>
              <span>Super Admin</span>
            </div>
            <form className="cp-form" onSubmit={handleCreateOrg}>
              <div className="field">
                <label htmlFor="org-name">Organization name</label>
                <input
                  id="org-name"
                  type="text"
                  required
                  disabled={busy}
                  value={newOrgName}
                  onChange={(e) => setNewOrgName(e.target.value)}
                />
              </div>
              <div className="field">
                <label htmlFor="org-slug">Organization slug</label>
                <input
                  id="org-slug"
                  type="text"
                  required
                  disabled={busy}
                  placeholder="partner-tenant"
                  value={newOrgSlug}
                  onChange={(e) => setNewOrgSlug(e.target.value)}
                />
              </div>
              <button type="submit" className="cp-primary" disabled={busy}>
                <Plus size={15} aria-hidden />
                Create organization
              </button>
            </form>
          </section>
        )}
      </div>
    </div>
  );
}

const MENU_LABELS: Record<string, string> = {
  overview: "Overview",
  applications: "Applications",
  services: "Services",
  analytics: "Analytics",
  docs: "Docs",
  audit: "Audit",
};

const CATEGORY_OPTIONS: Array<{ value: string; label: string }> = [
  { value: "", label: "All categories" },
  { value: "menu", label: "Menus" },
  { value: "service", label: "Services" },
  { value: "application", label: "Applications" },
  { value: "action", label: "Clicks & actions" },
  { value: "presence", label: "Live / Inactive" },
  { value: "policy", label: "Rate limits" },
  { value: "auth", label: "Auth" },
];

function categoryPillLabel(category: string): string {
  switch (category) {
    case "menu":
      return "Menu";
    case "service":
      return "Service";
    case "application":
      return "Application";
    case "action":
      return "Click";
    case "presence":
      return "Presence";
    case "policy":
      return "Rate limit";
    case "auth":
      return "Auth";
    default:
      return category;
  }
}

function eventSummaryText(item: AuditLogItem): string {
  const label = item.metadata?.label;
  if (typeof label === "string" && label.trim()) return label;
  return item.action.replace(/[._]/g, " ");
}

export function AuditView({
  activeOrg,
  tabState,
  active = true,
  activitySeq = 0,
  onSessionInvalid,
}: {
  activeOrg: OrganizationMembership;
  tabState?: "live" | "inactive";
  active?: boolean;
  activitySeq?: number;
  onSessionInvalid: () => void;
}) {
  const [items, setItems] = useState<AuditLogItem[]>([]);
  const [summary, setSummary] = useState<AuditActivitySummary | null>(null);
  const [orgApps, setOrgApps] = useState<ApplicationSummary[]>([]);
  const [orgServices, setOrgServices] = useState<OrgServiceSummary[]>([]);
  const [nextBeforeId, setNextBeforeId] = useState<number | null>(null);

  const [categoryFilter, setCategoryFilter] = useState("");
  const [menuFilter, setMenuFilter] = useState("");
  const [serviceFilter, setServiceFilter] = useState("");
  const [applicationFilter, setApplicationFilter] = useState("");
  const [tabStateFilter, setTabStateFilter] = useState<"" | "live" | "inactive">("");
  const [searchFilter, setSearchFilter] = useState("");
  const [loading, setLoading] = useState(true);
  const [failure, setFailure] = useState<ControlFailure | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [summaryLoadedAtMs, setSummaryLoadedAtMs] = useState(() => Date.now());

  useEffect(() => {
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);

  const loadOrgEntities = useCallback(async () => {
    const [appsRes, svcsRes] = await Promise.all([
      listApplications(activeOrg.organizationId),
      listOrganizationServices(activeOrg.organizationId),
    ]);
    if (appsRes.ok) setOrgApps(appsRes.data);
    if (svcsRes.ok) setOrgServices(svcsRes.data.filter((s) => isAllowedProviderSlug(s.slug)));
  }, [activeOrg.organizationId]);

  useLayoutEffect(() => {
    void loadOrgEntities();
  }, [loadOrgEntities]);

  const loadLogs = useCallback(
    async (beforeId?: number, silent = false) => {
      if (!silent) {
        setLoading(true);
        setFailure(null);
      }
      const trimmedSearch = searchFilter.trim();
      const [logsRes, summaryRes] = await Promise.all([
        listAuditLogs(activeOrg.organizationId, {
          category: categoryFilter || undefined,
          menu: menuFilter || undefined,
          serviceSlug: serviceFilter || undefined,
          applicationId: applicationFilter || undefined,
          tabState: tabStateFilter || undefined,
          search: trimmedSearch || undefined,
          beforeId,
          limit: 30,
        }),
        beforeId ? Promise.resolve(null) : getAuditActivitySummary(activeOrg.organizationId),
      ]);
      if (!silent) setLoading(false);
      if (!logsRes.ok) {
        if (logsRes.code === "UNAUTHENTICATED") {
          onSessionInvalid();
          return;
        }
        if (!silent) setFailure(logsRes);
        return;
      }
      if (summaryRes) {
        if (!summaryRes.ok) {
          if (summaryRes.code === "UNAUTHENTICATED") {
            onSessionInvalid();
            return;
          }
        } else {
          setSummary(summaryRes.data);
          setSummaryLoadedAtMs(Date.now());
        }
      }
      setItems((prev) => (beforeId ? [...prev, ...logsRes.data.items] : logsRes.data.items));
      setNextBeforeId(logsRes.data.nextBeforeId);
    },
    [
      activeOrg.organizationId,
      categoryFilter,
      menuFilter,
      serviceFilter,
      applicationFilter,
      tabStateFilter,
      searchFilter,
      onSessionInvalid,
    ],
  );

  useLayoutEffect(() => {
    void loadLogs();
  }, [loadLogs]);

  const wasAuditActiveRef = useRef(active);
  const lastActivitySeqRef = useRef(activitySeq);
  useEffect(() => {
    const wasActive = wasAuditActiveRef.current;
    const seqChanged = lastActivitySeqRef.current !== activitySeq;
    wasAuditActiveRef.current = active;
    lastActivitySeqRef.current = activitySeq;
    if (active && (!wasActive || seqChanged)) {
      void loadOrgEntities();
      void loadLogs(undefined, true);
    }
  }, [active, activitySeq, loadLogs, loadOrgEntities]);

  const deltaSeconds = Math.max(0, Math.floor((nowMs - summaryLoadedAtMs) / 1000));
  const categoryCountMap = new Map(
    (summary?.categoryCounts ?? []).map((entry) => [entry.category, entry.count]),
  );
  const totalCategoryEvents = (summary?.categoryCounts ?? []).reduce(
    (acc, entry) => acc + entry.count,
    0,
  );

  // Merge logged historical menu dwell seconds with current live menu dwell.
  const menuTotalsMap = new Map<string, { totalSeconds: number; visits: number }>();
  for (const m of summary?.menuTotals ?? []) {
    menuTotalsMap.set(m.menu, { totalSeconds: m.totalSeconds, visits: m.visits });
  }
  for (const p of summary?.presence ?? []) {
    const existing = menuTotalsMap.get(p.currentMenu) ?? { totalSeconds: 0, visits: 0 };
    const extra = p.effectiveTabState === "live" ? p.menuElapsedSeconds + deltaSeconds : p.menuElapsedSeconds;
    menuTotalsMap.set(p.currentMenu, {
      totalSeconds: existing.totalSeconds + extra,
      visits: Math.max(existing.visits, 1),
    });
  }

  const hasActiveFilters = Boolean(
    categoryFilter ||
      menuFilter ||
      serviceFilter ||
      applicationFilter ||
      tabStateFilter ||
      searchFilter.trim(),
  );

  return (
    <div className="cp-section">
      <div className="intro cp-intro">
        <div>
          <h1>Audit log &amp; Activity monitor</h1>
          <p className="cp-lead">
            Full activity trail for {activeOrg.organizationName}: menus visited, time spent, clicks, opened
            applications, and live/inactive tab status.
          </p>
        </div>
        <div className="audit-controls">
          <button type="button" className="cp-secondary" onClick={() => void loadLogs()} disabled={loading}>
            <RefreshCw size={15} aria-hidden />
            Refresh
          </button>
        </div>
      </div>

      <ErrorBanner failure={failure} />

      <section className="cp-panel audit-monitor-panel" aria-label="Super Admin live activity monitor">
        <div className="cp-panel-header">
          <h2>
            <Activity size={17} aria-hidden /> Live operator presence &amp; menu time
          </h2>
          {tabState && (
            <span className={`pill ${tabState === "live" ? "good" : ""}`}>
              Current tab: {tabState === "live" ? "Live" : "Inactive"}
            </span>
          )}
        </div>

        {summary && summary.presence.length > 0 ? (
          <div className="audit-presence-grid">
            {summary.presence.map((p) => {
              const liveNow = p.effectiveTabState === "live";
              const currentMenuElapsed = p.menuElapsedSeconds + (liveNow ? deltaSeconds : 0);
              const currentStateElapsed = p.stateElapsedSeconds + deltaSeconds;
              const liveTotal = p.liveSecondsTotal + (liveNow ? deltaSeconds : 0);
              const inactiveTotal = p.inactiveSecondsTotal + (!liveNow ? deltaSeconds : 0);
              return (
                <article key={p.sessionId} className="audit-presence-card">
                  <div className="audit-presence-head">
                    <div>
                      <strong>{p.actorDisplayName ?? "Operator"}</strong>
                      <small>{p.actorEmail ?? "Active session"}</small>
                    </div>
                    <span className={`pill ${liveNow ? "good" : "bad"}`}>
                      {liveNow ? "Live tab" : "Inactive tab"} · {formatDurationCompact(currentStateElapsed)}
                    </span>
                  </div>
                  <div className="audit-presence-stats">
                    <div>
                      <span>Current menu</span>
                      <strong>
                        {MENU_LABELS[p.currentMenu] ?? p.currentMenu} ({formatDurationWithMinutes(currentMenuElapsed)})
                      </strong>
                    </div>
                    <div>
                      <span>Total live time</span>
                      <strong>{formatDurationWithMinutes(liveTotal)}</strong>
                    </div>
                    <div>
                      <span>Total inactive time</span>
                      <strong>{formatDurationWithMinutes(inactiveTotal)}</strong>
                    </div>
                    {(p.currentServiceSlug || p.currentApplicationName) && (
                      <div>
                        <span>Active context</span>
                        <strong>
                          {p.currentApplicationName ?? "—"}
                          {p.currentServiceSlug ? ` · ${p.currentServiceSlug.toUpperCase()}` : ""}
                        </strong>
                      </div>
                    )}
                  </div>
                </article>
              );
            })}
          </div>
        ) : (
          <p className="cp-muted">Presence session will populate automatically as you browse menus.</p>
        )}

        <div className="audit-menu-totals" aria-label="Time spent per menu">
          {Object.entries(MENU_LABELS).map(([menuKey, label]) => {
            const entry = menuTotalsMap.get(menuKey);
            return (
              <div key={menuKey} className="audit-menu-stat">
                <span>
                  <Clock3 size={13} aria-hidden />
                  {label}
                </span>
                <strong>{entry ? formatDurationWithMinutes(entry.totalSeconds) : "0s"}</strong>
              </div>
            );
          })}
        </div>
      </section>

      <section className="cp-panel" aria-label="Audit events" style={{ marginTop: "18px" }}>
        <div className="cp-panel-header">
          <h2>
            <ScrollText size={17} aria-hidden /> Events
          </h2>
          <span>{items.length} loaded</span>
        </div>

        <div className="audit-chips" role="group" aria-label="Filter audit logs by category">
          {CATEGORY_OPTIONS.map((opt) => {
            const count =
              opt.value === "" ? totalCategoryEvents : (categoryCountMap.get(opt.value) ?? 0);
            return (
              <button
                key={opt.value || "all"}
                type="button"
                aria-pressed={categoryFilter === opt.value}
                className={`audit-chip ${categoryFilter === opt.value ? "active" : ""}`}
                onClick={() => setCategoryFilter(opt.value)}
              >
                <span>{opt.label}</span>
                {summary && <small>{count}</small>}
              </button>
            );
          })}
        </div>

        <div className="audit-filter-grid">
          <select
            aria-label="Filter by menu"
            value={menuFilter}
            onChange={(e) => setMenuFilter(e.target.value)}
          >
            <option value="">All menus</option>
            {Object.entries(MENU_LABELS).map(([key, label]) => (
              <option key={key} value={key}>
                Menu: {label}
              </option>
            ))}
          </select>

          <select
            aria-label="Filter by service"
            value={serviceFilter}
            onChange={(e) => setServiceFilter(e.target.value)}
          >
            <option value="">All services</option>
            {orgServices.map((svc) => (
              <option key={svc.id} value={svc.slug}>
                Service: {svc.displayName}
              </option>
            ))}
          </select>

          <select
            aria-label="Filter by application"
            value={applicationFilter}
            onChange={(e) => setApplicationFilter(e.target.value)}
          >
            <option value="">All applications</option>
            {orgApps.map((app) => (
              <option key={app.id} value={app.id}>
                App: {app.name}
              </option>
            ))}
          </select>

          <select
            aria-label="Filter by tab status"
            value={tabStateFilter}
            onChange={(e) => setTabStateFilter(e.target.value as "" | "live" | "inactive")}
          >
            <option value="">All tab states</option>
            <option value="live">Live tab only</option>
            <option value="inactive">Inactive tab only</option>
          </select>

          <input
            aria-label="Filter by action or text"
            type="search"
            placeholder="Search action, click, app, service..."
            value={searchFilter}
            onChange={(e) => setSearchFilter(e.target.value)}
          />

          {hasActiveFilters && (
            <button
              type="button"
              className="cp-secondary"
              onClick={() => {
                setCategoryFilter("");
                setMenuFilter("");
                setServiceFilter("");
                setApplicationFilter("");
                setTabStateFilter("");
                setSearchFilter("");
              }}
            >
              Clear filters
            </button>
          )}
        </div>

        <div className="key-list" style={{ marginTop: "14px" }}>
          {items.map((item) => (
            <article key={item.id} className="audit-row">
              <div className="key-title">
                <div className="audit-title-group">
                  <span className="pill">{categoryPillLabel(item.category)}</span>
                  <strong className="audit-summary-text">{eventSummaryText(item)}</strong>
                  <code>{item.action}</code>
                </div>
                <small>{new Date(item.createdAt).toLocaleString()}</small>
              </div>
              <div className="key-meta">
                <span>Actor: {item.actorEmail ?? "System"}</span>
                {item.menu && <span>Menu: {MENU_LABELS[item.menu] ?? item.menu}</span>}
                {item.serviceSlug && <span>Service: {item.serviceSlug}</span>}
                {item.applicationName && <span>Application: {item.applicationName}</span>}
                {item.tabState && (
                  <span className={item.tabState === "live" ? "ok" : "bad"}>
                    Tab: {item.tabState === "live" ? "Live" : "Inactive"}
                  </span>
                )}
                {item.durationSeconds !== null && (
                  <span>Duration: {formatDurationWithMinutes(item.durationSeconds)}</span>
                )}
                <span>
                  Resource: {item.resourceType}
                  {item.resourceId ? ` (${item.resourceId})` : ""}
                </span>
                {item.requestId && <span>Request: {item.requestId}</span>}
              </div>
              <pre className="audit-meta">{JSON.stringify(item.metadata)}</pre>
            </article>
          ))}
          {!loading && !items.length && (
            <p className="cp-empty">No audit events matched the current filters.</p>
          )}
        </div>
        {nextBeforeId && (
          <div className="cp-pagination">
            <button
              type="button"
              className="cp-secondary"
              disabled={loading}
              onClick={() => void loadLogs(nextBeforeId)}
            >
              Load older events
            </button>
          </div>
        )}
      </section>
    </div>
  );
}
