import { useCallback, useEffect, useMemo, useState } from "react";
import {
  BookOpen,
  Check,
  ChevronRight,
  Copy,
  Download,
  FileText,
  KeyRound,
  RotateCcw,
  Search,
} from "lucide-react";
import type { OrganizationMembership } from "./auth";
import type { AuditTrackFn } from "./auditTracker";
import { listApplications, type ApplicationSummary } from "./controlPlane";
import {
  DEFAULT_APP_NAME,
  DEFAULT_APP_PASSWORD,
  SERVICE_DOCS,
  buildCodeExample,
  buildGatewayEndpointUrl,
  type DocEndpoint,
  type DocLang,
  type ServiceDocSpec,
} from "./apiDocs";
import { downloadAllServicesPdf, downloadServiceDocPdf } from "./docsPdf";
import { origin } from "./WatiControls";
import "./docs.css";

const LANG_LABELS: Array<{ id: DocLang; label: string }> = [
  { id: "curl", label: "cURL" },
  { id: "javascript", label: "JavaScript" },
  { id: "python", label: "Python" },
];

function CopyButton({ label, value }: { label: string; value: string }) {
  const [copied, setCopied] = useState(false);

  async function handleCopy() {
    try {
      await navigator.clipboard.writeText(value);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      setCopied(false);
    }
  }

  return (
    <button type="button" className="cp-secondary" onClick={() => void handleCopy()}>
      {copied ? <Check size={14} aria-hidden /> : <Copy size={14} aria-hidden />}
      <span>{copied ? "Copied" : label}</span>
    </button>
  );
}

function EndpointCard({
  service,
  endpoint,
  expanded,
  lang,
  appName,
  appPassword,
  onToggle,
  onChangeLang,
}: {
  service: ServiceDocSpec;
  endpoint: DocEndpoint;
  expanded: boolean;
  lang: DocLang;
  appName: string;
  appPassword: string;
  onToggle: () => void;
  onChangeLang: (lang: DocLang) => void;
}) {
  const url = buildGatewayEndpointUrl(origin, service, endpoint, appName);
  const code = buildCodeExample(origin, service, endpoint, lang, appName, appPassword);

  return (
    <article className="docs-endpoint">
      <div className="docs-endpoint-head">
        <button
          type="button"
          className="docs-endpoint-toggle"
          aria-expanded={expanded}
          onClick={onToggle}
        >
          <ChevronRight
            size={16}
            className={`docs-chevron ${expanded ? "open" : ""}`}
            aria-hidden
          />
          <span className="docs-method" data-method={endpoint.method}>
            {endpoint.method}
          </span>
          <span className="docs-endpoint-title">
            <strong>{endpoint.name}</strong>
            <code>{url}</code>
          </span>
        </button>

        <div className="docs-endpoint-meta">
          <span className="pill">{endpoint.group}</span>
          <CopyButton label="Copy URL" value={url} />
        </div>
      </div>

      {expanded && (
        <div className="docs-endpoint-body">
          <p className="docs-endpoint-desc">{endpoint.description}</p>

          {endpoint.multipartHint && (
            <p className="cp-muted">
              Multipart form fields: <code>{endpoint.multipartHint}</code>
            </p>
          )}

          {endpoint.notes?.length ? (
            <ul className="docs-notes">
              {endpoint.notes.map((note) => (
                <li key={note}>{note}</li>
              ))}
            </ul>
          ) : null}

          <div className="docs-code-head">
            <div className="docs-lang-tabs" role="tablist" aria-label={`Code language for ${endpoint.name}`}>
              {LANG_LABELS.map((tab) => (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  aria-selected={lang === tab.id}
                  className={lang === tab.id ? "active" : ""}
                  onClick={() => onChangeLang(tab.id)}
                >
                  {tab.label}
                </button>
              ))}
            </div>
            <CopyButton label="Copy code" value={code} />
          </div>

          <pre className="docs-pre">
            <code>{code}</code>
          </pre>
        </div>
      )}
    </article>
  );
}

export function DocsView({
  activeOrg,
  active = true,
  onSessionInvalid,
  onTrack,
  onServiceThemeChange,
}: {
  activeOrg?: OrganizationMembership;
  active?: boolean;
  onSessionInvalid: () => void;
  onTrack?: AuditTrackFn;
  onServiceThemeChange?: (serviceSlug: string) => void;
}) {
  const [selectedSlug, setSelectedSlug] = useState<ServiceDocSpec["slug"]>("wati");
  const [search, setSearch] = useState("");
  const [groupFilter, setGroupFilter] = useState<string>("");
  const [lang, setLang] = useState<DocLang>("curl");
  const [expandedId, setExpandedId] = useState<string | null>(SERVICE_DOCS[0].endpoints[0].id);

  const [apps, setApps] = useState<ApplicationSummary[]>([]);
  const [appName, setAppName] = useState(DEFAULT_APP_NAME);
  const [appPassword, setAppPassword] = useState(DEFAULT_APP_PASSWORD);
  const [downloadingSlug, setDownloadingSlug] = useState<string | null>(null);
  const [pdfNotice, setPdfNotice] = useState<string | null>(null);
  const [pdfError, setPdfError] = useState<string | null>(null);

  const canReadApps = activeOrg?.permissions.includes("applications:read") ?? false;

  const loadApps = useCallback(async () => {
    if (!activeOrg || !canReadApps) {
      setApps([]);
      return;
    }
    const res = await listApplications(activeOrg.organizationId);
    if (!res.ok) {
      if (res.code === "UNAUTHENTICATED") onSessionInvalid();
      return;
    }
    setApps(res.data);
  }, [activeOrg, canReadApps, onSessionInvalid]);

  useEffect(() => {
    if (active) {
      void loadApps();
    }
  }, [active, loadApps]);

  useEffect(() => {
    if (active) {
      onServiceThemeChange?.(selectedSlug === "unified" ? "" : selectedSlug);
    }
  }, [active, selectedSlug, onServiceThemeChange]);

  const selectedService =
    SERVICE_DOCS.find((s) => s.slug === selectedSlug) ?? SERVICE_DOCS[0];

  const groups = useMemo(() => {
    const seen = new Set<string>();
    for (const ep of selectedService.endpoints) {
      seen.add(ep.group);
    }
    return Array.from(seen);
  }, [selectedService]);

  const needle = search.trim().toLowerCase();
  const filteredEndpoints = useMemo(() => {
    return selectedService.endpoints.filter((ep) => {
      if (groupFilter && ep.group !== groupFilter) return false;
      if (!needle) return true;
      return (
        ep.name.toLowerCase().includes(needle) ||
        ep.path.toLowerCase().includes(needle) ||
        ep.method.toLowerCase().includes(needle) ||
        ep.group.toLowerCase().includes(needle) ||
        ep.description.toLowerCase().includes(needle)
      );
    });
  }, [selectedService, groupFilter, needle]);

  function selectService(service: ServiceDocSpec) {
    setSelectedSlug(service.slug);
    setGroupFilter("");
    setSearch("");
    setExpandedId(service.endpoints[0]?.id ?? null);
    setPdfError(null);
    onTrack?.({
      eventType: "service_open",
      menu: "docs",
      serviceSlug: service.slug === "unified" ? undefined : service.slug,
      actionLabel: `Viewed ${service.name} API docs`,
    });
  }

  async function handleDownloadServicePdf(service: ServiceDocSpec) {
    setDownloadingSlug(service.slug);
    setPdfError(null);
    setPdfNotice(null);
    try {
      await downloadServiceDocPdf(service, { origin, appName, appPassword });
      setPdfNotice(`Downloaded ${service.name} PDF documentation (apiman-${service.slug}-api-docs.pdf).`);
      onTrack?.({
        eventType: "action_click",
        menu: "docs",
        serviceSlug: service.slug === "unified" ? undefined : service.slug,
        actionLabel: `Downloaded ${service.name} API docs PDF`,
      });
    } catch {
      setPdfError(`Could not generate the ${service.name} PDF. Try again.`);
    } finally {
      setDownloadingSlug(null);
    }
  }

  async function handleDownloadAllPdf() {
    setDownloadingSlug("all");
    setPdfError(null);
    setPdfNotice(null);
    try {
      await downloadAllServicesPdf(SERVICE_DOCS, { origin, appName, appPassword });
      setPdfNotice("Downloaded complete multi-service API PDF (apiman-all-services-api-docs.pdf).");
      onTrack?.({
        eventType: "action_click",
        menu: "docs",
        actionLabel: "Downloaded all services API docs PDF",
      });
    } catch {
      setPdfError("Could not generate the complete API docs PDF. Try again.");
    } finally {
      setDownloadingSlug(null);
    }
  }

  const resolvedBaseUrl =
    selectedService.authMode === "api_key"
      ? `${origin}${selectedService.gatewayBaseTemplate}`
      : `${origin}${selectedService.gatewayBaseTemplate.replace("<APPNAME>", appName || DEFAULT_APP_NAME)}`;

  return (
    <div className="cp-section">
      <div className="intro cp-intro">
        <div>
          <h1>API Documentation</h1>
          <p className="cp-lead">
            Integration guides, multi-language code examples using{" "}
            <code>{DEFAULT_APP_NAME}</code> &amp; <code>{DEFAULT_APP_PASSWORD}</code>, and
            downloadable per-service PDF references.
          </p>
        </div>

        <div className="docs-intro-actions">
          <button
            type="button"
            className="cp-secondary"
            disabled={downloadingSlug !== null}
            onClick={() => void handleDownloadAllPdf()}
          >
            <Download size={15} aria-hidden />
            {downloadingSlug === "all" ? "Building PDF..." : "Download All PDF"}
          </button>
          <button
            type="button"
            className="cp-primary"
            disabled={downloadingSlug !== null}
            onClick={() => void handleDownloadServicePdf(selectedService)}
          >
            <FileText size={15} aria-hidden />
            {downloadingSlug === selectedService.slug
              ? "Building PDF..."
              : `Download ${selectedService.name} PDF`}
          </button>
        </div>
      </div>

      {pdfError && (
        <div className="auth-alert cp-alert" role="alert">
          <p>{pdfError}</p>
        </div>
      )}

      {pdfNotice && (
        <div className="cp-success cp-alert" role="status">
          <Check size={16} aria-hidden />
          <span>{pdfNotice}</span>
        </div>
      )}

      <div className="cp-grid">
        <aside className="cp-panel" aria-label="Documented services">
          <div className="cp-panel-header">
            <h2>
              <BookOpen size={17} aria-hidden /> Services
            </h2>
            <span>{SERVICE_DOCS.length} guides</span>
          </div>

          <div className="cp-list">
            {SERVICE_DOCS.map((svc) => (
              <div key={svc.slug} className="docs-service-item">
                <button
                  type="button"
                  className={`cp-list-item ${svc.slug === selectedService.slug ? "selected" : ""}`}
                  onClick={() => selectService(svc)}
                >
                  <div>
                    <strong>{svc.name}</strong>
                    <small>
                      {svc.category} · {svc.endpoints.length} endpoint(s)
                    </small>
                  </div>
                  <span className="pill">
                    {svc.authMode === "app_password" ? "<APPNAME>" : "apm_*"}
                  </span>
                </button>
                <button
                  type="button"
                  className="docs-pdf-mini"
                  aria-label={`Download ${svc.name} PDF`}
                  title={`Download ${svc.name} PDF`}
                  disabled={downloadingSlug !== null}
                  onClick={() => void handleDownloadServicePdf(svc)}
                >
                  <Download size={15} aria-hidden />
                </button>
              </div>
            ))}
          </div>
        </aside>

        <section className="cp-panel" aria-label={`${selectedService.name} API documentation`}>
          <div className="cp-app-header">
            <div>
              <div className="cp-app-title">
                <h2>{selectedService.name}</h2>
                <span className="pill">{selectedService.category}</span>
                <span className="pill good">
                  {selectedService.authMode === "app_password"
                    ? `${DEFAULT_APP_NAME} + ${DEFAULT_APP_PASSWORD}`
                    : "Scoped apm_* Key"}
                </span>
              </div>
              <p className="cp-lead">{selectedService.tagline}</p>
              <p className="cp-muted" style={{ marginTop: "6px" }}>
                Gateway base: <code>{resolvedBaseUrl}</code> · Upstream:{" "}
                <code>{selectedService.upstreamBaseUrl}</code>
              </p>
            </div>
            <div className="cp-actions">
              <button
                type="button"
                className="cp-primary"
                disabled={downloadingSlug !== null}
                onClick={() => void handleDownloadServicePdf(selectedService)}
              >
                <Download size={15} aria-hidden />
                {downloadingSlug === selectedService.slug
                  ? "Building PDF..."
                  : `Download ${selectedService.name} PDF`}
              </button>
            </div>
          </div>

          <div className="docs-creds-bar" aria-label="Placeholder credentials for examples">
            <div className="docs-cred-field">
              <label htmlFor="docs-app-name">
                <span>
                  <KeyRound size={13} aria-hidden style={{ verticalAlign: "-2px", marginRight: 5 }} />
                  Application Slug (<code>{DEFAULT_APP_NAME}</code>)
                </span>
                {appName !== DEFAULT_APP_NAME && (
                  <button
                    type="button"
                    className="cp-link"
                    onClick={() => setAppName(DEFAULT_APP_NAME)}
                  >
                    <RotateCcw size={12} aria-hidden /> Reset
                  </button>
                )}
              </label>
              <div className="docs-cred-inputs">
                {apps.length > 0 && (
                  <select
                    aria-label="Choose application slug for docs"
                    value={apps.some((a) => a.slug === appName) ? appName : ""}
                    onChange={(e) => setAppName(e.target.value || DEFAULT_APP_NAME)}
                  >
                    <option value="">Use {DEFAULT_APP_NAME} placeholder</option>
                    {apps.map((a) => (
                      <option key={a.id} value={a.slug}>
                        {a.name} ({a.slug})
                      </option>
                    ))}
                  </select>
                )}
                <input
                  id="docs-app-name"
                  type="text"
                  value={appName}
                  onChange={(e) => setAppName(e.target.value)}
                  placeholder={DEFAULT_APP_NAME}
                />
              </div>
            </div>

            <div className="docs-cred-field">
              <label htmlFor="docs-app-password">
                <span>
                  Bearer Password (<code>{DEFAULT_APP_PASSWORD}</code>)
                </span>
                {appPassword !== DEFAULT_APP_PASSWORD && (
                  <button
                    type="button"
                    className="cp-link"
                    onClick={() => setAppPassword(DEFAULT_APP_PASSWORD)}
                  >
                    <RotateCcw size={12} aria-hidden /> Reset
                  </button>
                )}
              </label>
              <div className="docs-cred-inputs">
                <input
                  id="docs-app-password"
                  type="text"
                  value={appPassword}
                  onChange={(e) => setAppPassword(e.target.value)}
                  placeholder={DEFAULT_APP_PASSWORD}
                />
              </div>
            </div>
          </div>

          <div className="docs-auth-box">
            <div className="cp-panel-header">
              <h3>Authentication &amp; Headers</h3>
              <CopyButton label="Copy base URL" value={resolvedBaseUrl} />
            </div>
            <p>{selectedService.authSummary}</p>

            <div className="docs-header-table">
              {selectedService.headers.map((header) => (
                <div key={header.name} className="docs-header-row">
                  <strong>{header.name}</strong>
                  <code>
                    {header.value
                      .replace(DEFAULT_APP_PASSWORD, appPassword || DEFAULT_APP_PASSWORD)
                      .replace(DEFAULT_APP_NAME, appName || DEFAULT_APP_NAME)}
                  </code>
                  <span className={`pill ${header.required ? "good" : ""}`}>
                    {header.required ? "Required" : "Optional"}
                  </span>
                  <span className="cp-muted">{header.note}</span>
                </div>
              ))}
            </div>

            <ul className="docs-notes">
              {selectedService.rateLimitNotes.map((note) => (
                <li key={note}>{note}</li>
              ))}
            </ul>
          </div>

          <div className="cp-subblock">
            <div className="cp-panel-header">
              <div>
                <h3>{selectedService.name} Endpoints</h3>
                <span className="cp-muted">
                  Click any endpoint to inspect request format and copy cURL, JavaScript, or Python code.
                </span>
              </div>
              <span>
                {filteredEndpoints.length} of {selectedService.endpoints.length} shown
              </span>
            </div>

            <div className="docs-toolbar">
              <div className="cp-search-wrap">
                <Search size={15} className="cp-search-icon" aria-hidden />
                <input
                  type="search"
                  className="cp-search-input"
                  aria-label={`Search ${selectedService.name} endpoints`}
                  placeholder={`Search ${selectedService.name} endpoints (name, path, method)...`}
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                />
              </div>
            </div>

            {groups.length > 1 && (
              <div className="audit-chips" role="group" aria-label="Filter endpoints by category">
                <button
                  type="button"
                  className="audit-chip"
                  aria-pressed={groupFilter === ""}
                  onClick={() => setGroupFilter("")}
                >
                  All <small>{selectedService.endpoints.length}</small>
                </button>
                {groups.map((grp) => {
                  const count = selectedService.endpoints.filter((e) => e.group === grp).length;
                  return (
                    <button
                      key={grp}
                      type="button"
                      className="audit-chip"
                      aria-pressed={groupFilter === grp}
                      onClick={() => setGroupFilter(grp === groupFilter ? "" : grp)}
                    >
                      {grp} <small>{count}</small>
                    </button>
                  );
                })}
              </div>
            )}

            {filteredEndpoints.length > 0 ? (
              <div className="docs-endpoint-list">
                {filteredEndpoints.map((ep) => (
                  <EndpointCard
                    key={ep.id}
                    service={selectedService}
                    endpoint={ep}
                    expanded={expandedId === ep.id}
                    lang={lang}
                    appName={appName}
                    appPassword={appPassword}
                    onToggle={() => setExpandedId((prev) => (prev === ep.id ? null : ep.id))}
                    onChangeLang={setLang}
                  />
                ))}
              </div>
            ) : (
              <p className="cp-empty">
                No endpoints matched &ldquo;{search.trim()}&rdquo;.
              </p>
            )}
          </div>
        </section>
      </div>
    </div>
  );
}
