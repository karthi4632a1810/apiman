import { archiveQuery, searchArchive, type ArchiveQuery, type ArchiveReport } from "./archiveSearch.ts";
import type { LocalPdf } from "./assistantReport";
import { searchLocalPatients } from "./localPatientSearch.ts";
import { searchPatientSends } from "./patientSends.ts";
import type { fetchAnalyticsRequests, RequestLogItem } from "./watiAnalytics";

type Lookup = {
  query: ArchiveQuery;
  local: boolean;
  label: string;
};

export type PatientResult = {
  summary: string;
  archive?: ArchiveReport;
  local?: ReturnType<typeof searchLocalPatients>;
  calls?: RequestLogItem[];
};

const labels: Record<string, string> = {
  clarify: "Patient search",
  patients: "List patient reports",
  name: "Search by patient name",
  ip: "Search by IP number",
  uhid: "Search by UHID",
  phone: "Search by recipient phone",
  all: "Browse WATI archive",
  text: "Search report text",
};

export function documentLookup(
  input: string,
  previous: ArchiveQuery | undefined,
  hasFiles: boolean,
): Lookup | undefined {
  // An unrecognized follow-up in patient search must stay private too.
  let query = archiveQuery(input, previous);
  if (!query && hasFiles) {
    // Preserve the explicit WATI "name" call-to-file comparison.
    if (/\bwati\b/i.test(input) && /["“]/.test(input)) return;
    query = archiveQuery(input, { op: "clarify", term: "", period: "", until: Date.now() });
  }
  if (!query && (previous || hasFiles))
    query = { op: "clarify", term: "", period: "", until: Date.now() };
  if (!query) return;
  const local = hasFiles && !/\barchived?\b/i.test(input);
  const label = query.patient ? "Check lab results for one patient" : labels[query.op] ?? "Check lab results";
  return { query, local, label };
}

function describeArchive({ checked, incomplete, query, items }: ArchiveReport) {
  if (!checked)
    return query.since === undefined
      ? "This organization has no archived WATI files to search. Calls can be logged without saving the reports. Check archive setup and imports, or attach a text PDF here."
      : "There are no archived WATI files " + query.period + ". Try “all dates” or attach a text PDF here.";
  const count = items.length;
  return (
    "I found " + count + (count === 1 ? " matching attachment" : " matching attachments") +
    " in " + checked + (checked === 1 ? " archived file " : " archived files ") + query.period + "." +
    (incomplete ? " " + incomplete + " could only be checked in part or not at all." : "") +
    (query.op === "group" ? " I compared results with distinct IP numbers." : "")
  );
}

function describeSends({ checked, captured, rows, limited }: Awaited<ReturnType<typeof searchPatientSends>>) {
  if (!checked) return " I found no WATI send attempts in that period.";
  const coverage = " Of " + (limited ? "the latest " : "") + checked +
    (checked === 1 ? " WATI send attempt" : " WATI send attempts") +
    ", " + captured + " had saved request data.";
  if (!captured) return coverage + " I can’t check the identifier from call counts alone.";
  return coverage + (rows.length
    ? " I found " + rows.length + (rows.length === 1 ? " possible match." : " possible matches.") +
      " Check the request and delivery status below. A match can’t confirm patient identity."
    : " I found no matching request. Missing records can’t rule out a send.");
}

export async function checkDocuments(
  { query, local }: Lookup,
  org: string,
  csrf: string,
  files: LocalPdf[],
  check: () => void,
  progress: (step: string) => void,
  requests: typeof fetchAnalyticsRequests,
): Promise<PatientResult> {
  if (query.op === "clarify")
    return { summary: "Choose a filter below or type a question. Try “patient name Sam Example”, “What was the PCV for IP999001?” or “list patient reports”." };
  if (local) {
    if (query.since !== undefined || ["phone", "group", "all"].includes(query.op))
      return { summary: "Attached PDFs support names, IDs, text and lab results. Remove the date or add “archive” to search WATI files instead." };
    const hits = searchLocalPatients(files, query);
    return {
      local: hits,
      summary: "I found matches in " + hits.length + " of " + files.length +
        " attached PDFs. I checked only the text in this browser.",
    };
  }
  const archive = await searchArchive(org, csrf, query, check, progress);
  check();
  const summary = describeArchive(archive);
  if (archive.items.length || !["ip", "uhid", "name", "phone"].includes(query.op))
    return { summary, archive };

  // Only a completed, authorized archive search may fall back to recorded sends.
  progress("Checking recorded WATI sends…");
  try {
    const sends = await searchPatientSends(org, query, check, requests);
    return { summary: summary + describeSends(sends), archive, calls: sends.rows };
  } catch {
    check();
    return { summary: summary + " I couldn’t check the WATI send history.", archive };
  }
}
