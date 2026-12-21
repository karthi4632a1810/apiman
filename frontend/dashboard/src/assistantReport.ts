import type { AnalyticsSummary, RequestLogItem } from "./watiAnalytics";

export function searchTerms(question: string) {
  const number = question.match(/\+?\d[\d -]{5,}\d/)?.[0].replace(/\D/g, "");
  const quoted = question.match(/["“]([^"”]+)["”]/);
  const text = question.match(
    /(?:name(?: is)?|find|search for|sent to|message to)\s+([\p{L}]+)/iu,
  );
  return {
    number,
    text: (
      quoted?.[1] ||
      (number ||
      /^(who|which|all|the|how|what|wati|videos?|messages?|calls?)$/i.test(
        text?.[1] ?? "",
      )
        ? undefined
        : text?.[1])
    )?.toLowerCase(),
    video: /\bvideos?\b/i.test(question),
    pdf: /\bpdf\b/i.test(question) && !/report|export/i.test(question),
  };
}

export type LocalPdf = {
  name: string;
  sha256: string;
  pages: string[];
  lines?: string[][];
};
export function documentMatch(
  row: RequestLogItem,
  text: string | undefined,
  files: LocalPdf[],
) {
  if (!text || row.providerSlug !== "wati") return;
  const request = row.exchange?.request as
    | { attachment?: { sha256?: string } }
    | undefined;
  const digest = request?.attachment?.sha256;
  const raw = JSON.stringify(request ?? {}).toLowerCase();
  for (const file of files) {
    if (
      digest ? digest !== file.sha256 : !raw.includes(file.name.toLowerCase())
    )
      continue;
    const page = file.pages.findIndex((value) => value.includes(text));
    if (page >= 0)
      return (
        file.name +
        " · page " +
        (page + 1) +
        (digest ? " · identical file" : " · possible filename match")
      );
  }
}

export function summaryAnswer(
  summary: AnalyticsSummary,
  outcome: "all" | "success" | "failed",
) {
  const key =
    outcome === "failed"
      ? "failedCalls"
      : outcome === "success"
        ? "successCalls"
        : "totalCalls";
  const apps = new Map<string, number>();
  for (const r of summary.byApplication)
    apps.set(r.applicationSlug, (apps.get(r.applicationSlug) ?? 0) + r[key]);
  const ranked = [...apps]
    .filter(([, count]) => count > 0)
    .sort((a, b) => b[1] - a[1])
    .slice(0, 8);
  const peak = summary.series
    .filter((r) => r[key] > 0)
    .sort((a, b) => b[key] - a[key])[0];
  const failure = summary.byFailure
    .slice()
    .sort((a, b) => b.count - a.count)[0];
  const readablePeak = peak
    ? (() => {
        const dt = new Date(peak.bucket);
        if (Number.isNaN(dt.getTime())) return peak.bucket.replace("T", " ");
        return dt.toLocaleString(undefined, {
          month: "short",
          day: "numeric",
          hour: "numeric",
        });
      })()
    : "";
  const readableError = failure
    ? failure.errorCode.replace(/^UPSTREAM_HTTP_(\d+)$/i, "HTTP $1").replace(/_/g, " ")
    : "";
  const total = summary.totals[key];
  const kind =
    outcome === "all"
      ? "gateway"
      : outcome === "success"
        ? "successful"
        : "failed";
  return (
    (total === 0
      ? `No ${kind} calls turned up in this window.`
      : `There are ${total} ${kind} ${total === 1 ? "call" : "calls"} here.`) +
    (ranked.length
      ? " Most came from " +
        ranked.map(([app, n]) => app + " (" + n + ")").join(", ") +
        "."
      : "") +
    (peak
      ? ` It peaked around ${readablePeak} with ${peak[key]} ${peak[key] === 1 ? "call" : "calls"}.`
      : "") +
    (outcome !== "success" && failure
      ? ` The most common issue was ${readableError} (${failure.count} ${failure.count === 1 ? "time" : "times"}).`
      : "")
  );
}

export function matches(
  row: RequestLogItem,
  terms: ReturnType<typeof searchTerms>,
  document?: string,
) {
  const payload = JSON.stringify([
    row.exchange?.request,
    row.templateName,
  ]).toLowerCase();
  return (
    (!terms.number || payload.replace(/[ +()-]/g, "").includes(terms.number)) &&
    (!terms.text || !!document || payload.includes(terms.text)) &&
    (!terms.video ||
      /\.(mp4|mov|mkv|webm|avi)\b|"video"|video\//.test(payload)) &&
    (!terms.pdf || /\.pdf\b|application\/pdf/.test(payload))
  );
}

export function describe(rows: RequestLogItem[], partial: boolean) {
  const counts = new Map<string, number>();
  let failed = 0;
  for (const r of rows) {
    counts.set(r.applicationSlug, (counts.get(r.applicationSlug) ?? 0) + 1);
    if (!r.success) failed++;
  }
  const ranking = [...counts]
    .sort((a, b) => b[1] - a[1])
    .slice(0, 8)
    .map(([app, n]) => app + " (" + n + ")")
    .join(", ");
  return (
    (partial ? "Looking at the latest 1,000 calls, " : "") +
    (rows.length === 0
      ? "I didn't find any matching calls here."
      : rows.length === 1
        ? "I found 1 matching call — it " + (failed ? "failed." : "went through fine.")
        : "I found " + rows.length + " matching calls, and " + failed + " failed.") +
    (ranking ? " Breakdown: " + ranking + "." : "")
  );
}

export async function download(
  rows: RequestLogItem[],
  format: string,
  caption: string,
) {
  const data = rows.map((r) => ({
    Time: r.createdAt,
    DocumentMatch: r.documentMatch ?? "",
    Application: r.applicationSlug,
    Provider: r.providerSlug,
    Route: r.routePath,
    Status: r.httpStatus,
    Success: r.success,
    Delivery: r.deliveryStatus,
    Template: r.templateName,
    RequestID: r.requestId,
    Exchange: JSON.stringify(r.exchange ?? null),
  }));
  return downloadTable(data, format, caption);
}
export async function downloadTable(
  data: Record<string, unknown>[],
  format: string,
  caption: string,
) {
  if (!data.length) return;
  const table = [
    Object.keys(data[0]),
    ...data.map((r) => Object.values(r).map((v) => String(v ?? ""))),
  ];
  let content = JSON.stringify(data, null, 2),
    type = "application/json",
    ext = "json";
  if (format === "PDF") {
    const { jsPDF } = await import("jspdf");
    const doc = new jsPDF();
    let y = 16;
    for (const block of [
      caption,
      ...data.map((r) =>
        Object.entries(r)
          .map(([k, v]) => k + "  " + v)
          .join("\n"),
      ),
    ]) {
      doc.setFontSize(10);
      for (const line of doc.splitTextToSize(block, 178)) {
        if (y > 280) {
          doc.addPage();
          y = 16;
        }
        doc.text(line, 15, y);
        y += 5;
      }
      y += 6;
    }
    doc.save("apiman.pdf");
    return;
  }
  if (format === "CSV") {
    type = "text/csv";
    ext = "csv";
    content =
      "\ufeff" +
      table
        .map((row) =>
          row
            .map(
              (v) =>
                '"' +
                (/^\s*[=+@-]/.test(v) ? "'" : "") +
                v.replaceAll('"', '""') +
                '"',
            )
            .join(","),
        )
        .join("\r\n");
  }
  if (format === "Excel") {
    type = "application/vnd.ms-excel";
    ext = "xml";
    content =
      '<?xml version="1.0"?><?mso-application progid="Excel.Sheet"?><Workbook xmlns="urn:schemas-microsoft-com:office:spreadsheet" xmlns:ss="urn:schemas-microsoft-com:office:spreadsheet"><Worksheet ss:Name="Calls"><Table>' +
      table
        .map(
          (row) =>
            "<Row>" +
            row
              .map(
                (v) =>
                  '<Cell><Data ss:Type="String">' +
                  v
                    .replaceAll("&", "&amp;")
                    .replaceAll("<", "&lt;")
                    .replaceAll(">", "&gt;") +
                  "</Data></Cell>",
              )
              .join("") +
            "</Row>",
        )
        .join("") +
      "</Table></Worksheet></Workbook>";
  }
  const a = document.createElement("a");
  a.href = URL.createObjectURL(new Blob([content], { type }));
  a.download = "apiman." + ext;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

export async function downloadSummary(
  caption: string,
  report: AnalyticsSummary,
  status?: string,
) {
  const { jsPDF } = await import("jspdf");
  const doc = new jsPDF();
  const d = report.watiDelivery;
  const lines = [
    "APIMAN    /    Activity summary",
    caption,
    "Gateway calls: " +
      report.totals.totalCalls +
      "    Succeeded: " +
      report.totals.successCalls +
      "    Failed: " +
      report.totals.failedCalls,
    "Incoming WATI events: " + d.webhookEvents,
    ...Object.entries(d.eventStatuses)
      .filter(([s]) => !status || s === status)
      .map(([s, n]) => s + "    " + n),
    ...(status
      ? [
          "The event list is filtered by " +
            status +
            ". The overall total covers all statuses.",
        ]
      : []),
    ...report.byApplication.map(
      (r) =>
        r.applicationSlug +
        "    " +
        r.providerSlug +
        "    " +
        r.totalCalls +
        " calls",
    ),
    ...report.byEndpoint.map(
      (r) => r.method + " " + r.routePath + "    " + r.totalCalls + " calls",
    ),
  ];
  let y = 20;
  for (const [i, line] of lines.entries()) {
    doc.setFontSize(i ? 11 : 18);
    for (const part of doc.splitTextToSize(line, 175)) {
      if (y > 278) {
        doc.addPage();
        y = 20;
      }
      doc.text(part, 17, y);
      y += i ? 7 : 12;
    }
    y += 2;
  }
  doc.save("apiman-summary.pdf");
}
