import { useState } from "react";
import {
  Activity,
  Building2,
  Check,
  ChevronDown,
  ChevronRight,
  CircleAlert,
  Clock3,
  Copy,
  Database,
  KeyRound,
  Layers3,
  LogOut,
  Network,
  PlugZap,
  RefreshCw,
  ScrollText,
  Server,
  ShieldCheck,
  UserCheck,
  Users,
} from "lucide-react";
import { ApplicationsView, AuditView, MembersView } from "./ControlPlaneViews";
import { LoginView } from "./LoginView";
import { ProvidersView } from "./ProvidersView";
import { historyLimit, labels, serviceKeys, services } from "./health";
import type { Check as HealthCheck, Round, Service } from "./health";
import { useAuth } from "./useAuth";
import { useHealth } from "./useHealth";

const clock = new Intl.DateTimeFormat(undefined, {
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  hourCycle: "h23",
});
const duration = (check: HealthCheck) => (check.elapsed > 0 ? `${check.elapsed} ms` : "<1 ms");
const tone = (check?: HealthCheck) => (!check ? "pending" : check.result === "ready" ? "good" : "bad");

function Status({ check }: { check?: HealthCheck }) {
  return (
    <span className={`status ${tone(check)}`}>
      <i className="dot" />
      {check ? labels[check.result] : "Checking"}
    </span>
  );
}

function diagnosis(check: HealthCheck) {
  switch (check.result) {
    case "not_ready":
      return check.service === "management-api"
        ? "Check PostgreSQL connectivity, migration history and probe capacity."
        : "The gateway reported it is not ready.";
    case "timeout":
      return "No response within 5 seconds. Check the service and network.";
    case "unavailable":
      return "No readiness result. Check the service and dashboard proxy.";
    case "invalid":
      return "Unexpected readiness response. Check the proxy destination.";
  }
}

function ServicePanel({ service, history }: { service: Service; history: Round[] }) {
  const { name, port, scope } = services[service];
  const Icon = service === "gateway" ? Network : Database;
  const samples = history.map((round) => ({
    time: round.time,
    check: round.checks.find((check) => check.service === service)!,
  }));
  const latest = samples[0]?.check;
  return (
    <article className="service" aria-label={name}>
      <div className="service-heading">
        <div className={`icon ${service}`}>
          <Icon size={23} aria-hidden />
        </div>
        <div>
          <h2>{name}</h2>
          <p>{scope}</p>
        </div>
        <Status check={latest} />
      </div>
      <div className="endpoint">
        <span>GET</span> /health/ready <small>Port {port}</small>
      </div>
      <div className="measurements">
        <div>
          <p>HTTP status</p>
          <strong>{latest?.status ?? "—"}</strong>
        </div>
        <div>
          <p>Response time</p>
          <strong>{latest?.status ? duration(latest) : "—"}</strong>
        </div>
        <div className="samples">
          <p>Last {historyLimit} checks</p>
          <div className="track" aria-hidden>
            {Array.from({ length: historyLimit }, (_, i) => {
              const sample = samples[historyLimit - 1 - i];
              return (
                <i
                  key={i}
                  className={tone(sample?.check)}
                  title={
                    sample
                      ? `${clock.format(sample.time)} · ${labels[sample.check.result]}`
                      : "No sample"
                  }
                />
              );
            })}
          </div>
        </div>
      </div>
      {latest && latest.result !== "ready" && <p className="diagnosis">{diagnosis(latest)}</p>}
    </article>
  );
}

function Identifier({ label, value }: { label: string; value?: string }) {
  const [feedback, setFeedback] = useState("");
  async function copy() {
    if (!value) return;
    try {
      await navigator.clipboard.writeText(value);
      setFeedback("Copied");
    } catch {
      setFeedback("Select the ID to copy it manually.");
    }
  }
  return (
    <div className="identifier">
      <span>{label}</span>
      <div>
        <code>{value ?? "Unavailable"}</code>
        {value && (
          <button onClick={copy} aria-label={`Copy ${label.toLowerCase()}`}>
            {feedback === "Copied" ? <Check size={15} /> : <Copy size={15} />}
          </button>
        )}
      </div>
      <small role="status">{feedback}</small>
    </div>
  );
}

function CheckHistory({ history, checking }: { history: Round[]; checking: boolean }) {
  const [service, setService] = useState("all");
  const [issuesOnly, setIssuesOnly] = useState(false);
  const rows = history.flatMap(({ time, checks }) =>
    checks
      .filter((check) => service === "all" || check.service === service)
      .filter((check) => !issuesOnly || check.result !== "ready")
      .map((check) => ({ time, check })),
  );

  return (
    <section id="history" aria-labelledby="history-title">
      <div className="history-heading">
        <h2 id="history-title">Check history</h2>
        <div className="filters">
          <label>
            <input
              type="checkbox"
              checked={issuesOnly}
              onChange={(e) => setIssuesOnly(e.target.checked)}
            />{" "}
            Issues only
          </label>
          <div className="select">
            <select
              aria-label="Filter by service"
              value={service}
              onChange={(e) => setService(e.target.value)}
            >
              <option value="all">All services</option>
              {serviceKeys.map((key) => (
                <option key={key} value={key}>
                  {services[key].name}
                </option>
              ))}
            </select>
            <ChevronDown size={14} aria-hidden />
          </div>
        </div>
      </div>
      <div className="history-table">
        <div className="row headings" aria-hidden>
          <span>Time</span>
          <span>Service</span>
          <span>Readiness</span>
          <span>HTTP</span>
          <span>Response time</span>
          <span>Request ID</span>
        </div>
        {rows.map(({ time, check }) => (
          <details key={time + check.service}>
            <summary className="row">
              <time dateTime={new Date(time).toISOString()} title={new Date(time).toLocaleString()}>
                {clock.format(time)}
              </time>
              <span className="name">{services[check.service].name}</span>
              <Status check={check} />
              <code className="http">{check.status ?? "—"}</code>
              <span className="timing">
                {check.status && <span className="mobile-status">HTTP {check.status} · </span>}
                {check.status ? duration(check) : "—"}
              </span>
              <code className="short-id">
                {check.requestId ? check.requestId.slice(0, 8) + "…" : "—"}
              </code>
              <ChevronRight size={16} aria-hidden />
            </summary>
            <div className="expanded">
              <Identifier label="Request ID" value={check.requestId} />
              <Identifier label="Correlation ID" value={check.correlationId} />
              <p>
                {diagnosis(check) ||
                  `GET /health/ready on port ${services[check.service].port} returned HTTP ${check.status} in ${duration(check)}.`}
              </p>
            </div>
          </details>
        ))}
        {!rows.length && (
          <p className="empty">
            {!history.length
              ? checking
                ? "Checking both services…"
                : "Run a check to see results."
              : "No issues in the selected checks."}
          </p>
        )}
      </div>
      <div className="history-caption">
        <Clock3 size={14} aria-hidden />
        Last {historyLimit} checks per service in this tab. Reloading clears history.
      </div>
    </section>
  );
}

type Tab = "overview" | "applications" | "providers" | "members" | "audit";

export default function App() {
  const auth = useAuth();
  const [tab, setTab] = useState<Tab>("overview");
  const isAuthenticated = auth.status === "authenticated" && auth.session !== null;
  const { history, checking, failed, automatic, setAutomatic, refresh } = useHealth(isAuthenticated);

  if (auth.status === "loading") {
    return (
      <main className="auth-shell">
        <section className="auth-card" aria-busy="true">
          <div className="auth-brand">
            <div className="auth-badge" aria-hidden>
              <Layers3 size={22} />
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
              <Layers3 size={22} />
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

  if (!isAuthenticated || !auth.session) {
    return (
      <LoginView
        busy={auth.busy}
        error={auth.error}
        notice={auth.notice}
        onLogin={auth.login}
      />
    );
  }

  const session = auth.session;
  const activeOrg =
    session.organizations.find((org) => org.organizationId === session.activeOrganizationId) ??
    session.organizations[0];
  const canViewApps = activeOrg?.permissions.includes("applications:read") ?? false;
  const canViewProviders = activeOrg?.permissions.includes("providers:read") ?? false;
  const canViewMembers =
    (activeOrg?.permissions.includes("members:read") ?? false) ||
    session.user.platformRole === "super_admin";
  const canViewAudit = activeOrg?.permissions.includes("audit:read") ?? false;
  const currentTab: Tab =
    (tab === "applications" && canViewApps) ||
    (tab === "providers" && canViewProviders) ||
    (tab === "members" && canViewMembers) ||
    (tab === "audit" && canViewAudit)
      ? tab
      : "overview";
  const latest = history[0];
  const count = latest?.checks.filter((c) => c.result === "ready").length;
  const environment = latest?.checks.find((c) => c.service === "gateway")?.environment;
  const summary = failed
    ? "Check failed. Retry to update these results."
    : !latest
      ? "Checking readiness…"
      : count === 2
        ? "Both services ready"
        : count === 1
          ? "1 service needs attention"
          : "Neither service is ready";

  return (
    <>
      <header className="site-header" id="overview">
        <div className="wrap header-inner">
          <a className="brand" href="#overview">
            <Layers3 size={25} aria-hidden />
            APIMAN
          </a>
          <nav aria-label="Dashboard">
            <a href="#overview">
              <Activity size={16} aria-hidden /> Overview
            </a>
            <a href="#history">
              <Clock3 size={16} aria-hidden /> Check history
            </a>
          </nav>
          <div className="header-meta">
            <span className="environment" title="Environment reported by the gateway">
              <Server size={15} aria-hidden />
              {environment ?? "Environment unknown"}
            </span>
            <button
              type="button"
              className="signout"
              disabled={auth.busy}
              onClick={auth.logout}
            >
              <LogOut size={15} aria-hidden />
              {auth.busy ? "Signing out…" : "Sign out"}
            </button>
          </div>
        </div>
      </header>
      <main className="wrap">
        <section className="session-bar" aria-label="Signed-in operator">
          <div className="session-user">
            <UserCheck size={17} aria-hidden />
            <div>
              <strong>{session.user.displayName}</strong>
              <span>{session.user.email}</span>
            </div>
          </div>
          <div className="session-roles">
            {session.user.platformRole === "super_admin" && (
              <span className="role-pill platform">
                <ShieldCheck size={14} aria-hidden />
                Super Admin
              </span>
            )}
            {activeOrg && (
              <span className="role-pill org">
                <Building2 size={14} aria-hidden />
                {activeOrg.organizationName} · {activeOrg.roleLabel}
              </span>
            )}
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
          </div>
        </section>

        <nav className="workspace-nav" aria-label="Control plane sections">
          <button
            type="button"
            className={currentTab === "overview" ? "active" : ""}
            onClick={() => setTab("overview")}
          >
            <Activity size={15} aria-hidden /> Overview
          </button>
          {canViewApps && (
            <button
              type="button"
              className={currentTab === "applications" ? "active" : ""}
              onClick={() => setTab("applications")}
            >
              <KeyRound size={15} aria-hidden /> Applications &amp; Keys
            </button>
          )}
          {canViewProviders && (
            <button
              type="button"
              className={currentTab === "providers" ? "active" : ""}
              onClick={() => setTab("providers")}
            >
              <PlugZap size={15} aria-hidden /> Providers
            </button>
          )}
          {canViewMembers && (
            <button
              type="button"
              className={currentTab === "members" ? "active" : ""}
              onClick={() => setTab("members")}
            >
              <Users size={15} aria-hidden /> Members
            </button>
          )}
          {canViewAudit && (
            <button
              type="button"
              className={currentTab === "audit" ? "active" : ""}
              onClick={() => setTab("audit")}
            >
              <ScrollText size={15} aria-hidden /> Audit
            </button>
          )}
        </nav>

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

        {currentTab === "overview" && (
          <>
            <div className="intro">
              <div>
                <h1>Service health</h1>
                <div className="summary" role="status">
                  <span className={failed || (latest && count !== 2) ? "bad" : latest ? "good" : "pending"}>
                    {failed || (latest && count !== 2) ? (
                      <CircleAlert size={16} aria-hidden />
                    ) : (
                      <i className="dot" />
                    )}
                    {summary}
                  </span>
                  {latest && <span>Checked at {clock.format(latest.time)}</span>}
                </div>
              </div>
              <div className="actions">
                <button
                  className="auto"
                  role="switch"
                  aria-checked={automatic}
                  aria-label="Auto-refresh every 30 seconds"
                  onClick={() => setAutomatic(!automatic)}
                >
                  <span aria-hidden /> Auto-refresh · 30s
                </button>
                <button className="refresh" onClick={refresh} disabled={checking}>
                  <RefreshCw size={16} aria-hidden />
                  {checking ? "Checking…" : "Check now"}
                </button>
              </div>
            </div>
            <div className="services" aria-busy={checking}>
              {serviceKeys.map((key) => (
                <ServicePanel key={key} service={key} history={history} />
              ))}
            </div>
            <CheckHistory history={history} checking={checking} />
          </>
        )}

        {currentTab === "applications" && activeOrg && (
          <ApplicationsView
            session={session}
            activeOrg={activeOrg}
            onSessionInvalid={auth.handleSessionExpired}
          />
        )}

        {currentTab === "providers" && activeOrg && (
          <ProvidersView
            session={session}
            activeOrg={activeOrg}
            onSessionInvalid={auth.handleSessionExpired}
          />
        )}

        {currentTab === "members" && activeOrg && (
          <MembersView
            session={session}
            activeOrg={activeOrg}
            onSessionInvalid={auth.handleSessionExpired}
            onOrganizationsChanged={async () => {
              await auth.refreshSession();
            }}
          />
        )}

        {currentTab === "audit" && activeOrg && (
          <AuditView activeOrg={activeOrg} onSessionInvalid={auth.handleSessionExpired} />
        )}

        <footer>
          Checks measure browser round trips to the readiness endpoints. The usage worker has no health
          endpoint.
        </footer>
      </main>
    </>
  );
}
