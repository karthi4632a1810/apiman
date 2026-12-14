import { useCallback, useEffect, useState, type FormEvent } from "react";
import {
  Check,
  CircleAlert,
  Copy,
  KeyRound,
  Plus,
  RefreshCw,
  RotateCw,
  ScrollText,
  ShieldAlert,
  Users,
} from "lucide-react";
import type { AuthSession, OrganizationMembership, OrganizationRole } from "./auth";
import {
  addMember,
  createApplication,
  createEnvironment,
  createOrganization,
  issueApiKey,
  listApiKeys,
  listApplications,
  listAuditLogs,
  listMembers,
  revokeApiKey,
  rotateApiKey,
  updateEnvironmentStatus,
  updateMember,
  type ApiKeySummary,
  type ApplicationSummary,
  type AuditLogItem,
  type ControlFailure,
  type EnvironmentSummary,
  type MemberItem,
} from "./controlPlane";

type OneTimeSecret = {
  keyName: string;
  keyPrefix: string;
  secret: string;
};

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

function OneTimeKeyBanner({
  revealed,
  onDismiss,
}: {
  revealed: OneTimeSecret;
  onDismiss: () => void;
}) {
  const [copied, setCopied] = useState(false);

  async function copySecret() {
    try {
      await navigator.clipboard.writeText(revealed.secret);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  }

  return (
    <section className="secret-banner" aria-label="Generated API key">
      <div className="secret-header">
        <div>
          <strong>One-time API key for {revealed.keyName}</strong>
          <p>
            Copy this key now. APIMAN stores only a cryptographic hash and will not display it
            again.
          </p>
        </div>
        <button type="button" className="cp-secondary" onClick={onDismiss}>
          Dismiss
        </button>
      </div>
      <div className="secret-box">
        <code>{revealed.secret}</code>
        <button type="button" className="cp-primary" onClick={() => void copySecret()}>
          {copied ? <Check size={15} aria-hidden /> : <Copy size={15} aria-hidden />}
          {copied ? "Copied" : "Copy key"}
        </button>
      </div>
    </section>
  );
}

export function ApplicationsView({
  session,
  activeOrg,
  onSessionInvalid,
}: {
  session: AuthSession;
  activeOrg: OrganizationMembership;
  onSessionInvalid: () => void;
}) {
  const [apps, setApps] = useState<ApplicationSummary[]>([]);
  const [selectedAppId, setSelectedAppId] = useState<string | null>(null);
  const [keys, setKeys] = useState<ApiKeySummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<ControlFailure | null>(null);
  const [revealed, setRevealed] = useState<OneTimeSecret | null>(null);

  const [appName, setAppName] = useState("");
  const [appSlug, setAppSlug] = useState("");
  const [appDescription, setAppDescription] = useState("");

  const [envName, setEnvName] = useState<EnvironmentSummary["name"]>("production");
  const [keyEnvId, setKeyEnvId] = useState("");
  const [keyName, setKeyName] = useState("");
  const [keyScopes, setKeyScopes] = useState("proxy:wati, chat:completions");
  const [keyExpiryDays, setKeyExpiryDays] = useState("90");

  const canManageApps = activeOrg.permissions.includes("applications:manage");
  const canReadKeys = activeOrg.permissions.includes("api_keys:read");
  const canManageKeys = activeOrg.permissions.includes("api_keys:manage");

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
    const res = await listApplications(activeOrg.organizationId);
    setLoading(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    setApps(res.data);
    setSelectedAppId((prev) =>
      prev && res.data.some((a) => a.id === prev) ? prev : (res.data[0]?.id ?? null),
    );
  }, [activeOrg.organizationId, handleFailure]);

  const loadKeys = useCallback(
    async (applicationId: string) => {
      if (!canReadKeys) {
        setKeys([]);
        return;
      }
      const res = await listApiKeys(activeOrg.organizationId, applicationId);
      if (!res.ok) {
        handleFailure(res);
        return;
      }
      setKeys(res.data);
    },
    [activeOrg.organizationId, canReadKeys, handleFailure],
  );

  useEffect(() => {
    setRevealed(null);
    void loadApps();
  }, [loadApps]);

  const selectedApp = apps.find((a) => a.id === selectedAppId) ?? null;

  useEffect(() => {
    if (!selectedApp) {
      setKeys([]);
      setKeyEnvId("");
      return;
    }
    const firstActiveEnv =
      selectedApp.environments.find((e) => e.status === "active") ?? selectedApp.environments[0];
    setKeyEnvId((prev) =>
      prev && selectedApp.environments.some((e) => e.id === prev)
        ? prev
        : (firstActiveEnv?.id ?? ""),
    );
    void loadKeys(selectedApp.id);
  }, [selectedApp, loadKeys]);

  async function handleCreateApp(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setFailure(null);
    const res = await createApplication(
      activeOrg.organizationId,
      {
        name: appName.trim(),
        slug: appSlug.trim(),
        description: appDescription.trim() || undefined,
      },
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    setAppName("");
    setAppSlug("");
    setAppDescription("");
    setSelectedAppId(res.data.id);
    await loadApps();
  }

  async function handleAddEnv(event: FormEvent) {
    event.preventDefault();
    if (!selectedApp) return;
    setBusy(true);
    setFailure(null);
    const res = await createEnvironment(
      activeOrg.organizationId,
      selectedApp.id,
      envName,
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    await loadApps();
    setKeyEnvId(res.data.id);
  }

  async function handleToggleEnv(env: EnvironmentSummary) {
    if (!selectedApp) return;
    setBusy(true);
    setFailure(null);
    const nextStatus = env.status === "active" ? "disabled" : "active";
    const res = await updateEnvironmentStatus(
      activeOrg.organizationId,
      selectedApp.id,
      env.id,
      nextStatus,
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    await loadApps();
  }

  async function handleIssueKey(event: FormEvent) {
    event.preventDefault();
    if (!selectedApp || !keyEnvId) return;
    const parsedScopes = keyScopes
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    const parsedExpiry = keyExpiryDays.trim()
      ? Number.parseInt(keyExpiryDays.trim(), 10)
      : undefined;

    setBusy(true);
    setFailure(null);
    const res = await issueApiKey(
      activeOrg.organizationId,
      selectedApp.id,
      {
        environmentId: keyEnvId,
        name: keyName.trim(),
        scopes: parsedScopes,
        expiresInDays: Number.isFinite(parsedExpiry) ? parsedExpiry : undefined,
      },
      session.csrfToken,
    );
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    setKeyName("");
    setRevealed({
      keyName: res.data.key.name,
      keyPrefix: res.data.key.keyPrefix,
      secret: res.data.secret,
    });
    await Promise.all([loadApps(), loadKeys(selectedApp.id)]);
  }

  async function handleRotateKey(key: ApiKeySummary) {
    if (!selectedApp) return;
    setBusy(true);
    setFailure(null);
    const res = await rotateApiKey(activeOrg.organizationId, key.id, session.csrfToken);
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    setRevealed({
      keyName: res.data.key.name,
      keyPrefix: res.data.key.keyPrefix,
      secret: res.data.secret,
    });
    await Promise.all([loadApps(), loadKeys(selectedApp.id)]);
  }

  async function handleRevokeKey(key: ApiKeySummary) {
    if (!selectedApp) return;
    setBusy(true);
    setFailure(null);
    const res = await revokeApiKey(activeOrg.organizationId, key.id, session.csrfToken);
    setBusy(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    await Promise.all([loadApps(), loadKeys(selectedApp.id)]);
  }

  return (
    <div className="cp-section">
      <div className="intro cp-intro">
        <div>
          <h1>Applications &amp; Keys</h1>
          <p className="cp-lead">
            Manage applications, environments and scoped APIMAN keys for {activeOrg.organizationName}.
          </p>
        </div>
        <button type="button" className="cp-secondary" onClick={() => void loadApps()} disabled={loading}>
          <RefreshCw size={15} aria-hidden />
          Refresh
        </button>
      </div>

      <ErrorBanner failure={failure} />
      {revealed && <OneTimeKeyBanner revealed={revealed} onDismiss={() => setRevealed(null)} />}

      <div className="cp-grid">
        <section className="cp-panel" aria-label="Applications">
          <div className="cp-panel-header">
            <h2>Applications</h2>
            <span>{apps.length} total</span>
          </div>

          {canManageApps && (
            <form className="cp-form" onSubmit={handleCreateApp}>
              <div className="cp-form-row">
                <div className="field">
                  <label htmlFor="app-name">Application name</label>
                  <input
                    id="app-name"
                    type="text"
                    required
                    disabled={busy}
                    value={appName}
                    onChange={(e) => setAppName(e.target.value)}
                  />
                </div>
                <div className="field">
                  <label htmlFor="app-slug">Slug</label>
                  <input
                    id="app-slug"
                    type="text"
                    required
                    disabled={busy}
                    placeholder="billing-service"
                    value={appSlug}
                    onChange={(e) => setAppSlug(e.target.value)}
                  />
                </div>
              </div>
              <div className="field">
                <label htmlFor="app-desc">Description (optional)</label>
                <input
                  id="app-desc"
                  type="text"
                  disabled={busy}
                  value={appDescription}
                  onChange={(e) => setAppDescription(e.target.value)}
                />
              </div>
              <button type="submit" className="cp-primary" disabled={busy}>
                <Plus size={15} aria-hidden />
                Create application
              </button>
            </form>
          )}

          <div className="cp-list">
            {apps.map((app) => (
              <button
                key={app.id}
                type="button"
                className={`cp-list-item ${selectedApp?.id === app.id ? "selected" : ""}`}
                onClick={() => setSelectedAppId(app.id)}
              >
                <div>
                  <strong>{app.name}</strong>
                  <small>
                    {app.slug} · {app.environments.length} env(s) · {app.activeKeyCount} active key(s)
                  </small>
                </div>
                <span className={`pill ${app.status === "active" ? "good" : "bad"}`}>
                  {app.status}
                </span>
              </button>
            ))}
            {!loading && !apps.length && (
              <p className="cp-empty">No applications yet in this organization.</p>
            )}
          </div>
        </section>

        <section className="cp-panel" aria-label="Environments and API keys">
          {!selectedApp ? (
            <p className="cp-empty">Select or create an application to configure environments and keys.</p>
          ) : (
            <>
              <div className="cp-panel-header">
                <div>
                  <h2>{selectedApp.name}</h2>
                  <p className="cp-muted">{selectedApp.description ?? selectedApp.slug}</p>
                </div>
                <span className={`pill ${selectedApp.status === "active" ? "good" : "bad"}`}>
                  {selectedApp.status}
                </span>
              </div>

              <div className="cp-subblock">
                <h3>Environments</h3>
                <div className="env-chips">
                  {selectedApp.environments.map((env) => (
                    <div key={env.id} className="env-chip">
                      <span>{env.name}</span>
                      <span className={env.status === "active" ? "good" : "bad"}>{env.status}</span>
                      {canManageApps && (
                        <button
                          type="button"
                          className="cp-link"
                          disabled={busy}
                          onClick={() => void handleToggleEnv(env)}
                        >
                          {env.status === "active" ? "Disable" : "Enable"}
                        </button>
                      )}
                    </div>
                  ))}
                  {!selectedApp.environments.length && (
                    <p className="cp-muted">No environments configured yet.</p>
                  )}
                </div>

                {canManageApps && (
                  <form className="cp-inline-form" onSubmit={handleAddEnv}>
                    <div className="select">
                      <select
                        aria-label="Environment name"
                        disabled={busy}
                        value={envName}
                        onChange={(e) => setEnvName(e.target.value as EnvironmentSummary["name"])}
                      >
                        <option value="development">development</option>
                        <option value="staging">staging</option>
                        <option value="production">production</option>
                      </select>
                    </div>
                    <button type="submit" className="cp-secondary" disabled={busy}>
                      <Plus size={14} aria-hidden />
                      Add environment
                    </button>
                  </form>
                )}
              </div>

              {canManageKeys && selectedApp.environments.some((e) => e.status === "active") && (
                <div className="cp-subblock">
                  <h3>Issue scoped API key</h3>
                  <form className="cp-form" onSubmit={handleIssueKey}>
                    <div className="cp-form-row">
                      <div className="field">
                        <label htmlFor="key-name">Key name</label>
                        <input
                          id="key-name"
                          type="text"
                          required
                          disabled={busy}
                          placeholder="Backend Server"
                          value={keyName}
                          onChange={(e) => setKeyName(e.target.value)}
                        />
                      </div>
                      <div className="field">
                        <label htmlFor="key-env">Environment</label>
                        <select
                          id="key-env"
                          disabled={busy}
                          value={keyEnvId}
                          onChange={(e) => setKeyEnvId(e.target.value)}
                        >
                          {selectedApp.environments
                            .filter((e) => e.status === "active")
                            .map((env) => (
                              <option key={env.id} value={env.id}>
                                {env.name}
                              </option>
                            ))}
                        </select>
                      </div>
                    </div>
                    <div className="cp-form-row">
                      <div className="field">
                        <label htmlFor="key-scopes">Scopes (comma-separated)</label>
                        <input
                          id="key-scopes"
                          type="text"
                          required
                          disabled={busy}
                          value={keyScopes}
                          onChange={(e) => setKeyScopes(e.target.value)}
                        />
                      </div>
                      <div className="field">
                        <label htmlFor="key-expiry">Expires in days (optional)</label>
                        <input
                          id="key-expiry"
                          type="text"
                          inputMode="numeric"
                          disabled={busy}
                          value={keyExpiryDays}
                          onChange={(e) => setKeyExpiryDays(e.target.value)}
                        />
                      </div>
                    </div>
                    <button type="submit" className="cp-primary" disabled={busy}>
                      <KeyRound size={15} aria-hidden />
                      Issue key
                    </button>
                  </form>
                </div>
              )}

              {canReadKeys && (
                <div className="cp-subblock">
                  <h3>Issued API keys</h3>
                  <div className="key-list">
                    {keys.map((key) => (
                      <article key={key.id} className="key-row">
                        <div className="key-main">
                          <div className="key-title">
                            <strong>{key.name}</strong>
                            <span className={`pill ${key.status === "active" ? "good" : "bad"}`}>
                              {key.status}
                            </span>
                          </div>
                          <div className="key-meta">
                            <code>{key.keyPrefix}</code>
                            <span>{key.environmentName}</span>
                            <span>Scopes: {key.scopes.join(", ")}</span>
                          </div>
                        </div>
                        {canManageKeys && key.status === "active" && (
                          <div className="key-actions">
                            <button
                              type="button"
                              className="cp-secondary"
                              disabled={busy}
                              onClick={() => void handleRotateKey(key)}
                            >
                              <RotateCw size={14} aria-hidden />
                              Rotate
                            </button>
                            <button
                              type="button"
                              className="cp-danger"
                              disabled={busy}
                              onClick={() => void handleRevokeKey(key)}
                            >
                              <ShieldAlert size={14} aria-hidden />
                              Revoke
                            </button>
                          </div>
                        )}
                      </article>
                    ))}
                    {!keys.length && <p className="cp-muted">No API keys issued for this application.</p>}
                  </div>
                </div>
              )}
            </>
          )}
        </section>
      </div>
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

export function AuditView({
  activeOrg,
  onSessionInvalid,
}: {
  activeOrg: OrganizationMembership;
  onSessionInvalid: () => void;
}) {
  const [items, setItems] = useState<AuditLogItem[]>([]);
  const [nextBeforeId, setNextBeforeId] = useState<number | null>(null);
  const [actionFilter, setActionFilter] = useState("");
  const [loading, setLoading] = useState(true);
  const [failure, setFailure] = useState<ControlFailure | null>(null);

  const loadLogs = useCallback(
    async (beforeId?: number) => {
      setLoading(true);
      setFailure(null);
      const res = await listAuditLogs(activeOrg.organizationId, {
        action: actionFilter.trim() || undefined,
        beforeId,
        limit: 25,
      });
      setLoading(false);
      if (!res.ok) {
        if (res.code === "UNAUTHENTICATED") {
          onSessionInvalid();
          return;
        }
        setFailure(res);
        return;
      }
      setItems((prev) => (beforeId ? [...prev, ...res.data.items] : res.data.items));
      setNextBeforeId(res.data.nextBeforeId);
    },
    [activeOrg.organizationId, actionFilter, onSessionInvalid],
  );

  useEffect(() => {
    void loadLogs();
  }, [loadLogs]);

  return (
    <div className="cp-section">
      <div className="intro cp-intro">
        <div>
          <h1>Audit log</h1>
          <p className="cp-lead">
            Tamper-evident administrative activity scoped to {activeOrg.organizationName}.
          </p>
        </div>
        <div className="audit-controls">
          <input
            aria-label="Filter by action"
            type="text"
            placeholder="Filter action (e.g. api_key.issued)"
            value={actionFilter}
            onChange={(e) => setActionFilter(e.target.value)}
          />
          <button type="button" className="cp-secondary" onClick={() => void loadLogs()} disabled={loading}>
            <RefreshCw size={15} aria-hidden />
            Refresh
          </button>
        </div>
      </div>

      <ErrorBanner failure={failure} />

      <section className="cp-panel" aria-label="Audit events">
        <div className="cp-panel-header">
          <h2>
            <ScrollText size={17} aria-hidden /> Events
          </h2>
          <span>{items.length} loaded</span>
        </div>
        <div className="key-list">
          {items.map((item) => (
            <article key={item.id} className="audit-row">
              <div className="key-title">
                <code>{item.action}</code>
                <small>{new Date(item.createdAt).toLocaleString()}</small>
              </div>
              <div className="key-meta">
                <span>Actor: {item.actorEmail ?? "System"}</span>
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
            <p className="cp-empty">No audit events matched the current filter.</p>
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
