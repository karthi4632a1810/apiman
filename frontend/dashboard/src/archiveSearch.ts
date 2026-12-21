export type ArchiveHit = {
  id: string;
  request: string;
  application: string;
  sent: number;
  phone: string;
  patient: string;
  ip: string;
  delivery: string | null;
  template: string | null;
  status: string;
  file: string;
  imported: boolean;
  method: string | null;
  page: string | null;
  line: string;
  value: string;
};
type PatientFilter = { op: "ip" | "uhid" | "name"; term: string };
export type ArchiveQuery = {
  patient?: PatientFilter;
  term: string;
  op: string;
  value?: number;
  since?: number;
  until: number;
  period: string;
};
export type ArchiveReport = {
  items: ArchiveHit[];
  checked: number;
  incomplete: number;
  query: ArchiveQuery;
};
function period(q: string, now: Date) {
  const year = now.getFullYear(),
    month = now.getMonth(),
    day = now.getDate();
  const at = (d: number) => +new Date(year, month, d);
  const monday = day - ((now.getDay() + 6) % 7);
  if (/last week|previous week/.test(q))
    return { period: "last week", since: at(monday - 7), until: at(monday) };
  if (/last month|previous month/.test(q))
    return {
      period: "last month",
      since: +new Date(year, month - 1, 1),
      until: at(1),
    };
  if (/today/.test(q)) return { period: "today", since: at(day), until: +now + 1 };
  if (/yesterday/.test(q))
    return { period: "yesterday", since: at(day - 1), until: at(day) };
  const days = q.match(/last (\d{1,4}) days?/);
  const start = days
    ? at(day - Number(days[1]) + 1)
    : /this month/.test(q)
        ? at(1)
        : /this week/.test(q)
          ? at(monday)
          : undefined;
  return {
    period:
      start === undefined
        ? "across the retained archive"
        : "since " + new Date(start).toLocaleDateString(),
    since: start,
    until: +now + 1,
  };
}
const datePhrase =
  /\b(?:today|yesterday|(?:this|last|previous) (?:week|month)|last \d{1,4} days?|all time|all dates)\b/;
const numericComparison =
  /(at least|at most|greater than or equal to|less than or equal to|greater than|more than|less than|over|above|below|under|equals?(?: to)?|>=|<=|≥|≤|=|>|<)\s*(-?\d+(?:\.\d+)?)/;
const labAliases: [RegExp, string][] = [
  [/\b(?:packed cell volume|pcv|ha?ematocrit)\b/, "packed cell volume"],
  [/\b(?:urine (?:glucose|sugar)|glucose (?:in )?urine)\b/, "urine glucose"],
  [/\b(?:ha?emoglobin|hgb|hb)\b(?! a1c)/, "hemoglobin"],
  [/\bhb ?a1c\b/, "hba1c"],
];

function patientName(q: string, followUp: boolean) {
  const labeled = q.match(
    /\bpatient(?:'s)? (?:named?|(?:data|details|report) (?:for|of))\b(?: is)?\s*[:=]?\s*(.+)/,
  ) ?? (followUp && q.match(/^named?\b(?: is)?\s*[:=]?\s*(.+)/));
  const plain = q.match(/\bpatient(?:\s*:\s*| )(.+)/);
  const name = (labeled || plain)?.[1]
    .split(/ (?:in|from|inside|sent|on|please|reports?|details|data|status|results?|has|who|with|archive|for)\b/)[0]
    .replace(/^["“]|["”]$/g, "")
    .trim();
  if (
    !name || name.length > 80 || labAliases.some(([alias]) => alias.test(name)) ||
    /^(?:and|for|with|who|where|having|has|data|details?|info|information|records?|list|reports?|results?|files?|search|check|phone|mobile|number|id|name|named|ip|uhid|lab|is|in|on|by|count|history|status|sent|pdf|of|can|was)\b/.test(name) ||
    !/^[\p{L}\p{M} .’'-]+$/u.test(name) || !/\p{L}/u.test(name)
  ) return;
  return name;
}

const ipPattern = /\bip\s*(?:(?:no\.?|number|id)\s*)?(?:is |[:=#-])?\s*(\d{4,})\b(?![-/][a-z0-9])/;
const uhidPattern = /\buhid\s*(?:(?:no\.?|number|id)(?=[\s:#=])\s*)?(?:is |[:=#-])?\s*([a-z0-9]+(?:[-/][a-z0-9]+)*)\b/;

function lastPatient(previous?: ArchiveQuery): PatientFilter | undefined {
  if (!previous) return;
  const { op, term, patient } = previous;
  if (op === "ip" || op === "name" || op === "uhid") return { op, term };
  return patient;
}

function comparison(cmp: string) {
  if (/at least|greater than or equal|>=|≥/.test(cmp)) return "gte";
  if (/at most|less than or equal|<=|≤/.test(cmp)) return "lte";
  if (/above|over|greater|more|>/.test(cmp)) return "gt";
  if (/below|under|less|</.test(cmp)) return "lt";
  return "eq";
}

export function archiveQuery(
  input: string,
  previous?: ArchiveQuery,
  now = new Date(),
): ArchiveQuery | undefined {
  const raw = input.toLowerCase().replace(/\s+/g, " ").trim();
  const date = raw.match(datePhrase)?.[0];
  const when = period(raw, now);
  const q = raw.replace(datePhrase, " ").replace(/[?!.]+$/, "")
    .trim().replace(/\s+/g, " ").replace(/ (?:for|on)$/, "");
  const clarify = { ...when, op: "clarify", term: "" };
  const patient = /\bpatients?\b/.test(q);
  const archive = patient || /\b(?:archived?|attachments?|reports?|pdfs?|documents?|images?|videos?|files?|laboratory|lab)\b/.test(q);
  if (previous && date && /^(?:and|now|what about|how about|try|for|instead)?$/.test(q))
    return { ...previous, ...when };

  const ip = q.match(ipPattern);
  const uhid = q.match(uhidPattern);
  // Remove the identifier before parsing values, so its digits can never
  // become a lab threshold or a phone number.
  const rest = q.replace(ipPattern, "").replace(uhidPattern, "").trim();
  const phone = (patient || previous || archive) && rest.match(/(?:^|\s|[:=])(\+?\d[\d ()-]{5,}\d)\b/);
  const labs = labAliases.filter(([alias]) => alias.test(rest));
  const lab = labs[0]?.[1];
  const beforeLab = lab ? rest.slice(0, rest.search(labs[0][0])) : "";
  const name = patientName((/\bpatient\b/.test(beforeLab) ? beforeLab : rest).trim().replace(/['’]s$/, ""), !!previous);
  const quoted = rest.match(/["“]([^"”]+)["”]/)?.[1];
  const match = rest.match(numericComparison);
  const polarity = rest.match(/\b(negative|positive)\b/)?.[1];
  const same = /\bsame\b.*\b(?:value|result|level)s?\b/.test(rest);

  // Never silently discard a patient filter or broaden it to a list.
  if ([ip, uhid, phone, name].filter(Boolean).length > 1 ||
      labs.length > 1 || (uhid && !/\d/.test(uhid[1])) ||
      /\b(?:uhid|ip (?:no|number|id))\b|\bip\s*[:#-]?\s*\d/.test(rest) ||
      (match && (polarity || rest.slice(match.index! + match[0].length).match(numericComparison))))
    return clarify;
  if (phone) {
    const digits = phone[1].replace(/\D/g, "");
    if (lab || polarity || !/^\d{7,15}$/.test(digits)) return clarify;
    return { ...when, term: digits, op: "phone" };
  }
  let identity: PatientFilter | undefined;
  if (ip) identity = { term: "IP" + ip[1], op: "ip" };
  if (uhid) identity = { term: uhid[1].toUpperCase(), op: "uhid" };
  if (name) identity = { term: name, op: "name" };
  if (identity && !lab)
    return match || polarity ? clarify : { ...when, ...identity };
  if (!identity && /\bpatient (?:name|id|number)\b/.test(q)) return clarify;

  // Preserve the current patient and time window on lab follow-ups. Plural
  // "patients" explicitly starts a new search across reports.
  const prior = /\bpatients\b/.test(q) ? undefined : lastPatient(previous);
  const scoped = identity ?? (lab || match || polarity || same ? prior : undefined);
  // A recipient number cannot identify the subject of a lab report.
  if (lab && !identity && !/\bpatients\b/.test(q) &&
      (previous?.op === "phone" || (!prior && /\b(?:his|her|their|this patient|that patient)\b/.test(q))))
    return clarify;
  if (lab && !identity && /\b(?:for|of) (?!\d|all\b|patients?\b|the patients\b)/.test(rest.slice(beforeLab.length)))
    return clarify;
  const lastTest = previous && (
    ["negative", "positive", "eq", "lt", "gt", "lte", "gte", "group"].includes(previous.op) ||
    (previous.op === "text" && labAliases.some(([, term]) => term === previous.term))
  ) ? previous : undefined;
  const followUp = lastTest && !lab && !quoted &&
    (same || (match || polarity) && /^(?:and |what about |how about |now |only |instead )?(?:[<>=≥≤]|over|under|above|below|more|less|at |greater|equal|negative|positive)/.test(q));
  const dates = previous && !date && (followUp || (!identity && scoped))
    ? { since: previous.since, until: previous.until, period: previous.period }
    : when;
  if (followUp && same && ["negative", "positive", "eq"].includes(lastTest.op))
    return { ...lastTest, ...dates };

  const test = lab ?? (followUp ? lastTest.term : undefined) ??
    (archive || previous ? quoted : undefined) ??
    q.match(
      /\b(?:patients?(?: list)? (?:with|having)|where|whose) ([\p{L}\d ]+?) (?:value |level )?(?:is )?(?:above|below|greater than|less than|more than|over|under|at least|at most|negative|positive|[<>=≥≤])/u,
    )?.[1];
  if (test) {
    if ((scoped && same) || (lab && !match && /(?:above|below|over|under|than|[<>=≥≤])$/.test(rest))) return clarify;
    const filter = { ...dates, term: test, ...(scoped && {patient: scoped}) };
    if (match)
      return { ...filter, op: comparison(match[1]), value: Number(match[2]) };
    const exact = rest.match(
      /\b(?:value(?: of)?|is|of|pcv|packed cell volume|ha?emoglobin|hgb|hb|hb ?a1c)\s+(-?\d+(?:\.\d+)?)\s*%?/,
    );
    if (exact && (lab || archive))
      return { ...filter, op: "eq", value: Number(exact[1]) };
    if (polarity) return { ...filter, op: polarity };
    return { ...filter, op: same ? "group" : "text" };
  }
  const plain = q.match(
    /(?:find |search (?:for )?)(.+?) (?:in|inside|from) (?:the )?(?:wati )?(?:archive|attachments?|files?|reports?|pdfs?|images?|videos?)/,
  );
  if (plain && !patient) return { ...when, term: plain[1].trim(), op: "text" };
  if (patient) {
    if (/^(?:(?:list|show|give|find|browse|check)(?: me)? )?(?:all )?(?:patients|patient (?:list|reports?|records?|files|data|details))(?: (?:for|sent))?$/.test(q) &&
        (date || /^(?:show|list|browse|all) |patient list|^patients$/.test(q)))
      return { ...when, term: "*", op: "patients" };
    return clarify;
  }
  if (/^(?:list|show|browse|search|all)(?: me)? (?:all )?(?:the )?(?:wati )?(?:archived?|attachments?)(?: wati)?(?: (?:files?|documents?|reports?|attachments?))?$/.test(q))
    return { ...when, term: "*", op: "all" };
  if (/\b(?:archived?|urine|medical report|lab reports?)\b/.test(q))
    return clarify;
}
export function repeatedValues(items: ArchiveHit[]) {
  const ids = new Map<string, Set<string>>();
  for (const item of items) {
    if (!item.ip || !item.value) continue;
    const group = ids.get(item.value) ?? new Set<string>();
    group.add(item.ip);
    ids.set(item.value, group);
  }
  return items
    .filter((i) => i.ip && (ids.get(i.value)?.size ?? 0) > 1)
    .sort((a, b) => Number(a.value) - Number(b.value));
}
async function send(org: string, csrf: string, body: unknown) {
  const response = await fetch(
    "/api/v1/organizations/" + encodeURIComponent(org) + "/wati/documents",
    {
      method: "POST",
      credentials: "same-origin",
      cache: "no-store",
      redirect: "error",
      headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(30000),
    },
  );
  if (!response.ok) throw Error("Archive unavailable");
  return response;
}
export async function searchArchive(
  org: string,
  csrf: string,
  query: ArchiveQuery,
  check: () => void,
  progress: (s: string) => void,
) {
  const report: ArchiveReport = { items: [], query, checked: 0, incomplete: 0 };
  const { period, ...filters } = query;
  let before: string | undefined;
  do {
    check();
    progress("Checking archived WATI files · " + report.checked + " reviewed");
    const res = await send(org, csrf, { action: "search", ...filters, before });
    const page = await res.json();
    check();
    report.checked += page.checked;
    report.incomplete += page.incomplete;
    report.items.push(...page.items);
    before = page.next;
  } while (before);
  if (query.op === "group") report.items = repeatedValues(report.items);
  return report;
}
export async function downloadFile(
  org: string,
  csrf: string,
  item: ArchiveHit,
) {
  const res = await send(org, csrf, { action: "download", id: item.id });
  const a = document.createElement("a");
  a.href = URL.createObjectURL(await res.blob());
  a.download = (item.file || "attachment")
    .replace(/[^a-z0-9._-]/gi, "_")
    .replace(
      /\.(?!pdf$|png$|jpe?g$|txt$|mp4$|webm$|docx$|pptx$|csv$|gif$)[^.]+$/i,
      ".bin",
    );
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 30000);
}
