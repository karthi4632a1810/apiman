import { useCallback, useState, type FormEvent } from "react";
import { ArrowRight, Plus, RefreshCw } from "lucide-react";
import { Alert, Modal, Pager, useResource, type Context } from "./WatiControls";
import { getTemplates, submitTemplate, variables, type Template } from "./wati";
import type { ControlFailure } from "./controlPlane";

export function Templates({ ctx, choose }: { ctx: Context; choose: (t: Template) => void }) {
  const [page, setPage] = useState(1);
  const [creating, setCreating] = useState(false);
  const [notice, setNotice] = useState("");
  const [search, setSearch] = useState("");
  const connection = ctx.app.providerConnectionId;
  const load = useCallback(() => getTemplates(ctx.org, connection, page), [ctx.org, connection, page]);
  const { data, loading, error, reload } = useResource(load, ctx.expire);
  const filtered = data?.items.filter((t) =>
    (t.name + " " + t.body).toLowerCase().includes(search.toLowerCase().trim()),
  );
  return (
    <>
      <div className="wa-row">
        <div>
          <h2>Message templates</h2>
          <p>Shared by apps using {ctx.app.connectionName}.</p>
        </div>
        <div className="wa-actions">
          <button className="wa-icon" aria-label="Refresh templates" onClick={reload} disabled={loading}>
            <RefreshCw />
          </button>
          {ctx.permissions.includes("providers:manage") && ctx.app.connectionStatus === "active" && (
            <button className="wa-primary" onClick={() => setCreating(true)}>
              <Plus />
              New template
            </button>
          )}
        </div>
      </div>
      {notice && (
        <div className="wa-notice" role="status">
          {notice}
        </div>
      )}
      {loading && <p className="wa-empty">Reading templates from WATI…</p>}
      {error && (
        <Alert
          error={error}
          text={
            error.code === "SERVICE_UNAVAILABLE"
              ? "Unable to read templates. Check the WATI host, token and template read permission."
              : undefined
          }
        />
      )}
      {data && (
        <>
          <input
            className="wa-template-search"
            type="search"
            aria-label="Search this page"
            placeholder="Search templates on this page"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          {filtered?.map((t, index) => (
            <div className="wa-template" key={index}>
              <div className="wa-row">
                <strong>{t.name}</strong>
                <span className={t.status === "APPROVED" ? "wa-ok" : "wa-status"}>{t.status}</span>
              </div>
              <div className="wa-message">{t.body || "No text preview available"}</div>
              <div className="wa-row">
                <span>
                  {[t.category, t.language, ...t.parameters.map((p) => "{{" + p + "}}")]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
                {t.status === "APPROVED" && (
                  <button className="wa-link" onClick={() => choose(t)}>
                    Use in API
                    <ArrowRight />
                  </button>
                )}
              </div>
            </div>
          ))}
          {!filtered?.length && (
            <p className="wa-empty">
              {search ? "No matches on this page." : "No templates returned by WATI."}
            </p>
          )}
          <Pager
            page={page}
            more={data.more}
            change={(n) => {
              setPage(n);
              setSearch("");
            }}
          />
        </>
      )}
      {creating && (
        <TemplateForm
          ctx={ctx}
          close={() => setCreating(false)}
          submitted={() => {
            setCreating(false);
            setNotice("Submitted to WATI. Refresh to check approval before using this template.");
            setPage(1);
            setSearch("");
            reload();
          }}
        />
      )}
    </>
  );
}

function TemplateForm({ ctx, close, submitted }: { ctx: Context; close: () => void; submitted: () => void }) {
  const [body, setBody] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ControlFailure>();
  const params = variables(body);
  const invalid = params.length > 20 || /[{}]/.test(body.replace(/{{[a-z0-9_]{1,64}}}/g, ""));
  async function submit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const form = new FormData(e.currentTarget);
    setBusy(true);
    setError(undefined);
    const result = await submitTemplate(ctx.org, ctx.app.providerConnectionId, ctx.csrf, {
      name: String(form.get("name")),
      category: String(form.get("category")),
      language: String(form.get("language")),
      body,
      examples: Object.fromEntries(params.map((key) => [key, String(form.get("sample-" + key))])),
    });
    setBusy(false);
    if (!result.ok) return result.code === "UNAUTHENTICATED" ? ctx.expire() : setError(result);
    submitted();
  }
  return (
    <Modal title="New WhatsApp template" close={close} busy={busy}>
      <form onSubmit={submit}>
        <p>Submit a standard text template to {ctx.app.connectionName} for review.</p>
        <label>
          Template name
          <input
            required
            name="name"
            placeholder="order_update"
            pattern="[a-z0-9_]{1,64}"
            title="Lowercase letters, digits and underscores only"
          />
        </label>
        <div className="wa-pair">
          <label>
            Category
            <select name="category">
              <option value="UTILITY">Utility</option>
              <option value="MARKETING">Marketing</option>
            </select>
          </label>
          <label>
            Language code
            <input name="language" defaultValue="en" placeholder="en_US" required pattern="[a-zA-Z_]{2,12}" />
          </label>
        </div>
        <label>
          Message
          <textarea
            required
            rows={4}
            maxLength={1024}
            value={body}
            onChange={(e) => setBody(e.target.value)}
            placeholder="Hello {{name}}, your order is ready."
          />
        </label>
        <p>
          {body.length}/1024 · Use {"{{name}}"} for a variable. Supply fictional examples.
        </p>
        {invalid ? (
          <Alert text="Use up to 20 variables with lowercase letters, numbers and underscores inside double braces." />
        ) : (
          params.map((key) => (
            <label key={key}>
              Example for {key}
              <input name={"sample-" + key} maxLength={128} required />
            </label>
          ))
        )}
        {error && (
          <Alert
            error={error}
            text={
              error.code === "CONFLICT"
                ? "That template already exists."
                : error.code === "INVALID_REQUEST"
                  ? "Check the template fields and the workspace ID in your WATI connection URL."
                  : error.code === "SERVICE_UNAVAILABLE" || error.code === "TIMEOUT"
                    ? "Submission could not be confirmed. Check WATI before retrying."
                    : undefined
            }
          />
        )}
        <button className="wa-primary" disabled={invalid || busy || !body.trim()}>
          {busy ? "Submitting…" : "Submit to WATI"}
        </button>
      </form>
    </Modal>
  );
}
