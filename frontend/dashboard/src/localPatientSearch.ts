import type { ArchiveQuery } from "./archiveSearch";
import type { LocalPdf } from "./assistantReport";
import { hasPatientId, patientIds, patientMatcher } from "./patientSends.ts";

type Query = Pick<ArchiveQuery, "op" | "term" | "value" | "patient">;
type Hit = { file: string; page: number; line: string; value: string };

// Keep labels and result rules aligned with the WATI document reader.
const labLabels = new Map([
  [
    "packed cell volume",
    [
      "packed cell volume (pcv)",
      "packed cell volume",
      "pcv",
      "haematocrit",
      "hematocrit",
    ],
  ],
  [
    "urine glucose",
    [
      "urine glucose",
      "glucose (urine)",
      "glucose - urine",
      "glucose urine",
      "urine sugar",
      "sugar (urine)",
    ],
  ],
  [
    "hemoglobin",
    [
      "hemoglobin (hb)",
      "haemoglobin (hb)",
      "hemoglobin",
      "haemoglobin",
      "hgb",
      "hb",
    ],
  ],
  [
    "hba1c",
    [
      "glycated hemoglobin (hba1c)",
      "glycated haemoglobin (hba1c)",
      "hba1c",
      "hb a1c",
    ],
  ],
]);

function labValue(line: string, labels: string[], { op, value }: Query) {
  const row = line.toLowerCase().replace(/^[\d.) ]+/, "");
  const label = labels.find(
    (s) => row.startsWith(s) && !/^[\p{L}\p{N}]/u.test(row.slice(s.length)),
  );
  if (!label) return;
  // Only the first token beside the label can be a result. Never use a
  // reference range or the following line to fill in a missing result.
  const result = row.slice(label.length).replace(/^[ :|=%]+/, "");
  const raw = result.split(/\s/, 1)[0].replace(/[,;%]+$/, "");
  if (op === "negative" || op === "positive")
    return raw === op || raw === op.slice(0, 3) ? op : undefined;
  const token = raw.replace(/[lh%*]+$/, "");
  if (
    !/^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/.test(token) ||
    /^\s*[-–—]/.test(result.slice(token.length))
  )
    return;
  const n = Number(token);
  if (!Number.isFinite(n) || value === undefined) return;
  if (
    (op === "gt" && n > value) ||
    (op === "gte" && n >= value) ||
    (op === "lt" && n < value) ||
    (op === "lte" && n <= value) ||
    (op === "eq" && n === value)
  )
    return String(n);
}

// Only evidence in a labelled patient field qualifies for a name search.
function patientName(line: string, next?: string) {
  // PDF.js can separate a label and its value in separate table columns
  // with just a space, even when no colon appears in the document.
  const label = /^patient(?: name(?: *[:-] *| +|$)| *[:-] *|$)/i.exec(
    line,
  )?.[0];
  if (!label) return;
  const name = (line.slice(label.length) || next || "")
    .split(
      /\||\b(?:doctor|consultant|age|gender|sex|patient)\b|\b(?:ip|uhid)(?=\b|\d)/i,
      1,
    )[0]
    .trim();
  if (!/\p{L}/u.test(name) || /[:\d]/.test(name) || name.length > 80) return;
  return { name, line: label.trimEnd() + " " + name };
}

// Check every page, even those after the result. A conflicting label of
// any kind makes it unsafe to link a result to the requested person.
function matchesPatient(
  pages: string[][],
  filter: NonNullable<Query["patient"]>,
) {
  const names = new Set<string>();
  const ip = new Set<string>();
  const uhid = new Set<string>();
  for (const rows of pages) {
    for (const [i, line] of rows.entries()) {
      const ids = patientIds(line);
      for (const id of ids.ip) ip.add(id);
      for (const id of ids.uhid) uhid.add(id);
      for (const part of line.split(/(?=\bpatient\b)/i)) {
        const patient = patientName(part, rows[i + 1]);
        if (patient) names.add(patient.name.normalize().toLowerCase());
      }
      if (names.size > 1 || ip.size > 1 || uhid.size > 1) return false;
    }
  }
  if (filter.op === "name") {
    const match = patientMatcher(filter);
    return !!match && [...names].some((name) => match(name));
  }
  const id = filter.term.trim().toUpperCase();
  return filter.op === "ip" ? ip.has(id) : filter.op === "uhid" && uhid.has(id);
}

export function searchLocalPatients(files: LocalPdf[], query: Query): Hit[] {
  const { op } = query;
  const term = query.term.trim().replace(/\s+/g, " ").toLowerCase();
  if (!term && op !== "patients") return [];
  if (
    query.patient &&
    !["text", "negative", "positive", "eq", "lt", "gt", "lte", "gte"].includes(
      op,
    )
  )
    return [];
  const match = patientMatcher(query);
  const aliases = labLabels.get(term);
  const labels = aliases ?? [term];
  const alias =
    aliases && op === "text"
      ? new RegExp(
          "\\b(?:" +
            aliases.join("|").replace(/[()]/g, "\\$&") +
            ")(?![a-z0-9])",
          "i",
        )
      : undefined;
  const hits: Hit[] = [];
  nextFile: for (const file of files) {
    const pages = file.lines ?? file.pages.map((page) => page.split(/\r?\n/));
    if (query.patient && !matchesPatient(pages, query.patient)) continue;
    for (const [index, rows] of pages.entries()) {
      for (const [i, row] of rows.entries()) {
        let line = row.trim().replace(/\s+/g, " ");
        let value = "";
        if (op === "name" || op === "patients") {
          const patient = patientName(line, rows[i + 1]);
          if (patient && (op === "patients" || match?.(patient.name)))
            line = patient.line;
          else if (op !== "patients" || !hasPatientId(line)) continue;
        } else if (op === "ip" || op === "uhid") {
          if (!match?.(line)) continue;
        } else if (op === "text") {
          if (!line.toLowerCase().includes(term) && !alias?.test(line))
            continue;
        } else {
          const result = labValue(line, labels, query);
          if (result === undefined) continue;
          value = result;
        }
        hits.push({
          file: file.name,
          page: index + 1,
          line: line.slice(0, 400),
          value,
        });
        continue nextFile;
      }
    }
  }
  return hits;
}
