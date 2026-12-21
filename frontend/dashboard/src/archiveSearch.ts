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
type Query = {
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
  query: Query;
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
  if (/yesterday/.test(q))
    return { period: "yesterday", since: at(day - 1), until: at(day) };
  const days = q.match(/last (\d{1,4}) days?/);
  const start = days
    ? at(day - Number(days[1]) + 1)
    : /today/.test(q)
      ? at(day)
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
export function archiveQuery(
  input: string,
  previous?: Query,
  now = new Date(),
): Query | undefined {
  const q = input.toLowerCase().replace(/\s+/g, " ").trim();
  const when = period(q, now);
  const ip = q.match(/\bip\s*(?:(?:no\.?|number)\s*)?[:#-]?\s*(\d{4,})\b/);
  if (ip) return { ...when, term: "IP" + ip[1], op: "ip" };
  const quoted = q.match(/["“]([^"”]+)["”]/)?.[1];
  const same = /\bsame (?:value|result|level)/.test(q);
  const term = /packed cell volume|\bpcv\b|ha?ematocrit/.test(q)
    ? "packed cell volume"
    : /urine (?:glucose|sugar)|glucose (?:in )?urine/.test(q)
      ? "urine glucose"
      : quoted;
  const archive =
    /\b(?:archive[d]?|attachments?|reports?|pdfs?|documents?|image[s]?|video[s]?|files?|patients?|laboratory|lab)\b/.test(
      q,
    );
  const match = q.match(
    /(at least|at most|greater than or equal to|less than or equal to|greater than|less than|over|above|below|under|equals?|>=|<=|=|>|<)\s*(-?\d+(?:\.\d+)?)/,
  );
  const test =
    term ??
    q.match(
      /\b(?:patients? (?:with|having)|where|whose) ([\p{L} ]+?) (?:value |level )?(?:above|below|greater than|less than|over|under|at least|at most|is negative|is positive|negative|positive|[<>=])/u,
    )?.[1];
  if (
    same &&
    previous &&
    !term &&
    previous.op !== "ip" &&
    previous.op !== "text" &&
    previous.op !== "all"
  )
    return previous.op === "negative" ||
      previous.op === "positive" ||
      previous.op === "eq"
      ? { ...previous, ...when }
      : { term: previous.term, op: "group", ...when };
  if (
    test &&
    (archive || !quoted || /packed cell volume|urine glucose/.test(test))
  ) {
    if (match) {
      const [, cmp, v] = match;
      const op = /at least|greater than or equal|>=/.test(cmp)
        ? "gte"
        : /at most|less than or equal|<=/.test(cmp)
          ? "lte"
          : /above|over|greater|>/.test(cmp)
            ? "gt"
            : /below|under|less|</.test(cmp)
              ? "lt"
              : "eq";
      return { ...when, term: test, op, value: Number(v) };
    }
    const exact = q.match(
      /(?:value(?: of)?|equal to|is|of|pcv|packed cell volume)\s*(-?\d+(?:\.\d+)?)\s*%?/,
    );
    if (exact)
      return { ...when, term: test, op: "eq", value: Number(exact[1]) };
    if (/\b(negative|positive)\b/.test(q))
      return {
        ...when,
        term: test,
        op: q.includes("negative") ? "negative" : "positive",
      };
    return { ...when, term: test, op: same ? "group" : "text" };
  }
  if (
    /\b(?:list|show|browse|all)\b/.test(q) &&
    /\b(?:archive[d]?|attachments?)\b/.test(q)
  )
    return { ...when, term: "*", op: "all" };
  const patient = q.match(
    /\bpatient (?:name|named)(?: is)?\s*[:=]?\s*([\p{L}.]+)/u,
  );
  if (patient) return { ...when, term: patient[1], op: "text" };
  const plain = q.match(
    /(?:find|search (?:for )?)(.+?) (?:in|inside|from) (?:the )?(?:wati )?(?:archive|attachments?|files?|reports?|pdfs?|images?|videos?)/,
  );
  if (plain) return { ...when, term: plain[1].trim(), op: "text" };
  if (
    /\b(?:patient[s]?|archive[d]?|urine|h(?:ae|e)moglobin|medical report|lab report|uhid)\b/.test(
      q,
    )
  )
    return { ...when, op: "clarify", term: "" };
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
  query: Query,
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
