import { useState } from "react";
import { ChevronRight, ExternalLink, FileText, Gauge, Pencil, RefreshCw, Search } from "lucide-react";
import { Alert, Modal, Pager, Clip, origin, type Context } from "./WatiControls";
import {
  gatewayUrl,
  integrationExample,
  saveLimit,
  sendOperation,
  type Endpoint,
  type Template,
} from "./wati";
import type { ControlFailure } from "./controlPlane";

export function Endpoints({
  ctx,
  items,
  template,
  templateApi,
  pick,
  logs,
  refresh,
}: {
  ctx: Context;
  items: Endpoint[];
  template?: Template;
  templateApi: string;
  pick: (id: string) => void;
  logs: (id: string) => void;
  refresh: () => void;
}) {
  const [search, setSearch] = useState("");
  const [group, setGroup] = useState("");
  const [editing, setEditing] = useState<Endpoint>();
  const size = 10;
  const [opened, setOpened] = useState(template ? templateApi : "");
  const [page, setPage] = useState(1);
  const [changes, setChanges] = useState<Record<string, number | null>>({});
  const list = items
    .map((op) => (op.id in changes ? { ...op, rpm: changes[op.id] } : op))
    .filter(
      (op) =>
        (!group || op.group === group || (group === "limited" && op.rpm !== null)) &&
        (op.name + " " + op.method + " " + op.path).toLowerCase().includes(search.toLowerCase().trim()),
    );
  // Surface the selected send API next to the template instead of jumping to a legacy page.
  if (template) list.sort((a, b) => Number(b.id === templateApi) - Number(a.id === templateApi));
  const current = Math.max(1, Math.min(page, Math.ceil(list.length / size)));
  return (
    <>
      <div className="wa-tools">
        <div className="wa-search">
          <Search />
          <input
            type="search"
            value={search}
            aria-label="Search APIs"
            placeholder="Search by API name or path"
            onChange={(e) => {
              setSearch(e.target.value);
              setPage(1);
            }}
          />
        </div>
        <select
          aria-label="API category"
          value={group}
          onChange={(e) => {
            setGroup(e.target.value);
            setPage(1);
          }}
        >
          <option value="">All categories</option>
          <option value="limited">With limits</option>
          {[...new Set(items.map((op) => op.group))].sort().map((g) => (
            <option key={g}>{g}</option>
          ))}
        </select>
        <button className="wa-icon" aria-label="Refresh APIs" onClick={refresh}>
          <RefreshCw />
        </button>
      </div>
      <div className="wa-grid wa-labels">
        <span>{list.length} APIs</span>
        <span>Calls · 24h</span>
        <span>Rate limit</span>
      </div>
      {list.slice((current - 1) * size, current * size).map((op) => {
        const open = opened === op.id;
        const url = gatewayUrl(origin, ctx.app, op);
        const example = integrationExample(origin, ctx.app, op, template);
        return (
          <div className="wa-operation" key={op.id}>
            <div className="wa-grid">
              <button aria-expanded={open} className="wa-expand" onClick={() => setOpened(open ? "" : op.id)}>
                <ChevronRight />
                <code data-method={op.method}>{op.method}</code>
                <span>
                  <strong>{op.name}</strong>
                  <code>{op.path}</code>
                </span>
              </button>
              <button className="wa-count" aria-label={`View ${op.name} calls`} onClick={() => logs(op.id)}>
                {op.calls.toLocaleString()}
                {op.failed > 0 && <em>{op.failed} failed</em>}
              </button>
              <button
                className="wa-limit"
                aria-label={`Rate limit for ${op.name}`}
                disabled={!ctx.permissions.includes("policies:manage")}
                onClick={() => setEditing(op)}
              >
                {!ctx.permissions.includes("policies:read")
                  ? "Restricted"
                  : op.rpm === null
                    ? ctx.permissions.includes("policies:manage")
                      ? "Set limit"
                      : "None"
                    : `${op.rpm}/min`}
                <Pencil />
              </button>
            </div>
            {open && (
              <div className="wa-detail">
                <div className="wa-row">
                  <code>{url}</code>
                  <Clip label="Copy URL" value={url} />
                </div>
                {[sendOperation, "sendtemplatemessage", "v2_sendtemplatemessage"].includes(op.id) && (
                  <button className="wa-link" onClick={() => pick(op.id)}>
                    <FileText />
                    {template ? `Template · ${template.name}` : "Choose approved template"}
                  </button>
                )}
                <p>
                  Set <code>APIMAN_APP_PASSWORD</code> in your app’s environment. Replace placeholders and
                  supply any required fields from WATI.
                </p>
                <pre>{example}</pre>
                <div className="wa-row">
                  <Clip label="Copy cURL" value={example} />
                  <a href={"https://docs.wati.io/" + op.docs} target="_blank" rel="noreferrer">
                    WATI reference <ExternalLink />
                  </a>
                </div>
              </div>
            )}
          </div>
        );
      })}
      {!list.length && <p className="wa-empty">No APIs match these filters.</p>}
      <Pager page={current} more={current * size < list.length} change={setPage} />
      <p className="wa-foot">
        Limits count requests per application across all WATI connections. Access also depends on WATI
        permissions and your existing policies.
      </p>
      {editing && (
        <LimitForm
          ctx={ctx}
          op={editing}
          close={() => setEditing(undefined)}
          saved={(rpm) => {
            setChanges({ ...changes, [editing.id]: rpm });
            setEditing(undefined);
          }}
        />
      )}
    </>
  );
}

function LimitForm({
  ctx,
  op,
  close,
  saved,
}: {
  ctx: Context;
  op: Endpoint;
  close: () => void;
  saved: (rpm: number | null) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ControlFailure>();
  async function save(rpm: number | null) {
    setBusy(true);
    const res = await saveLimit(ctx.org, ctx.app.applicationId, ctx.csrf, op.id, rpm);
    setBusy(false);
    if (!res.ok) return res.code === "UNAUTHENTICATED" ? ctx.expire() : setError(res);
    saved(res.data.rpm);
  }
  return (
    <Modal title="API rate limit" close={close} busy={busy}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void save(Number(new FormData(e.currentTarget).get("rpm")));
        }}
      >
        <p>
          {ctx.app.name} · {op.name}
        </p>
        <label>
          Requests per minute
          <input
            type="number"
            name="rpm"
            placeholder="e.g. 60"
            min={1}
            max={1000000}
            required
            defaultValue={op.rpm ?? ""}
          />
        </label>
        <p>APIMAN returns HTTP 429 for extra calls before they reach WATI. A batch counts as one request.</p>
        <Alert error={error} />
        <button className="wa-primary" disabled={busy}>
          <Gauge />
          Save limit
        </button>
        {op.rpm !== null && (
          <button type="button" className="wa-link" disabled={busy} onClick={() => void save(null)}>
            Remove endpoint limit
          </button>
        )}
      </form>
    </Modal>
  );
}
