import { useState } from "react";
import { type ArchiveReport, downloadFile } from "./archiveSearch";
import { downloadTable } from "./assistantReport";
export function ArchiveResults({
  report,
  org,
  csrf,
}: {
  report: ArchiveReport;
  org: string;
  csrf: string;
}) {
  const [limit, more] = useState(20);
  const [error, setError] = useState("");
  const { items, query } = report;
  const subjects: Record<string, string> = {
    all: "WATI attachments",
    patients: "Patient reports",
    uhid: "UHID " + query.term,
    name: "Patient name · " + query.term,
    phone: "Recipient · " + query.term,
  };
  const condition = [
    query.patient && (query.patient.op === "uhid" ? "UHID " : "") + query.patient.term + " ·",
    subjects[query.op] ?? query.term,
    (
      {
        gt: ">",
        lt: "<",
        eq: "=",
        gte: "≥",
        lte: "≤",
        group: "shared by different IP numbers",
        positive: "positive",
        negative: "negative",
      } as Record<string, string>
    )[query.op],
    query.value,
  ]
    .filter((v) => v != null)
    .join(" ");
  const caption =
    "WATI · " +
    condition +
    " · " +
    query.period +
    " · " +
    report.checked +
    " archived files checked, " +
    report.incomplete +
    " incomplete. Verify against the original. Recipient numbers may belong to caregivers.";
  return (
    <section className="archive-report">
      <b>
        {condition} · {query.period}
      </b>
      <small>
        One entry per matching attachment. Check the original before relying on
        extracted values. Phone numbers identify recipients.
      </small>
      <div className="guide-results">
        {items.slice(0, limit).map((hit) => (
          <article key={hit.id}>
            <strong>
              {hit.patient || "Name unavailable"} {hit.ip}
            </strong>
            <div>
              {hit.application} · {new Date(hit.sent).toLocaleString()}
            </div>
            <div>
              Recipient · {hit.phone || "Unknown or batch"} ·{" "}
              {hit.delivery || "Delivery unknown"}
            </div>
            {hit.line && <blockquote>{hit.line}</blockquote>}
            <small>
              {[
                hit.template,
                hit.file,
                hit.page,
                hit.method,
                hit.status,
                hit.imported ? "Fetched later" : "",
              ]
                .filter(Boolean)
                .join(" · ")}
            </small>
            {[
              "indexed",
              "partial",
              "unreadable",
              "unsupported",
              "extract",
            ].includes(hit.status) && (
              <button
                onClick={() =>
                  void downloadFile(org, csrf, hit).catch(() =>
                    setError(
                      "File unavailable. Check your access or retention period.",
                    ),
                  )
                }
              >
                Download original
              </button>
            )}
          </article>
        ))}
        {limit < items.length && (
          <button onClick={() => more(limit + 20)}>Show more</button>
        )}
      </div>
      <div className="guide-exports">
        {["PDF", "Excel", "CSV", "JSON"].map((f) => (
          <button
            key={f}
            onClick={() =>
              void downloadTable(
                items.map((r) => ({
                  Filter: condition,
                  Period: query.period,
                  Patient: r.patient,
                  IP: r.ip,
                  Recipient: r.phone,
                  Application: r.application,
                  Sent: new Date(r.sent).toISOString(),
                  Delivery: r.delivery,
                  Template: r.template,
                  Value: r.value,
                  Evidence: r.line,
                  Page: r.page,
                  Method: r.method,
                  File: r.file,
                  Status: r.status,
                  Imported: r.imported,
                  Request: r.request,
                })),
                f,
                caption,
              ).catch(() => setError("Could not generate the report."))
            }
          >
            {f}
          </button>
        ))}
      </div>
      {error && <small role="alert">{error}</small>}
    </section>
  );
}
