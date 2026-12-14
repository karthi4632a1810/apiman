import { useCallback, useEffect, useState, type FormEvent } from "react";
import {
  Activity,
  CircleAlert,
  Link2,
  PlugZap,
  Plus,
  RefreshCw,
  RotateCw,
  Trash2,
} from "lucide-react";
import type { AuthSession, OrganizationMembership } from "./auth";
import { listApplications, type ApplicationSummary, type ControlFailure } from "./controlPlane";
import {
  assignAppProviderConnection,
  createProviderConnection,
  listAppProviderConnections,
  listProviderConnections,
  listProviders,
  rotateProviderConnection,
  testProviderConnection,
  unassignAppProviderConnection,
  updateProviderConnection,
  type AppConnectionAssignment,
  type ConnectionTestOutcome,
  type ProviderCatalogItem,
  type ProviderConnectionSummary,
} from "./providers";

export function ProvidersView({
  session,
  activeOrg,
  onSessionInvalid,
}: {
  session: AuthSession;
  activeOrg: OrganizationMembership;
  onSessionInvalid: () => void;
}) {
  const [catalog, setCatalog] = useState<ProviderCatalogItem[]>([]);
  const [connections, setConnections] = useState<ProviderConnectionSummary[]>([]);
  const [apps, setApps] = useState<ApplicationSummary[]>([]);
  const [selectedAppId, setSelectedAppId] = useState<string>("");
  const [assignments, setAssignments] = useState<AppConnectionAssignment[]>([]);
  const [selectedConnToAssign, setSelectedConnToAssign] = useState<string>("");

  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<ControlFailure | null>(null);
  const [testResultByConn, setTestResultByConn] = useState<Record<string, ConnectionTestOutcome>>(
    {},
  );
  const [rotatingConnId, setRotatingConnId] = useState<string | null>(null);
  const [rotateSecret, setRotateSecret] = useState("");

  const [providerSlug, setProviderSlug] = useState("openrouter");
  const [connName, setConnName] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [credential, setCredential] = useState("");

  const canManageProviders = activeOrg.permissions.includes("providers:manage");
  const canReadApps = activeOrg.permissions.includes("applications:read");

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

  const loadAll = useCallback(async () => {
    setLoading(true);
    setFailure(null);
    const [catRes, connRes, appsRes] = await Promise.all([
      listProviders(),
      listProviderConnections(activeOrg.organizationId),
      canReadApps
        ? listApplications(activeOrg.organizationId)
        : Promise.resolve({ ok: true as const, data: [] }),
    ]);
    setLoading(false);
    if (!catRes.ok) return handleFailure(catRes);
    if (!connRes.ok) return handleFailure(connRes);
    if (!appsRes.ok) return handleFailure(appsRes);

    setCatalog(catRes.data);
    setConnections(connRes.data);
    setApps(appsRes.data);

    setSelectedAppId((prev) =>
      prev && appsRes.data.some((a) => a.id === prev) ? prev : (appsRes.data[0]?.id ?? ""),
    );
    setSelectedConnToAssign((prev) =>
      prev && connRes.data.some((c) => c.id === prev) ? prev : (connRes.data[0]?.id ?? ""),
    );
  }, [activeOrg.organizationId, canReadApps, handleFailure]);

  const loadAssignments = useCallback(
    async (applicationId: string) => {
      if (!applicationId || !canReadApps) {
        setAssignments([]);
        return;
      }
      const res = await listAppProviderConnections(activeOrg.organizationId, applicationId);
      if (!res.ok) return handleFailure(res);
      setAssignments(res.data);
    },
    [activeOrg.organizationId, canReadApps, handleFailure],
  );

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  useEffect(() => {
    void loadAssignments(selectedAppId);
  }, [selectedAppId, loadAssignments]);

  async function handleCreateConnection(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setFailure(null);
    const res = await createProviderConnection(
      activeOrg.organizationId,
      {
        providerSlug,
        name: connName.trim(),
        baseUrl: baseUrl.trim() || undefined,
        credential,
      },
      session.csrfToken,
    );
    setBusy(false);
    setCredential("");
    if (!res.ok) return handleFailure(res);
    setConnName("");
    setBaseUrl("");
    await loadAll();
  }

  async function handleToggleStatus(conn: ProviderConnectionSummary) {
    setBusy(true);
    setFailure(null);
    const res = await updateProviderConnection(
      activeOrg.organizationId,
      conn.id,
      { status: conn.status === "active" ? "disabled" : "active" },
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) return handleFailure(res);
    await loadAll();
  }

  async function handleRotateSubmit(event: FormEvent, connectionId: string) {
    event.preventDefault();
    setBusy(true);
    setFailure(null);
    const res = await rotateProviderConnection(
      activeOrg.organizationId,
      connectionId,
      rotateSecret,
      session.csrfToken,
    );
    setBusy(false);
    setRotateSecret("");
    if (!res.ok) return handleFailure(res);
    setRotatingConnId(null);
    await loadAll();
  }

  async function handleTestConnection(conn: ProviderConnectionSummary) {
    setBusy(true);
    setFailure(null);
    const res = await testProviderConnection(activeOrg.organizationId, conn.id, session.csrfToken);
    setBusy(false);
    if (!res.ok) return handleFailure(res);
    setTestResultByConn((prev) => ({ ...prev, [conn.id]: res.data }));
    await loadAll();
  }

  async function handleAssign(event: FormEvent) {
    event.preventDefault();
    if (!selectedAppId || !selectedConnToAssign) return;
    setBusy(true);
    setFailure(null);
    const res = await assignAppProviderConnection(
      activeOrg.organizationId,
      selectedAppId,
      selectedConnToAssign,
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) return handleFailure(res);
    await loadAssignments(selectedAppId);
  }

  async function handleUnassign(connectionId: string) {
    if (!selectedAppId) return;
    setBusy(true);
    setFailure(null);
    const res = await unassignAppProviderConnection(
      activeOrg.organizationId,
      selectedAppId,
      connectionId,
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) return handleFailure(res);
    await loadAssignments(selectedAppId);
  }

  const selectedProvider = catalog.find((p) => p.slug === providerSlug);

  return (
    <div className="cp-section">
      <div className="intro cp-intro">
        <div>
          <h1>Providers &amp; Encrypted Vault</h1>
          <p className="cp-lead">
            Configure upstream provider connections, rotate envelope-encrypted credentials and
            assign connections to applications in {activeOrg.organizationName}.
          </p>
        </div>
        <button type="button" className="cp-secondary" onClick={() => void loadAll()} disabled={loading}>
          <RefreshCw size={15} aria-hidden />
          Refresh
        </button>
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

      <section className="cp-panel catalog-panel" aria-label="Provider catalog">
        <div className="cp-panel-header">
          <h2>Provider catalog</h2>
          <span>{catalog.length} providers</span>
        </div>
        <div className="catalog-grid">
          {catalog.map((provider) => (
            <article key={provider.id} className="catalog-card">
              <div className="key-title">
                <strong>{provider.displayName}</strong>
                <span className="pill">{provider.category}</span>
              </div>
              <small>
                <code>{provider.slug}</code> · {provider.authScheme}
              </small>
              <small className="cp-muted">
                {provider.defaultBaseUrl ?? "Custom upstream URL required"}
              </small>
            </article>
          ))}
        </div>
      </section>

      <div className="cp-grid vault-grid">
        <section className="cp-panel" aria-label="Provider connections">
          <div className="cp-panel-header">
            <h2>
              <PlugZap size={17} aria-hidden /> Connections
            </h2>
            <span>{connections.length} configured</span>
          </div>

          {canManageProviders && (
            <form className="cp-form" onSubmit={handleCreateConnection}>
              <div className="cp-form-row">
                <div className="field">
                  <label htmlFor="conn-provider">Provider</label>
                  <select
                    id="conn-provider"
                    disabled={busy}
                    value={providerSlug}
                    onChange={(e) => setProviderSlug(e.target.value)}
                  >
                    {catalog.map((p) => (
                      <option key={p.id} value={p.slug}>
                        {p.displayName}
                      </option>
                    ))}
                  </select>
                </div>
                <div className="field">
                  <label htmlFor="conn-name">Connection name</label>
                  <input
                    id="conn-name"
                    type="text"
                    required
                    disabled={busy}
                    placeholder="Production Primary"
                    value={connName}
                    onChange={(e) => setConnName(e.target.value)}
                  />
                </div>
              </div>
              <div className="field">
                <label htmlFor="conn-base-url">
                  Base URL {selectedProvider?.defaultBaseUrl ? "(optional override)" : "(required)"}
                </label>
                <input
                  id="conn-base-url"
                  type="url"
                  required={!selectedProvider?.defaultBaseUrl}
                  disabled={busy}
                  placeholder={selectedProvider?.defaultBaseUrl ?? "https://api.example.com"}
                  value={baseUrl}
                  onChange={(e) => setBaseUrl(e.target.value)}
                />
              </div>
              <div className="field">
                <label htmlFor="conn-credential">Upstream credential</label>
                <input
                  id="conn-credential"
                  type="password"
                  required
                  autoComplete="off"
                  disabled={busy}
                  placeholder="Stored encrypted with AES-256-GCM"
                  value={credential}
                  onChange={(e) => setCredential(e.target.value)}
                />
              </div>
              <button type="submit" className="cp-primary" disabled={busy}>
                <Plus size={15} aria-hidden />
                Create connection
              </button>
            </form>
          )}

          <div className="key-list">
            {connections.map((conn) => {
              const latestTest = testResultByConn[conn.id];
              return (
                <article key={conn.id} className="audit-row">
                  <div className="key-title">
                    <div>
                      <strong>{conn.name}</strong>
                      <small className="cp-muted">
                        {" "}
                        · {conn.providerName} (v{conn.credentialVersion}, {conn.encryptionKeyVersion})
                      </small>
                    </div>
                    <span className={`pill ${conn.status === "active" ? "good" : "bad"}`}>
                      {conn.status}
                    </span>
                  </div>
                  <div className="key-meta">
                    <span>{conn.baseUrl ?? "No base URL"}</span>
                    {conn.lastTestStatus && (
                      <span>
                        Last test: {conn.lastTestStatus}
                        {conn.lastTestHttpStatus ? ` (HTTP ${conn.lastTestHttpStatus})` : ""}
                      </span>
                    )}
                  </div>
                  {latestTest && (
                    <div className={`test-outcome ${latestTest.ok ? "good" : "bad"}`}>
                      Probe result: {latestTest.outcome}
                      {latestTest.upstreamStatus ? ` · HTTP ${latestTest.upstreamStatus}` : ""} ·{" "}
                      {latestTest.latencyMs} ms
                    </div>
                  )}
                  {canManageProviders && (
                    <div className="key-actions">
                      <button
                        type="button"
                        className="cp-secondary"
                        disabled={busy || conn.status === "disabled"}
                        onClick={() => void handleTestConnection(conn)}
                      >
                        <Activity size={14} aria-hidden />
                        Test connection
                      </button>
                      <button
                        type="button"
                        className="cp-secondary"
                        disabled={busy}
                        onClick={() => {
                          setRotatingConnId(rotatingConnId === conn.id ? null : conn.id);
                          setRotateSecret("");
                        }}
                      >
                        <RotateCw size={14} aria-hidden />
                        Rotate credential
                      </button>
                      <button
                        type="button"
                        className="cp-secondary"
                        disabled={busy}
                        onClick={() => void handleToggleStatus(conn)}
                      >
                        {conn.status === "active" ? "Disable" : "Enable"}
                      </button>
                    </div>
                  )}
                  {rotatingConnId === conn.id && (
                    <form
                      className="cp-inline-form rotate-form"
                      onSubmit={(e) => void handleRotateSubmit(e, conn.id)}
                    >
                      <input
                        aria-label={`New credential for ${conn.name}`}
                        type="password"
                        required
                        autoComplete="off"
                        disabled={busy}
                        placeholder="New upstream credential"
                        value={rotateSecret}
                        onChange={(e) => setRotateSecret(e.target.value)}
                      />
                      <button type="submit" className="cp-primary" disabled={busy}>
                        Save rotation
                      </button>
                    </form>
                  )}
                </article>
              );
            })}
            {!loading && !connections.length && (
              <p className="cp-empty">No provider connections configured yet.</p>
            )}
          </div>
        </section>

        <section className="cp-panel" aria-label="Application connection assignments">
          <div className="cp-panel-header">
            <h2>
              <Link2 size={17} aria-hidden /> Application assignments
            </h2>
            <span>{assignments.length} assigned</span>
          </div>

          {!apps.length ? (
            <p className="cp-empty">Create an application first to assign provider connections.</p>
          ) : (
            <>
              <div className="field">
                <label htmlFor="assign-app">Application</label>
                <select
                  id="assign-app"
                  value={selectedAppId}
                  onChange={(e) => setSelectedAppId(e.target.value)}
                >
                  {apps.map((app) => (
                    <option key={app.id} value={app.id}>
                      {app.name} ({app.slug})
                    </option>
                  ))}
                </select>
              </div>

              {canManageProviders && connections.length > 0 && (
                <form className="cp-inline-form" onSubmit={handleAssign}>
                  <select
                    aria-label="Connection to assign"
                    disabled={busy}
                    value={selectedConnToAssign}
                    onChange={(e) => setSelectedConnToAssign(e.target.value)}
                  >
                    {connections.map((conn) => (
                      <option key={conn.id} value={conn.id}>
                        {conn.name} ({conn.providerSlug})
                      </option>
                    ))}
                  </select>
                  <button type="submit" className="cp-primary" disabled={busy}>
                    <Plus size={14} aria-hidden />
                    Assign connection
                  </button>
                </form>
              )}

              <div className="key-list">
                {assignments.map((item) => (
                  <article key={item.id} className="key-row">
                    <div className="key-main">
                      <strong>{item.connectionName}</strong>
                      <div className="key-meta">
                        <span>{item.providerName}</span>
                        <span>Connection: {item.connectionStatus}</span>
                      </div>
                    </div>
                    {canManageProviders && (
                      <button
                        type="button"
                        className="cp-danger"
                        disabled={busy}
                        onClick={() => void handleUnassign(item.providerConnectionId)}
                      >
                        <Trash2 size={14} aria-hidden />
                        Unassign
                      </button>
                    )}
                  </article>
                ))}
                {!assignments.length && (
                  <p className="cp-empty">No provider connections assigned to this application.</p>
                )}
              </div>
            </>
          )}
        </section>
      </div>
    </div>
  );
}
