export type ReportFormat = "excel" | "pdf" | "csv" | "json";
export type ReportColumnType = "string" | "number" | "percent" | "currency" | "ms";

export type ReportTheme = {
  primary?: string;
  accent?: string;
  headerText?: string;
  stripe?: string;
};

export type ReportColumn = {
  key: string;
  label: string;
  type?: ReportColumnType;
  formula?: string;
};

export type ReportSpec = {
  format: ReportFormat;
  title: string;
  subtitle?: string;
  theme?: ReportTheme;
  summary: string[];
  columns: ReportColumn[];
  rows: Record<string, unknown>[];
  include_totals_row: boolean;
};

export type EvaluatedReport = {
  spec: ReportSpec;
  theme: Required<ReportTheme>;
  rows: Record<string, string | number | null>[];
  totals: Record<string, string | number | null> | null;
};

export const DEFAULT_REPORT_THEME: Required<ReportTheme> = {
  primary: "#4f46e5",
  accent: "#0ea5e9",
  headerText: "#ffffff",
  stripe: "#f1f5f9",
};

const HEX_RE = /^#[0-9a-fA-F]{6}$/;

export function isSafeHex(value: unknown): value is string {
  return typeof value === "string" && HEX_RE.test(value.trim());
}

export function resolveReportTheme(theme?: ReportTheme): Required<ReportTheme> {
  return {
    primary: isSafeHex(theme?.primary) ? theme.primary.trim() : DEFAULT_REPORT_THEME.primary,
    accent: isSafeHex(theme?.accent) ? theme.accent.trim() : DEFAULT_REPORT_THEME.accent,
    headerText: isSafeHex(theme?.headerText)
      ? theme.headerText.trim()
      : DEFAULT_REPORT_THEME.headerText,
    stripe: isSafeHex(theme?.stripe) ? theme.stripe.trim() : DEFAULT_REPORT_THEME.stripe,
  };
}

// ------------------------------------------------ Safe recursive-descent formula evaluator --

type Token =
  | { kind: "num"; value: number }
  | { kind: "ident"; value: string }
  | { kind: "op"; value: "+" | "-" | "*" | "/" }
  | { kind: "lparen" }
  | { kind: "rparen" }
  | { kind: "comma" };

function tokenize(formula: string): Token[] | null {
  const tokens: Token[] = [];
  let i = 0;
  while (i < formula.length) {
    const ch = formula[i];
    if (/\s/.test(ch)) {
      i++;
      continue;
    }
    if ((ch >= "0" && ch <= "9") || ch === ".") {
      let end = i;
      let dot = false;
      while (end < formula.length) {
        const c = formula[end];
        if (c >= "0" && c <= "9") end++;
        else if (c === "." && !dot) {
          dot = true;
          end++;
        } else break;
      }
      const num = Number(formula.slice(i, end));
      if (!Number.isFinite(num)) return null;
      tokens.push({ kind: "num", value: num });
      i = end;
      continue;
    }
    if (/[A-Za-z_]/.test(ch)) {
      let end = i + 1;
      while (end < formula.length && /[A-Za-z0-9_]/.test(formula[end])) end++;
      tokens.push({ kind: "ident", value: formula.slice(i, end) });
      i = end;
      continue;
    }
    if (ch === "+" || ch === "-" || ch === "*" || ch === "/") {
      tokens.push({ kind: "op", value: ch });
      i++;
      continue;
    }
    if (ch === "(") {
      tokens.push({ kind: "lparen" });
      i++;
      continue;
    }
    if (ch === ")") {
      tokens.push({ kind: "rparen" });
      i++;
      continue;
    }
    if (ch === ",") {
      tokens.push({ kind: "comma" });
      i++;
      continue;
    }
    return null;
  }
  return tokens;
}

function toFiniteNumber(raw: unknown): number | null {
  if (typeof raw === "number") return Number.isFinite(raw) ? raw : null;
  if (typeof raw === "string") {
    const cleaned = raw.trim().replace(/,/g, "").replace(/%$/, "");
    if (!cleaned) return null;
    const n = Number(cleaned);
    return Number.isFinite(n) ? n : null;
  }
  return null;
}

function evalFunction(name: string, args: (number | null)[]): number | null {
  const valid = args.filter((n): n is number => n !== null && Number.isFinite(n));
  switch (name.toUpperCase()) {
    case "AVG":
      if (!valid.length) return null;
      return valid.reduce((acc, n) => acc + n, 0) / valid.length;
    case "SUM":
      if (!valid.length) return null;
      return valid.reduce((acc, n) => acc + n, 0);
    case "MIN":
      if (!valid.length) return null;
      return Math.min(...valid);
    case "MAX":
      if (!valid.length) return null;
      return Math.max(...valid);
    case "DIFF": {
      if (args.length < 2 || args[0] === null || args[1] === null) return null;
      return args[0] - args[1];
    }
    case "PCT": {
      if (args.length < 2 || args[0] === null || args[1] === null || args[1] === 0) return null;
      return (args[0] / args[1]) * 100;
    }
    case "ROUND": {
      if (args.length < 1 || args[0] === null) return null;
      const digits = Math.max(0, Math.min(6, Math.trunc(args[1] ?? 0)));
      const factor = 10 ** digits;
      return Math.round(args[0] * factor) / factor;
    }
    default:
      return null;
  }
}

export function evaluateFormula(formula: string, row: Record<string, unknown>): number | null {
  if (typeof formula !== "string") return null;
  const trimmed = formula.trim();
  if (!trimmed || trimmed.length > 200) return null;
  const tokens = tokenize(trimmed);
  if (!tokens || !tokens.length) return null;

  let pos = 0;
  let depth = 0;

  const peek = () => tokens[pos];
  const consume = () => tokens[pos++];

  function parseExpr(): number | null {
    if (++depth > 32) return null;
    let left = parseTerm();
    while (true) {
      const tok = peek();
      if (tok?.kind === "op" && (tok.value === "+" || tok.value === "-")) {
        consume();
        const right = parseTerm();
        if (left === null || right === null) left = null;
        else left = tok.value === "+" ? left + right : left - right;
      } else break;
    }
    depth--;
    return left;
  }

  function parseTerm(): number | null {
    if (++depth > 32) return null;
    let left = parseUnary();
    while (true) {
      const tok = peek();
      if (tok?.kind === "op" && (tok.value === "*" || tok.value === "/")) {
        consume();
        const right = parseUnary();
        if (left === null || right === null) left = null;
        else if (tok.value === "*") left = left * right;
        else left = right === 0 ? null : left / right;
      } else break;
    }
    depth--;
    return left;
  }

  function parseUnary(): number | null {
    if (++depth > 32) return null;
    const tok = peek();
    if (tok?.kind === "op" && (tok.value === "+" || tok.value === "-")) {
      consume();
      const val = parseUnary();
      depth--;
      if (val === null) return null;
      return tok.value === "-" ? -val : val;
    }
    const res = parsePrimary();
    depth--;
    return res;
  }

  function parsePrimary(): number | null {
    const tok = peek();
    if (!tok) return null;
    if (tok.kind === "num") {
      consume();
      return tok.value;
    }
    if (tok.kind === "lparen") {
      consume();
      const val = parseExpr();
      if (peek()?.kind !== "rparen") return null;
      consume();
      return val;
    }
    if (tok.kind === "ident") {
      consume();
      if (peek()?.kind === "lparen") {
        consume();
        const args: (number | null)[] = [];
        if (peek()?.kind !== "rparen") {
          args.push(parseExpr());
          while (peek()?.kind === "comma") {
            consume();
            args.push(parseExpr());
          }
        }
        if (peek()?.kind !== "rparen") return null;
        consume();
        return evalFunction(tok.value, args);
      }
      return toFiniteNumber(row[tok.value]);
    }
    return null;
  }

  const value = parseExpr();
  if (pos !== tokens.length || value === null || !Number.isFinite(value)) return null;
  return value;
}

export function evaluateReport(spec: ReportSpec): EvaluatedReport {
  const theme = resolveReportTheme(spec.theme);
  const rows: Record<string, string | number | null>[] = spec.rows.map((rawRow) => {
    const context: Record<string, unknown> = { ...rawRow };
    const evaluated: Record<string, string | number | null> = {};
    for (const col of spec.columns) {
      if (col.formula) {
        const result = evaluateFormula(col.formula, context);
        const rounded = result === null ? null : Math.round(result * 10000) / 10000;
        evaluated[col.key] = rounded;
        context[col.key] = rounded;
      } else {
        const raw = rawRow[col.key];
        if (raw === null || raw === undefined) {
          evaluated[col.key] = null;
        } else if (col.type && col.type !== "string") {
          const num = toFiniteNumber(raw);
          evaluated[col.key] = num !== null ? num : String(raw);
        } else if (typeof raw === "number") {
          evaluated[col.key] = Number.isFinite(raw) ? raw : null;
        } else {
          evaluated[col.key] = String(raw);
        }
      }
    }
    return evaluated;
  });

  let totals: Record<string, string | number | null> | null = null;
  if (spec.include_totals_row && rows.length > 0) {
    totals = {};
    const totalCtx: Record<string, unknown> = {};
    spec.columns.forEach((col, idx) => {
      if (col.formula) return;
      if (col.type === "number" || col.type === "currency") {
        const nums = rows
          .map((r) => toFiniteNumber(r[col.key]))
          .filter((n): n is number => n !== null);
        const sum = nums.length ? Math.round(nums.reduce((a, b) => a + b, 0) * 10000) / 10000 : null;
        totals![col.key] = sum;
        totalCtx[col.key] = sum;
      } else if (col.type === "ms" || col.type === "percent") {
        const nums = rows
          .map((r) => toFiniteNumber(r[col.key]))
          .filter((n): n is number => n !== null);
        const avg = nums.length
          ? Math.round((nums.reduce((a, b) => a + b, 0) / nums.length) * 100) / 100
          : null;
        totals![col.key] = avg;
        totalCtx[col.key] = avg;
      } else {
        totals![col.key] = idx === 0 ? "Total" : "";
      }
    });
    for (const col of spec.columns) {
      if (!col.formula) continue;
      const result = evaluateFormula(col.formula, totalCtx);
      const rounded = result === null ? null : Math.round(result * 10000) / 10000;
      totals[col.key] = rounded;
      totalCtx[col.key] = rounded;
    }
  }

  return { spec, theme, rows, totals };
}

export function formatReportValue(
  value: string | number | null | undefined,
  type?: ReportColumnType,
): string {
  if (value === null || value === undefined || value === "") return "—";
  if (type === "string" || typeof value === "string") return String(value);
  if (!Number.isFinite(value)) return "—";
  switch (type) {
    case "percent":
      return `${value.toFixed(2).replace(/\.00$/, "")}%`;
    case "ms":
      return `${value.toLocaleString("en-US", { maximumFractionDigits: 1 })} ms`;
    case "currency":
      return value.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
    case "number":
    default:
      return Number.isInteger(value)
        ? value.toLocaleString("en-US")
        : value.toLocaleString("en-US", { maximumFractionDigits: 2 });
  }
}

export function isNumericColumn(col: ReportColumn): boolean {
  return col.type === "number" || col.type === "percent" || col.type === "currency" || col.type === "ms" || !!col.formula;
}

// ------------------------------------------------ Safe Escaping & Builders --

export function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export function escapeCsvCell(raw: string | number | null | undefined): string {
  if (raw === null || raw === undefined) return "";
  if (typeof raw === "number") return Number.isFinite(raw) ? String(raw) : "";
  let text = String(raw);
  if (/^[=+\-@\t\r]/.test(text)) {
    text = `'${text}`;
  }
  if (/[",\n\r]/.test(text)) {
    return `"${text.replace(/"/g, '""')}"`;
  }
  return text;
}

export function buildExcelHtml(report: EvaluatedReport): string {
  const { spec, theme, rows, totals } = report;
  const colSpan = Math.max(1, spec.columns.length);
  const subtitleRow = spec.subtitle
    ? `<tr><td colspan="${colSpan}" style="background:${theme.primary};color:${theme.headerText};opacity:0.92;padding:4px 12px 12px;font-size:12px;border-bottom:3px solid ${theme.accent};">${escapeHtml(spec.subtitle)}</td></tr>`
    : `<tr><td colspan="${colSpan}" style="background:${theme.primary};height:4px;border-bottom:3px solid ${theme.accent};"></td></tr>`;

  const summaryRows = spec.summary.length
    ? `<tr><td colspan="${colSpan}" style="background:${theme.stripe};padding:10px 12px;font-size:12px;color:#1e293b;border:1px solid #cbd5e1;"><strong>Executive Summary</strong><br/>${spec.summary
        .map((line) => `• ${escapeHtml(line)}`)
        .join("<br/>")}</td></tr><tr><td colspan="${colSpan}" style="height:8px;"></td></tr>`
    : "";

  const headerCells = spec.columns
    .map((col) => {
      const align = isNumericColumn(col) ? "right" : "left";
      const hint = col.formula
        ? `<br/><span style="font-weight:normal;font-size:10px;opacity:0.85;">=${escapeHtml(col.formula)}</span>`
        : "";
      return `<th style="background:${theme.primary};color:${theme.headerText};padding:9px 10px;font-size:12px;text-align:${align};border:1px solid ${theme.primary};border-bottom:2px solid ${theme.accent};">${escapeHtml(col.label)}${hint}</th>`;
    })
    .join("");

  const bodyRows = rows
    .map((row, idx) => {
      const bg = idx % 2 === 1 ? theme.stripe : "#ffffff";
      const cells = spec.columns
        .map((col) => {
          const val = row[col.key];
          const align = isNumericColumn(col) ? "right" : "left";
          const text = formatReportValue(val, col.type);
          const msoStyle =
            typeof val === "number" && (col.type === "number" || col.type === "currency")
              ? "mso-number-format:'#,##0.##';"
              : "";
          return `<td style="background:${bg};color:#0f172a;padding:7px 10px;font-size:12px;text-align:${align};border:1px solid #cbd5e1;${msoStyle}">${escapeHtml(text)}</td>`;
        })
        .join("");
      return `<tr>${cells}</tr>`;
    })
    .join("");

  const totalsRow = totals
    ? `<tr>${spec.columns
        .map((col) => {
          const align = isNumericColumn(col) ? "right" : "left";
          const text = formatReportValue(totals[col.key], col.type);
          return `<td style="background:${theme.stripe};color:#0f172a;font-weight:bold;padding:8px 10px;font-size:12px;text-align:${align};border:1px solid #94a3b8;border-top:2px solid ${theme.accent};">${escapeHtml(text)}</td>`;
        })
        .join("")}</tr>`
    : "";

  return `<!DOCTYPE html>
<html xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:x="urn:schemas-microsoft-com:office:excel" xmlns="http://www.w3.org/TR/REC-html40">
<head>
<meta charset="utf-8" />
<title>${escapeHtml(spec.title)}</title>
<!--[if gte mso 9]><xml><x:ExcelWorkbook><x:ExcelWorksheets><x:ExcelWorksheet><x:Name>APIMAN Report</x:Name><x:WorksheetOptions><x:DisplayGridlines/></x:WorksheetOptions></x:ExcelWorksheet></x:ExcelWorksheets></x:ExcelWorkbook></xml><![endif]-->
</head>
<body style="font-family:Segoe UI,Arial,sans-serif;margin:0;padding:12px;">
<table style="border-collapse:collapse;width:100%;">
  <tr><td colspan="${colSpan}" style="background:${theme.primary};color:${theme.headerText};padding:14px 12px 4px;font-size:18px;font-weight:bold;">${escapeHtml(spec.title)}</td></tr>
  ${subtitleRow}
  ${summaryRows}
  <thead><tr>${headerCells}</tr></thead>
  <tbody>${bodyRows}${totalsRow}</tbody>
  <tfoot><tr><td colspan="${colSpan}" style="padding:8px 10px;font-size:10px;color:#64748b;">Generated by APIMAN Co-Pilot · ${escapeHtml(new Date().toISOString())}</td></tr></tfoot>
</table>
</body>
</html>`;
}

export function buildCsvText(report: EvaluatedReport): string {
  const { spec, rows, totals } = report;
  const header = spec.columns.map((c) => escapeCsvCell(c.label)).join(",");
  const lines = rows.map((row) =>
    spec.columns.map((c) => escapeCsvCell(row[c.key])).join(","),
  );
  if (totals) {
    lines.push(spec.columns.map((c) => escapeCsvCell(totals[c.key])).join(","));
  }
  return [header, ...lines].join("\r\n");
}

function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.replace("#", "");
  return [
    parseInt(clean.slice(0, 2), 16),
    parseInt(clean.slice(2, 4), 16),
    parseInt(clean.slice(4, 6), 16),
  ];
}

function slugFileName(title: string, ext: string): string {
  const base =
    title
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 60) || "apiman-report";
  return `${base}-${new Date().toISOString().slice(0, 10)}.${ext}`;
}

function triggerDownload(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function exportReportExcel(spec: ReportSpec) {
  const evaluated = evaluateReport(spec);
  const html = buildExcelHtml(evaluated);
  const blob = new Blob(["\ufeff", html], {
    type: "application/vnd.ms-excel;charset=utf-8",
  });
  triggerDownload(blob, slugFileName(spec.title, "xls"));
}

export function exportReportCsv(spec: ReportSpec) {
  const evaluated = evaluateReport(spec);
  const csv = buildCsvText(evaluated);
  const blob = new Blob(["\ufeff", csv], { type: "text/csv;charset=utf-8" });
  triggerDownload(blob, slugFileName(spec.title, "csv"));
}

export function exportReportJson(spec: ReportSpec) {
  const evaluated = evaluateReport(spec);
  const payload = {
    title: spec.title,
    subtitle: spec.subtitle ?? "",
    generated_at: new Date().toISOString(),
    theme: evaluated.theme,
    summary: spec.summary,
    columns: spec.columns,
    rows: evaluated.rows,
    totals: evaluated.totals,
  };
  const blob = new Blob([JSON.stringify(payload, null, 2)], {
    type: "application/json;charset=utf-8",
  });
  triggerDownload(blob, slugFileName(spec.title, "json"));
}

export async function exportReportPdf(spec: ReportSpec) {
  const evaluated = evaluateReport(spec);
  const { theme, rows, totals } = evaluated;
  const { jsPDF } = await import("jspdf");
  const orientation = spec.columns.length > 6 ? "landscape" : "portrait";
  const doc = new jsPDF({ orientation, unit: "pt", format: "a4" });
  const pageW = doc.internal.pageSize.getWidth();
  const pageH = doc.internal.pageSize.getHeight();
  const margin = 34;
  const contentW = pageW - margin * 2;
  const [pr, pg, pb] = hexToRgb(theme.primary);
  const [ar, ag, ab] = hexToRgb(theme.accent);
  const [hr, hg, hb] = hexToRgb(theme.headerText);
  const [sr, sg, sb] = hexToRgb(theme.stripe);

  // Header banner
  doc.setFillColor(pr, pg, pb);
  doc.rect(0, 0, pageW, spec.subtitle ? 76 : 60, "F");
  doc.setFillColor(ar, ag, ab);
  doc.rect(0, spec.subtitle ? 76 : 60, pageW, 4, "F");
  doc.setTextColor(hr, hg, hb);
  doc.setFont("helvetica", "bold");
  doc.setFontSize(17);
  doc.text(spec.title.slice(0, 90), margin, 36);
  if (spec.subtitle) {
    doc.setFont("helvetica", "normal");
    doc.setFontSize(10);
    doc.text(spec.subtitle.slice(0, 120), margin, 58);
  }

  let y = (spec.subtitle ? 76 : 60) + 24;

  // Summary box
  if (spec.summary.length > 0) {
    const summaryLines = spec.summary.flatMap((bullet) =>
      doc.splitTextToSize(`• ${bullet}`, contentW - 24) as string[],
    );
    const boxH = 26 + summaryLines.length * 13;
    doc.setFillColor(sr, sg, sb);
    doc.setDrawColor(ar, ag, ab);
    doc.roundedRect(margin, y, contentW, boxH, 6, 6, "FD");
    doc.setTextColor(15, 23, 42);
    doc.setFont("helvetica", "bold");
    doc.setFontSize(10);
    doc.text("Executive Summary", margin + 12, y + 16);
    doc.setFont("helvetica", "normal");
    doc.setFontSize(9.5);
    doc.text(summaryLines, margin + 12, y + 31);
    y += boxH + 18;
  }

  const colW = contentW / Math.max(1, spec.columns.length);
  const rowH = 22;

  const drawHeader = () => {
    doc.setFillColor(pr, pg, pb);
    doc.rect(margin, y, contentW, rowH + 4, "F");
    doc.setTextColor(hr, hg, hb);
    doc.setFont("helvetica", "bold");
    doc.setFontSize(8.5);
    spec.columns.forEach((col, i) => {
      const text = col.label.slice(0, 22);
      const x = isNumericColumn(col) ? margin + (i + 1) * colW - 6 : margin + i * colW + 6;
      doc.text(text, x, y + 16, { align: isNumericColumn(col) ? "right" : "left" });
    });
    y += rowH + 4;
  };

  drawHeader();
  const tableRows = totals ? [...rows, totals] : rows;
  tableRows.forEach((row, rIdx) => {
    const isTotal = !!totals && rIdx === tableRows.length - 1;
    if (y + rowH > pageH - 42) {
      doc.addPage();
      y = 38;
      drawHeader();
    }
    if (isTotal) {
      doc.setFillColor(sr, sg, sb);
      doc.rect(margin, y, contentW, rowH, "F");
      doc.setDrawColor(ar, ag, ab);
      doc.line(margin, y, margin + contentW, y);
      doc.setFont("helvetica", "bold");
    } else {
      if (rIdx % 2 === 1) {
        doc.setFillColor(sr, sg, sb);
        doc.rect(margin, y, contentW, rowH, "F");
      }
      doc.setFont("helvetica", "normal");
    }
    doc.setTextColor(15, 23, 42);
    doc.setFontSize(8.5);
    spec.columns.forEach((col, i) => {
      const formatted = formatReportValue(row[col.key], col.type).slice(0, 26);
      const x = isNumericColumn(col) ? margin + (i + 1) * colW - 6 : margin + i * colW + 6;
      doc.text(formatted, x, y + 14, { align: isNumericColumn(col) ? "right" : "left" });
    });
    y += rowH;
  });

  const pageCount = doc.getNumberOfPages();
  for (let p = 1; p <= pageCount; p++) {
    doc.setPage(p);
    doc.setTextColor(100, 116, 139);
    doc.setFont("helvetica", "normal");
    doc.setFontSize(8);
    doc.text(
      `Generated by APIMAN Co-Pilot · ${new Date().toLocaleString()} · Page ${p} of ${pageCount}`,
      margin,
      pageH - 18,
    );
  }

  doc.save(slugFileName(spec.title, "pdf"));
}

export async function downloadCustomReport(spec: ReportSpec, formatOverride?: ReportFormat) {
  const fmt = formatOverride ?? spec.format;
  switch (fmt) {
    case "pdf":
      await exportReportPdf(spec);
      break;
    case "csv":
      exportReportCsv(spec);
      break;
    case "json":
      exportReportJson(spec);
      break;
    case "excel":
    default:
      exportReportExcel(spec);
      break;
  }
}
