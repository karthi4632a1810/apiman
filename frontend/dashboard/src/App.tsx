import { Assistant } from "./Assistant";
import { GlobalTooltip } from "./GlobalTooltip";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  Activity,
  BookOpen,
  ChevronDown,
  CircleAlert,
  KeyRound,
  Layers3,
  LogOut,
  PlugZap,
  RefreshCw,
  ScrollText,
  Trash2,
} from "lucide-react";
import iconUrl from "./assets/icon.png";
import logoUrl from "./assets/logo.png";
import { useAuditActivity } from "./auditTracker";
import type { AuditMenu } from "./controlPlane";
import { ApplicationsView, AuditView } from "./ControlPlaneViews";
import { DocsView } from "./DocsView";
import { TrashView } from "./TrashView";
import { LoginView } from "./LoginView";
import { ProvidersView } from "./ProvidersView";
import { LiveSync } from "./LiveSync";
import { AnalyticsView } from "./WatiAnalyticsViews";
import { ApplicationTraffic } from "./ApplicationTraffic";
import { useAuth } from "./useAuth";
import { applyServiceTheme } from "./useTheme";
import { ThemeToggle } from "./ThemeToggle";
import { clearAnalyticsCache } from "./watiAnalytics";

type Tab = AuditMenu | "trash";

export default function App() {
  const auth = useAuth();
  const [tab, setTab] = useState<Tab>("overview");
  const tabsRef = useRef<HTMLDivElement>(null);
  const gliderRef = useRef<HTMLSpanElement>(null);
  const isAuthenticated = auth.status === "authenticated" && auth.session !== null;
  const adminMode = new URLSearchParams(window.location.search).get("admin") === "1";

  const session = auth.session;
  const activeOrg = session
    ? (session.organizations.find((org) => org.organizationId === session.activeOrganizationId) ??
      session.organizations[0])
    : undefined;
  const canViewApps = activeOrg?.permissions.includes("applications:read") ?? false;
  const canViewProviders = activeOrg?.permissions.includes("providers:read") ?? false;
  const canViewAnalytics = activeOrg?.permissions.includes("usage:read") ?? false;
  const canViewAudit = activeOrg?.permissions.includes("audit:read") ?? false;
  const sections = [
    { id: "overview", label: "Overview", Icon: Activity, enabled: true },
    { id: "applications", label: "Applications", Icon: KeyRound, enabled: canViewApps },
    { id: "services", label: "Services", Icon: PlugZap, enabled: canViewProviders },
    { id: "analytics", label: "Analytics", Icon: Layers3, enabled: canViewAnalytics },
    { id: "docs", label: "Docs", Icon: BookOpen, enabled: true },
    { id: "audit", label: "Audit", Icon: ScrollText, enabled: canViewAudit },
    { id: "trash", label: "Trash", Icon: Trash2, enabled: adminMode && canViewApps },
  ] as const;
  const visibleSections = sections.filter((section) => section.enabled);
  const currentTab = visibleSections.find((section) => section.id === tab)?.id ?? "overview";
  const [tabThemes, setTabThemes] = useState<Partial<Record<Tab, string>>>({});
  const setTabTheme = useCallback((forTab: Tab, slug: string) => {
    setTabThemes((prev) => (prev[forTab] === slug ? prev : { ...prev, [forTab]: slug }));
  }, []);
  const activeServiceTheme = isAuthenticated ? (tabThemes[currentTab] ?? "") : "";
  useLayoutEffect(() => {
    applyServiceTheme(activeServiceTheme);
  }, [activeServiceTheme]);
  useEffect(() => {
    function onTheme(event: Event) {
      const slug = (event as CustomEvent<{ service?: string }>).detail?.service ?? "";
      setTabTheme(currentTab, slug);
    }
    window.addEventListener("apiman-theme", onTheme);
    return () => window.removeEventListener("apiman-theme", onTheme);
  }, [currentTab, setTabTheme]);

  const { tabState, track, flushSessionEnd, activitySeq } = useAuditActivity({
    organizationId: activeOrg?.organizationId,
    csrfToken: session?.csrfToken,
    menu: currentTab === "trash" ? "applications" : currentTab,
    enabled: isAuthenticated && Boolean(activeOrg?.organizationId),
  });

  // Liquid tab switch: slide a glass gradient pill under the active workspace tab.
  useLayoutEffect(() => {
    const host = tabsRef.current;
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
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(measure) : null;
    observer?.observe(host);
    const frame = requestAnimationFrame(measure);
    return () => {
      window.removeEventListener("resize", measure);
      observer?.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [currentTab, auth.session]);

  // Subtle ripple & settle effect on tab switches.
  useEffect(() => {
    const el = gliderRef.current;
    if (!el) return;
    el.classList.remove("is-drop");
    void el.offsetWidth;
    el.classList.add("is-drop");
  }, [currentTab]);

  if (auth.status === "loading") {
    return (
      <main className="auth-shell">
        <section className="auth-card" aria-busy="true">
          <div className="auth-brand">
            <div className="auth-badge" aria-hidden>
              <img src={iconUrl} alt="" />
            </div>
            <div>
              <p className="auth-eyebrow">APIMAN Control Plane</p>
              <h1>Checking session…</h1>
            </div>
          </div>
          <p className="auth-subtitle">Verifying your management session with the API.</p>
        </section>
      </main>
    );
  }

  if (auth.status === "unavailable") {
    return (
      <main className="auth-shell">
        <section className="auth-card">
          <div className="auth-brand">
            <div className="auth-badge" aria-hidden>
              <img src={iconUrl} alt="" />
            </div>
            <div>
              <p className="auth-eyebrow">APIMAN Control Plane</p>
              <h1>Management API unavailable</h1>
            </div>
          </div>
          <div className="auth-alert" role="alert">
            <CircleAlert size={16} aria-hidden />
            <div>
              <p>{auth.error?.message ?? "Could not reach the management API."}</p>
              {auth.error?.requestId && (
                <small className="auth-request-id">Request ID: {auth.error.requestId}</small>
              )}
            </div>
          </div>
          <button type="button" className="auth-submit" onClick={auth.retrySessionCheck}>
            <RefreshCw size={16} aria-hidden />
            Retry connection
          </button>
        </section>
      </main>
    );
  }

  if (!isAuthenticated || !session) {
    return (
      <LoginView
        busy={auth.busy}
        error={auth.error}
        notice={auth.notice}
        onLogin={auth.login}
      />
    );
  }

  return (
    <>
      <main className="wrap" id="overview">
        <header className="session-bar" aria-label="Signed-in operator and navigation">
          <a
            className="session-logo"
            href="#overview"
            onClick={() => setTab("overview")}
            aria-label="APIMAN Overview"
          >
            <img className="brand-logo" src={logoUrl} alt="APIMAN" />
            {activeOrg && canViewAnalytics && <LiveSync key={activeOrg.organizationId} org={activeOrg.organizationId} />}
          </a>

          <nav className="workspace-nav" ref={tabsRef} aria-label="Control plane sections">
            <span className="workspace-nav-glider" ref={gliderRef} aria-hidden />
            {visibleSections.map(({ id, label, Icon }) => (
              <button
                key={id}
                type="button"
                className={currentTab === id ? "active" : ""}
                aria-label={label}
                title={label}
                aria-current={currentTab === id ? "page" : undefined}
                onClick={() => setTab(id)}
              >
                <Icon size={18} aria-hidden />
              </button>
            ))}
          </nav>

          <div className="session-actions">
            {session.organizations.length > 1 && (
              <div className="select">
                <select
                  aria-label="Active organization"
                  disabled={auth.busy}
                  value={activeOrg?.organizationId ?? ""}
                  onChange={(event) => void auth.switchOrganization(event.target.value)}
                >
                  {session.organizations.map((org) => (
                    <option key={org.organizationId} value={org.organizationId}>
                      {org.organizationName} ({org.roleLabel})
                    </option>
                  ))}
                </select>
                <ChevronDown size={14} aria-hidden />
              </div>
            )}
            <ThemeToggle />
            <button
              type="button"
              className="signout"
              disabled={auth.busy}
              onClick={() => {
                flushSessionEnd();
                clearAnalyticsCache();
                void auth.logout();
              }}
            >
              <LogOut size={15} aria-hidden />
              {auth.busy ? "Signing out…" : "Sign out"}
            </button>
          </div>
        </header>

        {auth.error && (
          <div className="auth-alert session-alert" role="alert">
            <CircleAlert size={16} aria-hidden />
            <div>
              <p>{auth.error.message}</p>
              {auth.error.requestId && (
                <small className="auth-request-id">Request ID: {auth.error.requestId}</small>
              )}
            </div>
          </div>
        )}

        {/* Keep every section mounted and load each one once in the background. */}
        <div className="view-stage">
          <div className="view-pane" hidden={currentTab !== "overview"}>
            {activeOrg && canViewApps && canViewAnalytics ? (
              <ApplicationTraffic
                key={activeOrg.organizationId}
                org={activeOrg.organizationId}
                active={currentTab === "overview"}
                expire={auth.handleSessionExpired}
                onServiceThemeChange={(slug) => setTabTheme("overview", slug)}
              />
            ) : (
              <div className="intro cp-intro">
                <div>
                  <h1>Overview</h1>
                  <p className="cp-lead">Select an available workspace section from the header menu.</p>
                </div>
              </div>
            )}
          </div>

          {activeOrg && canViewApps && (
            <div className="view-pane" hidden={currentTab !== "applications"}>
              <ApplicationsView
                session={session}
                activeOrg={activeOrg}
                active={currentTab === "applications"}
                admin={adminMode}
                onSessionInvalid={auth.handleSessionExpired}
                onTrack={track}
                onServiceThemeChange={(slug) => setTabTheme("applications", slug)}
              />
            </div>
          )}

          {activeOrg && canViewApps && adminMode && (
            <div className="view-pane" hidden={currentTab !== "trash"}>
              <TrashView
                session={session}
                activeOrg={activeOrg}
                active={currentTab === "trash"}
                onSessionInvalid={auth.handleSessionExpired}
              />
            </div>
          )}

          {activeOrg && canViewProviders && (
            <div className="view-pane" hidden={currentTab !== "services"}>
              <ProvidersView
                session={session}
                activeOrg={activeOrg}
                active={currentTab === "services"}
                onSessionInvalid={auth.handleSessionExpired}
                onTrack={track}
                onServiceThemeChange={(slug) => setTabTheme("services", slug)}
              />
            </div>
          )}

          {activeOrg && canViewAnalytics && (
            <div className="view-pane" hidden={currentTab !== "analytics"}>
              <AnalyticsView
                key={activeOrg.organizationId}
                activeOrg={activeOrg}
                active={currentTab === "analytics"}
                onSessionInvalid={auth.handleSessionExpired}
                onServiceThemeChange={(slug) => setTabTheme("analytics", slug)}
              />
            </div>
          )}

          {activeOrg && canViewAudit && (
            <div className="view-pane" hidden={currentTab !== "audit"}>
              <AuditView
                activeOrg={activeOrg}
                tabState={tabState}
                active={currentTab === "audit"}
                activitySeq={activitySeq}
                onSessionInvalid={auth.handleSessionExpired}
              />
            </div>
          )}

          <div className="view-pane" hidden={currentTab !== "docs"}>
            <DocsView
              activeOrg={activeOrg}
              active={currentTab === "docs"}
              onSessionInvalid={auth.handleSessionExpired}
              onTrack={track}
              onServiceThemeChange={(slug) => setTabTheme("docs", slug)}
            />
          </div>
        </div>
      </main>
      {session && activeOrg && canViewAnalytics && <Assistant key={session.user.id+activeOrg.organizationId} user={session.user.id} org={activeOrg} csrf={session.csrfToken} screen={currentTab} />}
      <GlobalTooltip />
    </>
  );
}
