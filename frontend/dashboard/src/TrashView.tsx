import { useLiveRefresh } from "./LiveSync";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { CircleAlert, RefreshCw, RotateCcw, Trash2 } from "lucide-react";
import type { AuthSession, OrganizationMembership } from "./auth";
import {
  listApplications,
  restoreApplication,
  type ApplicationSummary,
  type ControlFailure,
} from "./controlPlane";

export function TrashView({
  session,
  activeOrg,
  active = true,
  onSessionInvalid,
}: {
  session: AuthSession;
  activeOrg: OrganizationMembership;
  active?: boolean;
  onSessionInvalid: () => void;
}) {
  const [apps, setApps] = useState<ApplicationSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [failure, setFailure] = useState<ControlFailure | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const canManageApps = activeOrg.permissions.includes("applications:manage");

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

  const load = useCallback(async (silent = false) => {
    if (!silent) setLoading(true);
    setFailure(null);
    const res = await listApplications(activeOrg.organizationId, { trash: true });
    if (!silent) setLoading(false);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    setApps(res.data);
  }, [activeOrg.organizationId, handleFailure]);

  useLiveRefresh(activeOrg.organizationId, active, () => void load(true), true);
  useLayoutEffect(() => {
    setNotice(null);
    void load();
  }, [load]);

  const wasActiveRef = useRef(active);
  useEffect(() => {
    const wasActive = wasActiveRef.current;
    wasActiveRef.current = active;
    if (active && !wasActive) {
      void load(true);
    }
  }, [active, load]);

  async function handleRestore(app: ApplicationSummary) {
    setBusyId(app.id);
    setFailure(null);
    setNotice(null);
    const res = await restoreApplication(
      activeOrg.organizationId,
      app.id,
      session.csrfToken,
    );
    setBusyId(null);
    if (!res.ok) {
      handleFailure(res);
      return;
    }
    setNotice(`Restored "${app.name}".`);
    await load(true);
  }

  return (
    <div className="cp-section">
      <div className="intro cp-intro">
        <div>
          <h1>Trash</h1>
          <p className="cp-lead">
            Deleted applications for {activeOrg.organizationName}. Restore an application to use it again.
          </p>
        </div>
        <button type="button" className="cp-secondary" onClick={() => void load()} disabled={loading}>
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

      {notice && (
        <div className="cp-success cp-alert" role="status">
          <span>{notice}</span>
        </div>
      )}

      <div className="cp-grid">
        <section className="cp-panel" aria-label="Deleted applications" style={{ gridColumn: "1 / -1" }}>
          <div className="cp-panel-header">
            <h2>Deleted applications</h2>
            <span>{apps.length} total</span>
          </div>

          <div className="cp-list">
            {apps.map((app) => (
              <div key={app.id} className="cp-list-item" style={{ cursor: "default" }}>
                <div style={{ flexDirection: "row", alignItems: "center", gap: "10px" }}>
                  <Trash2 size={15} aria-hidden />
                  <div style={{ display: "flex", flexDirection: "column", gap: "2px" }}>
                    <strong>{app.name}</strong>
                    <small>{app.slug}</small>
                  </div>
                </div>
                {canManageApps && (
                  <button
                    type="button"
                    className="cp-secondary"
                    disabled={busyId === app.id}
                    onClick={() => void handleRestore(app)}
                  >
                    <RotateCcw size={14} aria-hidden />
                    {busyId === app.id ? "Restoring..." : "Restore"}
                  </button>
                )}
              </div>
            ))}
            {!loading && !apps.length && <p className="cp-empty">Trash is empty.</p>}
            {loading && <p className="cp-muted">Loading deleted applications...</p>}
          </div>
        </section>
      </div>
    </div>
  );
}
