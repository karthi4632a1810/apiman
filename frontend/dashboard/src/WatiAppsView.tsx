import { useCallback, useState, type FormEvent } from "react";
import {
  Activity,
  ArrowRight,
  Check,
  ChartSpline,
  ChevronRight,
  CodeXml,
  Eye,
  EyeOff,
  FileText,
  KeyRound,
  MessageCircle,
  Plus,
  RefreshCw,
  X,
} from "lucide-react";
import { changeView, TabIndicator } from "./viewTransition";
import type { AuthSession, OrganizationMembership } from "./auth";
import type { AuditTrackFn } from "./auditTracker";
import type { ControlFailure } from "./controlPlane";
import { listProviderConnections, type ProviderConnectionSummary } from "./providers";
import { createProviderApp, listProviderApps, updateAppPassword } from "./watiAnalytics";
import { gatewayUrl, getEndpoints, sendOperation, type Template } from "./wati";
import { Alert, Clip, Modal, useResource, origin, type App, type Context } from "./WatiControls";
import { Calls } from "./WatiCalls";
import { CallAnalytics } from "./WatiAnalyticsViews";
import { Templates } from "./WatiTemplates";
import { Endpoints } from "./WatiEndpoints";
import "./wati.css";

type Props = {
  session: AuthSession;
  activeOrg: OrganizationMembership;
  onSessionInvalid: () => void;
  onProviders: () => void;
};
const tabs = ["APIs & limits", "Templates", "Analytics", "Call log"] as const;
type Tab = (typeof tabs)[number];

function AppForm({
  org,
  csrf,
  connections,
  app,
  done,
  close,
  expire,
}: {
  org: string;
  csrf: string;
  connections: ProviderConnectionSummary[];
  app?: App;
  done: (app: App) => void;
  close: () => void;
  expire: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ControlFailure>();
  const [visible, setVisible] = useState(false);
  const [password, setPassword] = useState("");
  async function submit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const form = new FormData(e.currentTarget);
    setBusy(true);
    setError(undefined);
    const result = app
      ? await updateAppPassword(org, app.applicationId, csrf, password)
      : await createProviderApp(org, csrf, {
          name: String(form.get("name")).trim(),
          providerSlug: "wati",
          password,
          providerConnectionId: String(form.get("connection")),
        });
    setBusy(false);
    if (!result.ok) return result.code === "UNAUTHENTICATED" ? expire() : setError(result);
    setPassword("");
    if ("slug" in result.data) done(result.data);
    else if (app) done({ ...app, hasPasswordKey: true });
  }
  return (
    <Modal title={app ? "Change application password" : "New WATI application"} close={close} busy={busy}>
      <form onSubmit={submit}>
        {app ? (
          <p>
            This replaces the bearer password for <strong>{app.name}</strong> immediately. The new password
            will work with WATI only.
          </p>
        ) : (
          <>
            <label>
              Application name
              <input name="name" required minLength={2} maxLength={64} placeholder="e.g. HRMS" />
            </label>
            <label>
              WATI connection
              <select name="connection" required>
                {connections.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
            </label>
          </>
        )}
        <label htmlFor="wa-password">Application password</label>
        <div className="wa-pass">
          <input
            id="wa-password"
            type={visible ? "text" : "password"}
            autoComplete="new-password"
            required
            minLength={8}
            maxLength={128}
            pattern="(?!apm_)[!-~]+"
            title="8–128 printable ASCII characters, no spaces or apm_ prefix"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
          <button
            type="button"
            aria-label={visible ? "Hide password" : "Show password"}
            onClick={() => setVisible(!visible)}
          >
            {visible ? <EyeOff /> : <Eye />}
          </button>
        </div>
        <button
          type="button"
          className="wa-link"
          onClick={() => {
            setPassword(
              Array.from(crypto.getRandomValues(new Uint8Array(24)), (byte) =>
                byte.toString(16).padStart(2, "0"),
              ).join(""),
            );
            setVisible(true);
          }}
        >
          Generate strong password
        </button>
        {visible && password && <Clip label="Copy password" value={password} />}
        <p>
          Save this in your app’s secret store before continuing. Use it as the bearer token. You won’t be
          able to read it back.
        </p>
        <Alert
          error={error}
          text={app && error?.code === "CONFLICT" ? "Choose a password this app has never used." : undefined}
        />
        <button className="wa-primary" disabled={busy}>
          {busy ? "Saving…" : app ? "Replace password" : "Create application"}
        </button>
      </form>
    </Modal>
  );
}

export function WatiAppsView({ session, activeOrg, onSessionInvalid: expire, onProviders }: Props) {
  const org = activeOrg.organizationId;
  const { permissions } = activeOrg;
  const csrf = session.csrfToken;
  const canManage = permissions.includes("applications:manage") && permissions.includes("api_keys:manage");
  const [selected, setSelected] = useState("");
  const [chooser, setChooser] = useState<"new" | "password">();
  const [search, setSearch] = useState("");
  const [notice, setNotice] = useState("");
  const load = useCallback(async () => {
    const [apps, conns] = await Promise.all([listProviderApps(org), listProviderConnections(org, "wati")]);
    if (!apps.ok) return apps;
    if (!conns.ok) return conns;
    return {
      ok: true as const,
      data: {
        apps: apps.data,
        connections: conns.data.filter((c) => c.providerSlug === "wati" && c.status === "active"),
      },
    };
  }, [org]);
  const { data, error, loading, reload } = useResource(load, expire, true);
  const assignments = data?.apps ?? [];
  const apps = [...new Map(assignments.map((a) => [a.applicationId, a])).values()];
  const shown = apps.filter((a) => (a.name + " " + a.slug).toLowerCase().includes(search.toLowerCase()));
  const app = apps.find((a) => a.applicationId === selected) ?? apps[0];
  const connections = data?.connections ?? [];
  function choose(id: string) {
    setSelected(id);
    setNotice("");
  }
  return (
    <section className="wa" aria-label="WATI applications">
      <div className="wa-row wa-title">
        <div className="wa-brand">
          <MessageCircle />
          <div>
            <h1>WhatsApp via WATI</h1>
            <p>Manage how your applications use WhatsApp.</p>
          </div>
        </div>
        <div className="wa-actions">
          <button
            className="wa-icon"
            disabled={loading}
            aria-label="Refresh applications"
            title="Refresh applications"
            onClick={reload}
          >
            <RefreshCw />
          </button>
          {canManage && connections.length > 0 && (
            <button className="wa-primary" onClick={() => setChooser("new")}>
              <Plus />
              New application
            </button>
          )}
          {data && !connections.length && (
            <button className="wa-primary" onClick={onProviders}>
              Open services
              <ArrowRight />
            </button>
          )}
        </div>
      </div>
      <Alert error={error} />
      {notice && (
        <div className="wa-notice" role="status">
          <Check />
          {notice}
          <button className="wa-icon" onClick={() => setNotice("")} aria-label="Dismiss">
            <X />
          </button>
        </div>
      )}
      {loading && (
        <p className="wa-empty" role="status">
          Loading applications…
        </p>
      )}
      {data && !app && (
        <div className="wa-empty">
          <MessageCircle />
          <h2>{connections.length ? "Create your first WhatsApp application" : "Connect WATI first"}</h2>
          <p>
            {!connections.length
              ? "WATI service connection is not configured yet. Ask your administrator to configure it."
              : canManage
                ? "Choose New application, enter its name and password, then pick an API or template."
                : "Ask an administrator to connect an application."}
          </p>
        </div>
      )}
      {app && (
        <div className="wa-layout">
          <aside>
            <div className="wa-row">
              <h2>Applications</h2>
              <span>{apps.length}</span>
            </div>
            {apps.length > 5 && (
              <input
                type="search"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="Find an app"
                aria-label="Find an app"
              />
            )}
            <div className="wa-rail">
              {shown.map((a) => (
                <button
                  key={a.applicationId}
                  aria-pressed={a.applicationId === app.applicationId}
                  onClick={() => choose(a.applicationId)}
                >
                  <span className="wa-avatar">{a.name.slice(0, 2).toUpperCase()}</span>
                  <span>
                    <strong>{a.name}</strong>
                    <small>
                      {a.totalCalls.toLocaleString()} {a.totalCalls === 1 ? "call" : "calls"} total
                      {a.failedCalls > 0 && <em> · {a.failedCalls} failed</em>}
                    </small>
                  </span>
                  <ChevronRight />
                </button>
              ))}
              {!shown.length && <p>No matching applications</p>}
            </div>
            <select
              className="wa-mobile"
              aria-label="Select application"
              value={app.applicationId}
              onChange={(e) => choose(e.target.value)}
            >
              {apps.map((a) => (
                <option key={a.applicationId} value={a.applicationId}>
                  {a.name} · {a.totalCalls.toLocaleString()} total
                </option>
              ))}
            </select>
          </aside>
          <Workspace
            key={app.applicationId}
            context={{ app, org, csrf, permissions, expire, updateTotals: reload }}
            assignments={assignments.filter((a) => a.applicationId === app.applicationId)}
            password={canManage ? () => setChooser("password") : undefined}
          />
        </div>
      )}
      {chooser && (
        <AppForm
          {...{ org, csrf, connections, expire }}
          app={chooser === "password" ? app : undefined}
          close={() => setChooser(undefined)}
          done={(a) => {
            setSelected(a.applicationId);
            setChooser(undefined);
            setSearch("");
            setNotice(
              chooser === "new"
                ? "Application created. Choose an API below to get started."
                : "Password updated.",
            );
            reload();
          }}
        />
      )}
    </section>
  );
}

export function WatiApplicationWorkspace({
  context,
  assignments,
  password,
  onTrack,
}: {
  context: Context;
  assignments: App[];
  password?: () => void;
  onTrack?: AuditTrackFn;
}) {
  return (
    <section className="wa wa-embedded" aria-label={`${context.app.name} WATI workspace`}>
      <Workspace context={context} assignments={assignments} password={password} onTrack={onTrack} />
    </section>
  );
}

function Workspace({
  context,
  assignments,
  password,
  onTrack,
}: {
  context: Context;
  assignments: App[];
  password?: () => void;
  onTrack?: AuditTrackFn;
}) {
  const [connection, setConnection] = useState(context.app.providerConnectionId);
  const app = assignments.find((a) => a.providerConnectionId === connection) ?? context.app;
  const ctx = { ...context, app };
  const { org, expire } = ctx;
  const [tab, setTab] = useState<Tab>("APIs & limits");
  const [templateApi, setTemplateApi] = useState(sendOperation);
  const [template, setTemplate] = useState<Template>();
  const [operation, setOperation] = useState("");
  const load = useCallback(() => getEndpoints(org, app.applicationId), [org, app.applicationId]);
  const catalog = useResource(load, expire);
  const active = app.status === "active" && app.connectionStatus === "active";
  const base = gatewayUrl(origin, app);

  function openTab(next: Tab, prepare: () => void) {
    if (next === tab) {
      prepare();
      return;
    }
    changeView("tab", () => {
      prepare();
      setTab(next);
    });
  }

  return (
    <article className="wa-work">
      <div className="wa-summary">
        <div className="wa-row">
          <div className="wa-actions">
            <h2>{app.name}</h2>
            <span className={active ? "wa-ok" : "wa-bad"}>
              {active ? "Active" : app.status !== "active" ? app.status : app.connectionStatus}
            </span>
          </div>
          <div className="wa-actions">
            {assignments.length === 1 ? (
              <span>{app.connectionName}</span>
            ) : (
              <select
                aria-label="WATI connection"
                value={connection}
                onChange={(e) => {
                  setConnection(e.target.value);
                  setTemplate(undefined);
                }}
              >
                {assignments.map((a) => (
                  <option key={a.providerConnectionId} value={a.providerConnectionId}>
                    {a.connectionName}
                  </option>
                ))}
              </select>
            )}
            {password && (
              <button className="wa-link" onClick={password}>
                <KeyRound />
                {app.hasPasswordKey ? "Change password" : "Set password"}
              </button>
            )}
          </div>
        </div>
        <div className="wa-base">
          <code>{base}</code>
          <Clip label="Copy base URL" value={base} />
        </div>
        {!active && <p>Routing is disabled for this application or connection.</p>}
      </div>
      <div className="wa-tabs">
        {tabs
          .filter((t) => (t !== "Analytics" && t !== "Call log") || ctx.permissions.includes("usage:read"))
          .map((t) => (
            <button
              key={t}
              aria-label={t === "Analytics" ? "WATI analytics" : undefined}
              aria-pressed={tab === t}
              onClick={() => {
                openTab(t, () => {
                  if (t === "Templates") setTemplateApi(sendOperation);
                  setOperation("");
                  if (t === "APIs & limits") catalog.reload();
                });
                onTrack?.({
                  eventType: "action_click",
                  serviceSlug: "wati",
                  applicationId: app.applicationId,
                  actionLabel: `Opened WATI ${t}`,
                });
              }}
            >
              {t === "APIs & limits" ? (
                <CodeXml />
              ) : t === "Templates" ? (
                <FileText />
              ) : t === "Analytics" ? (
                <ChartSpline />
              ) : (
                <Activity />
              )}
              {t}
              {tab === t && <TabIndicator name="wati-tab" />}
            </button>
          ))}
      </div>
      <div className="wa-pane">
        {tab === "Templates" ? (
          <Templates
            key={connection}
            ctx={ctx}
            choose={(t) => {
              openTab("APIs & limits", () => {
                setTemplate(t);
                catalog.reload();
              });
            }}
          />
        ) : tab === "Analytics" ? (
          <CallAnalytics org={org} expire={expire} application={app} watiCatalog={catalog.data ?? []} />
        ) : tab === "Call log" ? (
          <Calls ctx={ctx} initial={operation} catalog={catalog.data ?? []} assignments={assignments} />
        ) : catalog.loading ? (
          <p className="wa-empty">Loading endpoints…</p>
        ) : catalog.error ? (
          <>
            <Alert error={catalog.error} />
            <button className="wa-link" onClick={catalog.reload}>
              Retry
            </button>
          </>
        ) : (
          <Endpoints
            ctx={ctx}
            items={catalog.data ?? []}
            template={template}
            templateApi={templateApi}
            pick={(id) => openTab("Templates", () => setTemplateApi(id))}
            refresh={catalog.reload}
            logs={(id) => openTab("Call log", () => setOperation(id))}
          />
        )}
      </div>
    </article>
  );
}
