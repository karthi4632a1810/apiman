import { useState } from "react";
import { fetchConnectedAppReports, isSafeHttpsUrl } from "./connectedApps";

const IP_REPORT_ORIGIN = "https://ipreport.mapims.edu.in";

function str(v: unknown): string {
  if (v === null || v === undefined) return "";
  if (typeof v === "string") return v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  return "";
}

function arr(v: unknown): Record<string, unknown>[] {
  return Array.isArray(v)
    ? v.filter((x): x is Record<string, unknown> => !!x && typeof x === "object" && !Array.isArray(x))
    : [];
}

function ReportFetchLinks({
  orgId,
  csrf,
  ipNo,
  uhid,
}: {
  orgId: string;
  csrf: string;
  ipNo?: string;
  uhid?: string;
}) {
  const [loading, setLoading] = useState(false);
  const [links, setLinks] = useState<{ lab?: string | null; summary?: string | null; zip?: string | null } | null>(null);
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
        setErr("Report PDFs unavailable.");
      } else {
        setLinks({
          lab: res.reports?.lab?.available ? res.reports.lab.downloadUrl : null,
          summary: res.reports?.summary?.available ? res.reports.summary.downloadUrl : null,
          zip: res.reports?.zip?.available ? res.reports.zip.downloadUrl : null,
        });
      }
    } catch {
      setErr("Could not fetch report links.");
    } finally {
      setLoading(false);
    }
  }

  if (!ipNo && !uhid) return null;
  if (!links) {
    return (
      <div className="guide-exports">
        <button type="button" disabled={loading} onClick={() => void load()}>
          {loading ? "Loading PDFs…" : "Get Lab / Summary PDFs"}
        </button>
        {err && <small role="alert">{err}</small>}
      </div>
    );
  }
  const hasAny =
    isSafeHttpsUrl(links.lab, IP_REPORT_ORIGIN) ||
    isSafeHttpsUrl(links.summary, IP_REPORT_ORIGIN) ||
    isSafeHttpsUrl(links.zip, IP_REPORT_ORIGIN);
  if (!hasAny) return <small>No PDF files available yet for this stay.</small>;
  return (
    <div className="guide-exports">
      {isSafeHttpsUrl(links.lab, IP_REPORT_ORIGIN) && (
        <a className="guide-link-btn" href={links.lab!} target="_blank" rel="noopener noreferrer">
          Lab PDF
        </a>
      )}
      {isSafeHttpsUrl(links.summary, IP_REPORT_ORIGIN) && (
        <a className="guide-link-btn" href={links.summary!} target="_blank" rel="noopener noreferrer">
          Summary PDF
        </a>
      )}
      {isSafeHttpsUrl(links.zip, IP_REPORT_ORIGIN) && (
        <a className="guide-link-btn" href={links.zip!} target="_blank" rel="noopener noreferrer">
          ZIP
        </a>
      )}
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
        <b>IP Report · Lab &amp; Discharge Data</b>
        <span className="copilot-source-badge" data-source="app">
          ip-report app
        </span>
      </div>
      {reply && <p className="ip-report-reply">{reply}</p>}
      <small>Fetched privately from ip-report. Not saved in APIMAN chat memory or voice.</small>
      {blocks.map((block, idx) => {
        const btype = str(block.type);
        const title = str(block.title) || btype;
        const rows = arr(block.rows ?? block.items ?? block.results ?? block.timeline ?? block.events);
        const totals =
          block.totals && typeof block.totals === "object" && !Array.isArray(block.totals)
            ? (block.totals as Record<string, unknown>)
            : null;
        const patient =
          block.patient && typeof block.patient === "object" && !Array.isArray(block.patient)
            ? (block.patient as Record<string, unknown>)
            : null;
        const depts = totals ? arr(totals.byDepartment) : [];
        const wa =
          totals?.whatsapp && typeof totals.whatsapp === "object" && !Array.isArray(totals.whatsapp)
            ? (totals.whatsapp as Record<string, unknown>)
            : null;

        return (
          <div key={idx} className="ip-report-block">
            {title && <strong>{title}</strong>}
            {totals && (
              <div className="ip-report-kv">
                {totals.patients !== undefined && <span>Patients: <b>{str(totals.patients)}</b></span>}
                {totals.labReady !== undefined && <span>Lab ready: <b>{str(totals.labReady)}</b></span>}
                {totals.summaryReady !== undefined && <span>Summary ready: <b>{str(totals.summaryReady)}</b></span>}
                {wa?.delivered !== undefined && <span>Delivered: <b>{str(wa.delivered)}</b></span>}
                {wa?.read !== undefined && <span>Read: <b>{str(wa.read)}</b></span>}
                {wa?.failed !== undefined && <span>Failed: <b>{str(wa.failed)}</b></span>}
              </div>
            )}
            {depts.length > 0 && (
              <small>
                {depts.map((d) => `${str(d.department)}: ${str(d.patients ?? d.count)}`).join(" · ")}
              </small>
            )}
            {patient && (
              <article>
                <strong>
                  {str(patient.name) || "Patient"} {str(patient.ipNo) && `(${str(patient.ipNo)})`}
                </strong>
                <div>
                  {[
                    str(patient.uhid) && `UHID ${str(patient.uhid)}`,
                    str(patient.department),
                    str(patient.doctor) && `Dr. ${str(patient.doctor)}`,
                    str(patient.dischargeDate) && `Discharged ${str(patient.dischargeDate)}`,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </div>
                {str(patient.diagnosis) && <small>Diagnosis: {str(patient.diagnosis)}</small>}
                <ReportFetchLinks
                  orgId={orgId}
                  csrf={csrf}
                  ipNo={str(patient.ipNo)}
                  uhid={str(patient.uhid)}
                />
              </article>
            )}
            {rows.length > 0 && (
              <div className="guide-results">
                {rows.slice(0, 15).map((r, rIdx) => {
                  const name = str(r.name ?? r.patientName ?? r.test ?? r.testName ?? r.label ?? r.event);
                  const ipNo = str(r.ipNo ?? r.ipNumber ?? r.ip);
                  const uhid = str(r.uhid ?? r.regNo);
                  const meta = [
                    uhid && `UHID ${uhid}`,
                    str(r.department),
                    str(r.date ?? r.dischargeDate ?? r.at ?? r.reportedAt),
                    str(r.value) && `Value: ${str(r.value)}${str(r.unit) ? ` ${str(r.unit)}` : ""}`,
                    str(r.status ?? r.flag ?? r.rangeStatus),
                    str(r.whatsappStatus),
                  ]
                    .filter(Boolean)
                    .join(" · ");
                  return (
                    <article key={rIdx}>
                      <strong>
                        {name || ipNo || uhid || `Record ${rIdx + 1}`}{" "}
                        {name && ipNo ? `(${ipNo})` : ""}
                      </strong>
                      {meta && <small>{meta}</small>}
                      {(str(r.detail) || str(r.message)) && (
                        <blockquote>{str(r.detail) || str(r.message)}</blockquote>
                      )}
                      {(ipNo || uhid) && (
                        <ReportFetchLinks orgId={orgId} csrf={csrf} ipNo={ipNo} uhid={uhid} />
                      )}
                    </article>
                  );
                })}
                {rows.length > 15 && <small>Showing first 15 of {rows.length} rows.</small>}
              </div>
            )}
          </div>
        );
      })}
    </section>
  );
}
