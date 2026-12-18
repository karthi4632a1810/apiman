import { useState, type FormEvent } from "react";
import {
  deleteAppServiceRateLimit,
  upsertAppServiceRateLimit,
  type AppServiceRateLimit,
  type ControlFailure,
} from "./controlPlane";
import { Modal } from "./WatiControls";

export function formatRateLimitSummary(limit: AppServiceRateLimit | null): string {
  if (!limit || limit.status === "disabled") return "Unlimited";
  const parts: string[] = [];
  if (limit.requestsPerSecond !== null) parts.push(`${limit.requestsPerSecond.toLocaleString()}/sec`);
  if (limit.requestsPerMinute !== null) parts.push(`${limit.requestsPerMinute.toLocaleString()}/min`);
  if (limit.requestsPerHour !== null) parts.push(`${limit.requestsPerHour.toLocaleString()}/hr`);
  if (limit.dailyRequestLimit !== null) parts.push(`${limit.dailyRequestLimit.toLocaleString()}/day`);
  if (limit.monthlyRequestLimit !== null) parts.push(`${limit.monthlyRequestLimit.toLocaleString()}/mo`);
  return parts.length ? parts.join(" · ") : "Unlimited";
}

function parsePositiveLimit(raw: string, max: number): number | null | "invalid" {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (!/^\d+$/.test(trimmed)) return "invalid";
  const parsed = Number(trimmed);
  if (!Number.isSafeInteger(parsed) || parsed < 1 || parsed > max) return "invalid";
  return parsed;
}

export function RateLimitModal({
  title,
  subtitleLabel,
  routePrefix,
  serviceAssignmentId,
  initialLimit,
  organizationId,
  csrfToken,
  canManagePolicies,
  onSaved,
  onClose,
  onFailure,
}: {
  title: string;
  subtitleLabel: string;
  routePrefix: string;
  serviceAssignmentId: string;
  initialLimit: AppServiceRateLimit | null;
  organizationId: string;
  csrfToken: string;
  canManagePolicies: boolean;
  onSaved: () => Promise<void> | void;
  onClose: () => void;
  onFailure: (failure: ControlFailure) => void;
}) {
  const [limitBusy, setLimitBusy] = useState(false);
  const [limitError, setLimitError] = useState<string | null>(null);
  const [rpsInput, setRpsInput] = useState(
    initialLimit?.requestsPerSecond ? String(initialLimit.requestsPerSecond) : "",
  );
  const [rpmInput, setRpmInput] = useState(
    initialLimit?.requestsPerMinute ? String(initialLimit.requestsPerMinute) : "",
  );
  const [rphInput, setRphInput] = useState(
    initialLimit?.requestsPerHour ? String(initialLimit.requestsPerHour) : "",
  );
  const [dailyInput, setDailyInput] = useState(
    initialLimit?.dailyRequestLimit ? String(initialLimit.dailyRequestLimit) : "",
  );
  const [monthlyInput, setMonthlyInput] = useState(
    initialLimit?.monthlyRequestLimit ? String(initialLimit.monthlyRequestLimit) : "",
  );

  async function handleSaveRateLimit(e: FormEvent) {
    e.preventDefault();
    if (!canManagePolicies) return;

    const rps = parsePositiveLimit(rpsInput, 100_000);
    const rpm = parsePositiveLimit(rpmInput, 6_000_000);
    const rph = parsePositiveLimit(rphInput, 360_000_000);
    const daily = parsePositiveLimit(dailyInput, 1_000_000_000);
    const monthly = parsePositiveLimit(monthlyInput, 10_000_000_000);

    if (
      rps === "invalid" ||
      rpm === "invalid" ||
      rph === "invalid" ||
      daily === "invalid" ||
      monthly === "invalid"
    ) {
      setLimitError("All configured limits must be positive whole numbers within supported bounds.");
      return;
    }

    const hasAny =
      rps !== null || rpm !== null || rph !== null || daily !== null || monthly !== null;

    setLimitBusy(true);
    setLimitError(null);
    if (!hasAny) {
      if (!initialLimit) {
        setLimitBusy(false);
        setLimitError("Set at least one rate limit (e.g. 1000 per minute) or close this dialog.");
        return;
      }
      const del = await deleteAppServiceRateLimit(organizationId, serviceAssignmentId, csrfToken);
      setLimitBusy(false);
      if (!del.ok) {
        onFailure(del);
        setLimitError(del.message);
        return;
      }
      await onSaved();
      onClose();
      return;
    }

    const res = await upsertAppServiceRateLimit(
      organizationId,
      serviceAssignmentId,
      {
        requestsPerSecond: rps,
        requestsPerMinute: rpm,
        requestsPerHour: rph,
        dailyRequestLimit: daily,
        monthlyRequestLimit: monthly,
      },
      csrfToken,
    );
    setLimitBusy(false);
    if (!res.ok) {
      onFailure(res);
      setLimitError(res.message);
      return;
    }
    await onSaved();
    onClose();
  }

  async function handleDeleteRateLimit() {
    if (!canManagePolicies || !initialLimit) return;
    setLimitBusy(true);
    setLimitError(null);
    const res = await deleteAppServiceRateLimit(organizationId, serviceAssignmentId, csrfToken);
    setLimitBusy(false);
    if (!res.ok) {
      onFailure(res);
      setLimitError(res.message);
      return;
    }
    await onSaved();
    onClose();
  }

  const previewParts: string[] = [];
  if (rpsInput.trim()) previewParts.push(`${rpsInput.trim()}/sec`);
  if (rpmInput.trim()) previewParts.push(`${rpmInput.trim()}/min`);
  if (rphInput.trim()) previewParts.push(`${rphInput.trim()}/hr`);
  if (dailyInput.trim()) previewParts.push(`${dailyInput.trim()}/day`);
  if (monthlyInput.trim()) previewParts.push(`${monthlyInput.trim()}/mo`);

  return (
    <Modal title={title} busy={limitBusy} close={onClose}>
      <p className="cp-modal-sub">
        {subtitleLabel} · <code>{routePrefix}</code>
      </p>
      {limitError && (
        <div className="wa-error" role="alert">
          {limitError}
        </div>
      )}
      <form onSubmit={(e) => void handleSaveRateLimit(e)}>
        <div className="wa-pair">
          <label>
            Per second (req/s)
            <input
              type="number"
              min={1}
              max={100000}
              step={1}
              placeholder="e.g. 20"
              value={rpsInput}
              disabled={limitBusy}
              onChange={(e) => setRpsInput(e.target.value)}
            />
          </label>
          <label>
            Per minute (req/min)
            <input
              type="number"
              min={1}
              max={6000000}
              step={1}
              placeholder="e.g. 1000"
              value={rpmInput}
              disabled={limitBusy}
              onChange={(e) => setRpmInput(e.target.value)}
            />
          </label>
        </div>
        <div className="wa-pair">
          <label>
            Per hour (req/hr)
            <input
              type="number"
              min={1}
              max={360000000}
              step={1}
              placeholder="e.g. 10000"
              value={rphInput}
              disabled={limitBusy}
              onChange={(e) => setRphInput(e.target.value)}
            />
          </label>
          <label>
            Per day (req/day)
            <input
              type="number"
              min={1}
              max={1000000000}
              step={1}
              placeholder="e.g. 50000"
              value={dailyInput}
              disabled={limitBusy}
              onChange={(e) => setDailyInput(e.target.value)}
            />
          </label>
        </div>
        <label>
          Per month (optional)
          <input
            type="number"
            min={1}
            max={10000000000}
            step={1}
            placeholder="Leave blank for unlimited"
            value={monthlyInput}
            disabled={limitBusy}
            onChange={(e) => setMonthlyInput(e.target.value)}
          />
        </label>
        <div className="cp-modal-preview">
          {previewParts.length ? `Active limit: ${previewParts.join(" · ")}` : "Active limit: Unlimited"}
        </div>
        <div className="cp-modal-actions">
          {initialLimit && (
            <button
              type="button"
              className="cp-danger"
              disabled={limitBusy}
              onClick={() => void handleDeleteRateLimit()}
            >
              Remove limit
            </button>
          )}
          <button type="button" className="cp-secondary" disabled={limitBusy} onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="cp-primary" disabled={limitBusy}>
            {limitBusy ? "Saving..." : "Save limit"}
          </button>
        </div>
      </form>
    </Modal>
  );
}
