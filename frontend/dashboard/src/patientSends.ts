import type { fetchAnalyticsRequests, RequestLogItem, TimeRange } from "./watiAnalytics";

type Lookup = { op: string; term: string };
type Matcher = (text: string, field?: string) => boolean;

const fieldKey = (key: string) => key.toLowerCase().replace(/[\s_.-]/g, "");
const words = (text: string) =>
  text.normalize().toLowerCase().replace(/[^\p{L}\p{M}\p{N}]+/gu, " ").trim();
const recipient = /^(?:target|to|waid|(?:patient|recipient)?(?:phone|mobile|whatsapp|contact)(?:number|no)?)$/;
function phone(text: string) {
  if (!/^\+?[\d ()-]+$/.test(text.trim())) return;
  const digits = text.replace(/\D/g, "");
  if (/^\d{7,15}$/.test(digits)) return digits.replace(/^91(?=\d{10}$)/, "");
}

const markers = {
  ip: /(?:^|[^\p{L}\p{N}])ip(?:[\s_-]*(?:no|number|id))?[\s.:#=_/-]*(\d{4,})(?![\p{L}\p{N}/-])/giu,
  // An alphanumeric UHID can itself start with ID- or NO.
  uhid: /(?:^|[^\p{L}\p{N}])uhid(?:[\s_-]*(?:no|number|id)(?=[\s.:#=]))?[\s.:#=_/-]*([a-z\d]+(?:[-/][a-z\d]+)*)(?![\p{L}\p{N}/-])/giu,
};
export function patientIds(text: string): { ip: string[]; uhid: string[] } {
  const ip = new Set<string>(), uhid = new Set<string>();
  for (const [, id] of text.matchAll(markers.ip)) ip.add("IP" + id);
  for (const [, id] of text.matchAll(markers.uhid))
    if (/\d/.test(id)) uhid.add(id.toUpperCase());
  return { ip: [...ip], uhid: [...uhid] };
}

export function hasPatientId(text: string): boolean {
  const ids = patientIds(text);
  return !!(ids.ip.length || ids.uhid.length);
}

// Match one recorded value or document line at a time. A match is only a clue.
export function patientMatcher({ op, term }: Lookup): Matcher | undefined {
  const target = term.trim();
  if (!target || target.length > 180) return;
  if (op === "name") {
    const name = words(target);
    if (!/\p{L}/u.test(name)) return;
    return text => (" " + words(text) + " ").includes(" " + name + " ");
  }
  if (op === "phone") {
    const number = phone(target);
    if (!number) return;
    return (text, field) => (!field || recipient.test(fieldKey(field))) && phone(text) === number;
  }
  if (op !== "ip" && op !== "uhid") return;
  if (op === "ip" && !/^ip\d{4,}$/i.test(target)) return;
  const id = (op === "ip" ? target.slice(2) : target).toLowerCase();
  if (!/^[a-z0-9]+(?:[-/][a-z0-9]+)*$/.test(id) || !/\d/.test(id)) return;
  const key = new RegExp("^(?:patient)?" + op + "(?:no|number|id)?$");
  return (text, field = "") => {
    if (key.test(fieldKey(field)) && text.trim().toLowerCase() === id) return true;
    for (const [, candidate] of text.matchAll(markers[op]))
      if (candidate.toLowerCase() === id) return true;
    return false;
  };
}

function matchesRequest(data: unknown, match: Matcher, field = "", depth = 0): boolean {
  if (depth > 12 || data == null) return false;
  if (typeof data === "string" || typeof data === "number")
    return data !== "[hidden]" && match(String(data), field);
  if (Array.isArray(data))
    return data.some(value => matchesRequest(value, match, field, depth + 1));
  if (typeof data !== "object") return false;
  const record = data as Record<string, unknown>;
  const label = record.name ?? record.key;
  const parameter = typeof label === "string" && ("value" in record || "text" in record);
  return Object.entries(record).some(([key, value]) => {
    const k = fieldKey(key);
    if (/^(templatebody|templatename|broadcastname|response|sha256|bytes)$/.test(k)) return false;
    if (parameter && (k === "name" || k === "key")) return false;
    const field = parameter && (k === "value" || k === "text") ? label : key;
    return matchesRequest(value, match, field, depth + 1);
  });
}

export async function searchPatientSends(
  org: string,
  query: Lookup & { since?: number; until: number },
  check: () => void,
  fetchRequests: typeof fetchAnalyticsRequests,
) {
  const report = { rows: [] as RequestLogItem[], checked: 0, captured: 0, limited: false };
  const match = patientMatcher(query);
  if (!match) return report;
  // Analytics accepts both bounds or neither. Keep the archive's exclusive end
  // even when a search across all history starts while new calls are arriving.
  const range: TimeRange | undefined = query.since === undefined ? undefined : {
    from: new Date(query.since).toISOString(),
    to: new Date(query.until).toISOString(),
    interval: "day",
    timezone: "UTC",
  };
  let beforeId: string | undefined;
  for (let page = 0; page < 5; page++) {
    check();
    const result = await fetchRequests(org, {
      providerSlug: "wati", watiChannel: "sent", range, beforeId, limit: 200,
    });
    check();
    if (!result.ok) throw Error("Unable to check WATI sends.");
    for (const row of result.data) {
      const sent = Date.parse(row.createdAt);
      if (row.providerSlug !== "wati" || sent >= query.until ||
        (query.since !== undefined && sent < query.since)) continue;
      report.checked++;
      const request = row.exchange?.request;
      if (row.canViewExchange === false || !request || typeof request !== "object") continue;
      report.captured++;
      if (matchesRequest(request, match)) {
        const status = row.success ? row.deliveryStatus || "delivery unknown" : "request failed";
        report.rows.push({ ...row, documentMatch: "Recorded request match · " + status });
      }
    }
    if (result.data.length < 200) break;
    beforeId = result.data.at(-1)?.id;
    report.limited = page === 4;
  }
  return report;
}
