import { useState } from "react";
import {
  buildExportQueryString,
  connectedAppFileUrl,
  fetchConnectedAppReports,
  isSafeHttpsUrl,
} from "./connectedApps";

const IP_REPORT_ORIGIN = "https://ipreport.mapims.edu.in";

function str(v: unknown): string {
  if (v === null || v === undefined) return "";
  if (typeof v === "string") return v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  return "";
}

function obj(v: unknown): Record<string, unknown> | null {
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

function arr(v: unknown): Record<string, unknown>[] {
  return Array.isArray(v) ? v.map(obj).filter((x): x is Record<string, unknown> => !!x) : [];
}

function isoToDmy(iso: string): string {
  const m = iso.match(/^(\d{4})-(\d{2})-(\d{2})$/);
  return m ? `${m[3]}-${m[2]}-${m[1]}` : iso;
}

function toProxiedReportUrl(
  orgId: string,
  rawUrl: string | null | undefined,
  fileName: string,
  download = false,
): string | null {
  if (!rawUrl || !isSafeHttpsUrl(rawUrl, IP_REPORT_ORIGIN)) return null;
  try {
    const parsed = new URL(rawUrl);
    return connectedAppFileUrl(orgId, "ip-report", `${parsed.pathname}${parsed.search}`, {
      download,
      name: fileName,
    });
  } catch {
    return null;
  }
}

function ReportFetchLinks({
  orgId,
  csrf,
  ipNo,
  uhid,
  date,
  labState,
  summaryState,
}: {
  orgId: string;
  csrf: string;
  ipNo?: string;
  uhid?: string;
  date?: string;
  labState?: string;
  summaryState?: string;
}) {
  const [loading, setLoading] = useState(false);
  const [links, setLinks] = useState<{
    lab?: string | null;
    summary?: string | null;
    zip?: string | null;
  } | null>(null);
  const [err, setErr] = useState("");

  async function load() {
    setLoading(true);
    setErr("");
    try {
      const res = await fetchConnectedAppReports(orgId, csrf, "ip-report", {
        ipnumber: ipNo || undefined,
        uhid: !ipNo ? uhid || undefined : undefined,
      });
      if (!res.ok) {
        setErr("No lab or summary PDF available via API yet.");
      } else {
        const lab = res.reports?.lab?.available ? res.reports.lab.downloadUrl : null;
        const summary = res.reports?.summary?.available ? res.reports.summary.downloadUrl : null;
        const zip = res.reports?.zip?.available ? res.reports.zip.downloadUrl : null;
        if (!lab && !summary && !zip) {
          setErr("Checked Report API — no PDF ready for this patient yet.");
        }
        setLinks({ lab, summary, zip });
      }
    } catch {
      setErr("Could not check report API.");
    } finally {
      setLoading(false);
    }
  }

  if (!ipNo && !uhid) return null;

  const idLabel = ipNo || uhid || "Patient";
  const makeDownloadUrl = (type: "lab" | "summary" | "zip", name: string) =>
    connectedAppFileUrl(
      orgId,
      "ip-report",
      `/api/reports/download?${buildExportQueryString({
        type,
        ipnumber: ipNo || undefined,
        uhid: !ipNo ? uhid || undefined : undefined,
        date: date || undefined,
      })}`,
      { download: type === "zip", name },
    );

  const knowsAvailability = labState !== undefined || summaryState !== undefined;
  const labReady = labState === "ready";
  const summaryReady = summaryState === "ready";

  const labUrl = links
    ? toProxiedReportUrl(orgId, links.lab, `Lab-Report-${idLabel}.pdf`)
    : !knowsAvailability || labReady
      ? makeDownloadUrl("lab", `Lab-Report-${idLabel}.pdf`)
      : null;
  const sumUrl = links
    ? toProxiedReportUrl(orgId, links.summary, `Discharge-Summary-${idLabel}.pdf`)
    : !knowsAvailability || summaryReady
      ? makeDownloadUrl("summary", `Discharge-Summary-${idLabel}.pdf`)
      : null;
  const zipUrl = links
    ? toProxiedReportUrl(orgId, links.zip, `Reports-${idLabel}.zip`, true)
    : labReady && summaryReady
      ? makeDownloadUrl("zip", `Reports-${idLabel}.zip`)
      : null;

  return (
    <div className="guide-exports">
      {labUrl && (
        <a className="guide-link-btn" href={labUrl} target="_blank" rel="noopener noreferrer">
          Open Lab PDF
        </a>
      )}
      {sumUrl && (
        <a className="guide-link-btn" href={sumUrl} target="_blank" rel="noopener noreferrer">
          Open Summary PDF
        </a>
      )}
      {zipUrl && (
        <a className="guide-link-btn" href={zipUrl} target="_blank" rel="noopener noreferrer">
          Download ZIP
        </a>
      )}
      {knowsAvailability && !labReady && !summaryReady && !links && (
        <button type="button" disabled={loading} onClick={() => void load()}>
          {loading ? "Checking API…" : "Check Report API"}
        </button>
      )}
      <a className="guide-link-btn" href={IP_REPORT_ORIGIN} target="_blank" rel="noopener noreferrer">
        IP Report Site ↗
      </a>
      {err && <small role="alert">{err}</small>}
    </div>
  );
}

function ProxyExportLinks({
  orgId,
  basePath,
  query,
  formats,
  extra,
}: {
  orgId: string;
  basePath: string;
  query: Record<string, unknown> | null;
  formats: { ext: string; label: string }[];
  extra?: Record<string, string>;
}) {
  if (!query) return null;
  return (
    <div className="guide-exports">
      {formats.map(({ ext, label }) => {
        const qs = buildExportQueryString(query, { ...(extra ?? {}), format: ext });
        const href = connectedAppFileUrl(orgId, "ip-report", `${basePath}?${qs}`, {
          download: ext !== "pdf",
          name: `ip-report.${ext}`,
        });
        return (
          <a key={ext} className="guide-link-btn" href={href} target="_blank" rel="noopener noreferrer">
            {label}
          </a>
        );
      })}
    </div>
  );
}

function renderSingleBlock(block: Record<string, unknown>, orgId: string, csrf: string, idx: number) {
  const btype = str(block.type);
  const title = str(block.title) || btype;

  // 1) AOSTA HIS / EMR Lab Report Lookup (OP & IP PDF)
  if (btype === "labLookup") {
    if (!block.found) {
      return (
        <div key={idx} className="ip-report-block">
          <strong>AOSTA HIS / EMR lookup · {str(block.id)}</strong>
          <small>No lab records found for {str(block.range)}. Try asking for a wider date range (up to 1 year).</small>
        </div>
      );
    }
    const day = str(block.day);
    const lookupId = str(block.lookupId);
    const fileName = str(block.fileName) || `Lab-Report-${str(block.id)}.pdf`;
    const p = obj(block.patient);
    const upstreamPath = `/api/assistant/lookup/${encodeURIComponent(day)}/${encodeURIComponent(lookupId)}.pdf?name=${encodeURIComponent(fileName)}`;
    const openUrl = connectedAppFileUrl(orgId, "ip-report", upstreamPath, { name: fileName });
    const dlUrl = connectedAppFileUrl(orgId, "ip-report", `${upstreamPath}&download=1`, {
      download: true,
      name: fileName,
    });
    return (
      <div key={idx} className="ip-report-block">
        <strong>
          AOSTA HIS Lab Report · {str(p?.name) || str(block.id)} ({str(p?.type) || "EMR"})
        </strong>
        <small>
          {[
            str(p?.ipNo),
            str(p?.uhid) && `UHID ${str(p?.uhid)}`,
            str(p?.age),
            str(p?.sex),
            str(block.range),
            block.tests !== undefined && `${str(block.tests)} tests`,
            block.dates !== undefined && `${str(block.dates)} day(s)`,
          ]
            .filter(Boolean)
            .join(" · ")}
        </small>
        <div className="guide-exports">
          <a className="guide-link-btn" href={openUrl} target="_blank" rel="noopener noreferrer">
            Open PDF
          </a>
          <a className="guide-link-btn" href={dlUrl} target="_blank" rel="noopener noreferrer">
            Download PDF
          </a>
          <a className="guide-link-btn" href={IP_REPORT_ORIGIN} target="_blank" rel="noopener noreferrer">
            IP Report Site ↗
          </a>
        </div>
      </div>
    );
  }

  // 2) Bundled multi-result file export (#1, #2 -> PDF/Excel/CSV)
  if (btype === "chatExport") {
    const day = str(block.day);
    const id = str(block.id);
    const fmt = str(block.format) || "pdf";
    const filename = str(block.filename) || `ask-ai-results.${fmt}`;
    const upstreamPath = `/api/assistant/export/${encodeURIComponent(day)}/${encodeURIComponent(id)}.${encodeURIComponent(fmt)}?name=${encodeURIComponent(filename)}`;
    const openUrl = connectedAppFileUrl(orgId, "ip-report", upstreamPath, { name: filename });
    const dlUrl = connectedAppFileUrl(orgId, "ip-report", `${upstreamPath}&download=1`, {
      download: true,
      name: filename,
    });
    const kb = Math.max(1, Math.round(Number(block.size ?? 0) / 1024));
    return (
      <div key={idx} className="ip-report-block">
        <strong>{filename}</strong>
        <small>
          {fmt.toUpperCase()} · {kb} KB
          {Array.isArray(block.results) ? ` · ${block.results.map((n) => `#${n}`).join(", ")}` : ""}
        </small>
        <div className="guide-exports">
          {fmt === "pdf" && (
            <a className="guide-link-btn" href={openUrl} target="_blank" rel="noopener noreferrer">
              Open PDF
            </a>
          )}
          <a className="guide-link-btn" href={dlUrl} target="_blank" rel="noopener noreferrer">
            Download {fmt.toUpperCase()}
          </a>
        </div>
      </div>
    );
  }

  // 3) Portal live status
  if (btype === "status") {
    const sections = arr(block.sections);
    return (
      <div key={idx} className="ip-report-block">
        <strong>{title || "IP Report Portal Status"}</strong>
        {sections.map((sec, sIdx) => (
          <div key={sIdx} className="ip-report-status-sec">
            <small><b>{str(sec.title)}</b></small>
            <div className="ip-report-kv">
              {arr(sec.rows).map((row, rIdx) => (
                <span key={rIdx} data-tone={str(row.tone)}>
                  {str(row.label)}: <b>{str(row.value)}</b>
                </span>
              ))}
            </div>
          </div>
        ))}
      </div>
    );
  }

  // 4) Discharge report (with Excel/PDF/CSV proxy downloads!)
  if (btype === "dischargeReport") {
    const totals = obj(block.totals);
    const wa = obj(totals?.whatsapp);
    const depts = arr(totals?.byDepartment);
    const rows = arr(block.rows);
    return (
      <div key={idx} className="ip-report-block">
        <strong>{title}</strong>
        {totals && (
          <div className="ip-report-kv">
            <span>Patients: <b>{str(totals.patients)}</b></span>
            <span>Lab ready: <b>{str(totals.labReady)}</b></span>
            <span>Summaries: <b>{str(totals.summaryReady)}</b></span>
            {Number(totals.noSummary ?? 0) > 0 && <span>No Summary: <b>{str(totals.noSummary)}</b></span>}
            {wa && (
              <>
                <span>Read: <b>{str(wa.read)}</b></span>
                <span>Delivered: <b>{str(wa.delivered)}</b></span>
                <span>Failed: <b>{str(wa.failed)}</b></span>
                <span>Not sent: <b>{str(wa.notSent)}</b></span>
              </>
            )}
          </div>
        )}
        {depts.length > 0 && (
          <small>{depts.slice(0, 6).map((d) => `${str(d.department)}: ${str(d.patients)}`).join(" · ")}</small>
        )}
        {rows.length > 0 && (
          <div className="guide-results">
            {rows.slice(0, 10).map((r, rIdx) => (
              <article key={rIdx}>
                <strong>{str(r.name)} ({str(r.ipNo)})</strong>
                <small>
                  {[str(r.department), str(r.doctor), str(r.dischargedAt), str(r.lab), str(r.summary), str(r.whatsapp)]
                    .filter(Boolean)
                    .join(" · ")}
                </small>
                <ReportFetchLinks
                  orgId={orgId}
                  csrf={csrf}
                  ipNo={str(r.ipNo)}
                  date={str(r.date)}
                  labState={str(r.lab) || undefined}
                  summaryState={str(r.summary) || undefined}
                />
              </article>
            ))}
            {rows.length > 10 && <small>Showing 10 of {rows.length}. Download below for all rows.</small>}
          </div>
        )}
        <ProxyExportLinks
          orgId={orgId}
          basePath="/api/discharges/export"
          query={obj(block.query)}
          formats={[
            { ext: "xlsx", label: "Excel" },
            { ext: "pdf", label: "PDF" },
            { ext: "csv", label: "CSV" },
          ]}
        />
      </div>
    );
  }

  // 5) WhatsApp monitor report (patient-wise & message-wise + exports!)
  if (btype === "whatsappReport") {
    const t = obj(block.totals);
    const patients = arr(block.patients);
    const messages = arr(block.messages);
    return (
      <div key={idx} className="ip-report-block">
        <strong>{title}</strong>
        {t && (
          <div className="ip-report-kv">
            <span>Patients: <b>{str(t.patients)}</b></span>
            <span>Messages: <b>{str(t.messages)}</b></span>
            <span>Sent: <b>{str(t.sent)}</b></span>
            <span>Delivered: <b>{str(t.delivered)}</b></span>
            <span>Read: <b>{str(t.read)}</b></span>
            <span>Failed: <b>{str(t.failed)}</b></span>
          </div>
        )}
        {(patients.length > 0 || messages.length > 0) && (
          <div className="guide-results">
            {(patients.length ? patients : messages).slice(0, 8).map((r, rIdx) => (
              <article key={rIdx}>
                <strong>{str(r.patientName) || str(r.ipNo) || `Item ${rIdx + 1}`}</strong>
                <small>
                  {[str(r.ipNo), str(r.department), str(r.document), str(r.status), str(r.reason)]
                    .filter(Boolean)
                    .join(" · ")}
                </small>
              </article>
            ))}
          </div>
        )}
        <ProxyExportLinks
          orgId={orgId}
          basePath="/api/admin/whatsapp/export"
          query={obj(block.query)}
          extra={{ view: str(block.view) === "messages" ? "messages" : "patients" }}
          formats={[
            { ext: "xlsx", label: "Excel" },
            { ext: "pdf", label: "PDF" },
            { ext: "csv", label: "CSV" },
            { ext: "json", label: "JSON" },
          ]}
        />
      </div>
    );
  }

  // 6) Patient list cards (`patients`)
  if (btype === "patients") {
    const patients = arr(block.patients);
    return (
      <div key={idx} className="ip-report-block">
        <strong>{title}</strong>
        <div className="guide-results">
          {patients.slice(0, 12).map((p, pIdx) => (
            <article key={pIdx}>
              <strong>{str(p.name) || "Patient"} ({str(p.ipNo)})</strong>
              <small>
                {[str(p.regNo) && `UHID ${str(p.regNo)}`, str(p.department), str(p.date) && isoToDmy(str(p.date))]
                  .filter(Boolean)
                  .join(" · ")}
              </small>
              <ReportFetchLinks
                orgId={orgId}
                csrf={csrf}
                ipNo={str(p.ipNo)}
                uhid={str(p.regNo)}
                date={str(p.date)}
              />
            </article>
          ))}
        </div>
      </div>
    );
  }

  // 7) Cross-patient lab results (`labResults`)
  if (btype === "labResults") {
    const rows = arr(block.rows);
    return (
      <div key={idx} className="ip-report-block">
        <strong>
          {str(block.total)} result(s) · {str(block.patients)} patient(s)
        </strong>
        {Array.isArray(block.matchedTests) && block.matchedTests.length > 0 && (
          <small>{block.matchedTests.slice(0, 4).map(String).join(" · ")}</small>
        )}
        <div className="guide-results">
          {rows.slice(0, 12).map((r, rIdx) => (
            <article key={rIdx}>
              <strong>{str(r.name)} ({str(r.ipNo)})</strong>
              <small>
                {[str(r.test), `= ${str(r.value)}`, str(r.status), str(r.resultDate)]
                  .filter(Boolean)
                  .join(" · ")}
              </small>
              <ReportFetchLinks orgId={orgId} csrf={csrf} ipNo={str(r.ipNo)} date={str(r.dischargeDate)} />
            </article>
          ))}
        </div>
      </div>
    );
  }

  // 8) Patient full details (`patientDetails`)
  if (btype === "patientDetails") {
    const record = obj(block.record);
    const fields = arr(block.fields);
    const abnormal = arr(obj(block.labs)?.abnormal);
    return (
      <div key={idx} className="ip-report-block">
        <strong>{title}</strong>
        <div className="ip-report-kv">
          {fields.slice(0, 12).map((f, fIdx) => (
            <span key={fIdx}>
              {str(f.label)}: <b>{str(f.value)}</b>
            </span>
          ))}
        </div>
        {abnormal.length > 0 && (
          <small>
            Out of range: {abnormal.slice(0, 8).map((l) => `${str(l.test)} ${str(l.value)}`).join(" · ")}
          </small>
        )}
        <ReportFetchLinks
          orgId={orgId}
          csrf={csrf}
          ipNo={str(record?.ipNo)}
          uhid={str(record?.regNo)}
          date={str(record?.date)}
        />
      </div>
    );
  }

  // 9) Patient timeline (`journey`)
  if (btype === "journey") {
    const steps = arr(block.steps);
    return (
      <div key={idx} className="ip-report-block">
        <strong>{title}</strong>
        <div className="guide-results">
          {steps.slice(0, 16).map((st, sIdx) => (
            <article key={sIdx}>
              <strong>{str(st.lane).toUpperCase()} · {str(st.title)}</strong>
              <small>{[str(st.at), str(st.detail)].filter(Boolean).join(" · ")}</small>
            </article>
          ))}
        </div>
      </div>
    );
  }

  // 10) Patient/date comparison (`compare`)
  if (btype === "compare") {
    const sum = obj(block.summary);
    const labs = arr(block.labs);
    return (
      <div key={idx} className="ip-report-block">
        <strong>{title}</strong>
        {sum && (
          <div className="ip-report-kv">
            <span>Compared: <b>{str(sum.testsCompared)}</b></span>
            <span>Changed: <b>{str(sum.changed)}</b></span>
            <span>Out of range A: <b>{str(sum.abnormalA)}</b></span>
            <span>Out of range B: <b>{str(sum.abnormalB)}</b></span>
          </div>
        )}
        <div className="guide-results">
          {labs.slice(0, 12).map((l, lIdx) => (
            <article key={lIdx}>
              <strong>{str(l.test)}</strong>
              <small>
                A: {str(obj(l.a)?.value) || "—"} → B: {str(obj(l.b)?.value) || "—"}
                {l.diff !== null && l.diff !== undefined ? ` (${Number(l.diff) > 0 ? "+" : ""}${str(l.diff)})` : ""}
              </small>
            </article>
          ))}
        </div>
      </div>
    );
  }

  // 11) Navigation / Download fallback
  if (btype === "navigate") {
    return (
      <div key={idx} className="ip-report-block">
        <a className="guide-link-btn" href={IP_REPORT_ORIGIN} target="_blank" rel="noopener noreferrer">
          Open on IP Report Website ↗
        </a>
      </div>
    );
  }

  if (btype === "download") {
    const p = obj(block.patient);
    return (
      <div key={idx} className="ip-report-block">
        <strong>{title || "Download PDF"}</strong>
        <ReportFetchLinks
          orgId={orgId}
          csrf={csrf}
          ipNo={str(p?.ipNo)}
          uhid={str(p?.regNo)}
          date={str(p?.date)}
        />
      </div>
    );
  }

  return (
    <div key={idx} className="ip-report-block">
      <strong>{title}</strong>
    </div>
  );
}

export function IpReportBlocks({
  reply,
  blocks,
  orgId,
  csrf,
}: {
  reply?: string;
  blocks: Record<string, unknown>[];
  orgId: string;
  csrf: string;
}) {
  return (
    <section className="archive-report ip-report-blocks" aria-label="IP Report results">
      <div className="ip-report-blocks-head">
        <b>IP Report · Lab, Discharge &amp; AOSTA HIS</b>
        <span className="copilot-source-badge" data-source="app">
          ip-report app
        </span>
      </div>
      {reply && <p className="ip-report-reply">{reply}</p>}
      <small>
        Powered directly by ip-report (includes AOSTA HIS / EMR lookups). PDFs open securely via APIMAN proxy or on{" "}
        <a href={IP_REPORT_ORIGIN} target="_blank" rel="noopener noreferrer">
          ipreport.mapims.edu.in
        </a>
        .
      </small>
      {blocks.map((block, idx) => renderSingleBlock(block, orgId, csrf, idx))}
    </section>
  );
}
