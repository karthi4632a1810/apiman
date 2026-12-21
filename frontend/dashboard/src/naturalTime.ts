import type { Period } from "./analyticsTime";
import type { Interval, TimeRange } from "./watiAnalytics";

const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
const tz = zone === "Asia/Calcutta" ? "Asia/Kolkata" : zone;
const hourMs = 3600000;
const dayMs = 24 * hourMs;
const pad2 = (n: number) => String(n).padStart(2, "0");

function localMinute(d: Date) {
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}T${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

function makeRange(from: Date, to: Date, interval: Interval): TimeRange {
  return { from: from.toISOString(), to: to.toISOString(), interval, timezone: tz };
}

function presetWindow(period: Period, now = new Date()): TimeRange {
  const y = now.getFullYear(),
    m = now.getMonth(),
    d = now.getDate();
  const end = new Date(now.getTime() + 1);
  switch (period) {
    case "lastMonth":
      return makeRange(new Date(y, m - 1, 1), new Date(y, m, 1), "day");
    case "today":
      return makeRange(new Date(y, m, d), end, "hour");
    case "yesterday":
      return makeRange(new Date(y, m, d - 1), new Date(y, m, d), "hour");
    case "24h":
      return makeRange(new Date(+end - dayMs), end, "hour");
    case "week":
      return makeRange(new Date(y, m, d - 6), end, "day");
    case "day":
      return makeRange(new Date(y, m, d - 29), end, "day");
    case "month":
      return makeRange(new Date(y, m - 11, 1), end, "month");
    case "year":
      return makeRange(new Date(y - 4, 0, 1), end, "year");
  }
}

function customWindow(start: string, end: string): TimeRange | string {
  const from = new Date(start),
    last = new Date(end);
  if (
    start.length !== 16 ||
    end.length !== 16 ||
    localMinute(from) !== start ||
    localMinute(last) !== end
  ) {
    return "Choose a valid local date and time for both fields.";
  }
  const to = new Date(+last + 60000);
  const span = +to - +from;
  if (span <= 0) return "The end time must be at or after the start time.";
  if (span > dayMs * 3660) return "Choose a range of 10 years or less.";
  return makeRange(
    from,
    to,
    span <= 2 * dayMs
      ? "hour"
      : span <= 92 * dayMs
        ? "day"
        : span <= 3 * 366 * dayMs
          ? "month"
          : "year",
  );
}

export type ParsedWindow = {
  period: Period | "custom";
  range: TimeRange;
  label: string;
};

const MONTHS: Record<string, number> = {
  jan: 0,
  january: 0,
  feb: 1,
  february: 1,
  mar: 2,
  march: 2,
  apr: 3,
  april: 3,
  may: 4,
  jun: 5,
  june: 5,
  jul: 6,
  july: 6,
  aug: 7,
  august: 7,
  sep: 8,
  sept: 8,
  september: 8,
  oct: 9,
  october: 9,
  nov: 10,
  november: 10,
  dec: 11,
  december: 11,
};

function parseClockToken(raw: string): { h: number; m: number } | null {
  const s = raw.trim().toLowerCase();
  if (s === "noon" || s === "midday") return { h: 12, m: 0 };
  if (s === "midnight") return { h: 0, m: 0 };
  const match = s.match(/^(\d{1,2})(?::(\d{2}))?\s*(am|pm)?$/);
  if (!match) return null;
  let h = Number(match[1]);
  const m = Number(match[2] ?? "0");
  const meridiem = match[3];
  if (m < 0 || m > 59) return null;
  if (meridiem) {
    if (h < 1 || h > 12) return null;
    if (meridiem === "am") h = h === 12 ? 0 : h;
    else h = h === 12 ? 12 : h + 12;
  } else if (h < 0 || h > 23) {
    return null;
  }
  return { h, m };
}

function parseAnchorDate(raw: string, now: Date): Date | null {
  const lower = raw.toLowerCase();
  const base = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  if (lower.includes("day before yesterday")) {
    base.setDate(base.getDate() - 2);
    return base;
  }
  if (lower.includes("yesterday")) {
    base.setDate(base.getDate() - 1);
    return base;
  }
  if (lower.includes("today")) return base;

  const iso = lower.match(/\b(\d{4})-(\d{2})-(\d{2})\b/);
  if (iso) {
    const d = new Date(Number(iso[1]), Number(iso[2]) - 1, Number(iso[3]));
    if (!Number.isNaN(+d)) return d;
  }
  const dmy = lower.match(/\b(\d{1,2})\/(\d{1,2})\/(\d{4})\b/);
  if (dmy) {
    const d = new Date(Number(dmy[3]), Number(dmy[2]) - 1, Number(dmy[1]));
    if (!Number.isNaN(+d)) return d;
  }
  const monDay = lower.match(
    /\b(jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|jun(?:e)?|jul(?:y)?|aug(?:ust)?|sep(?:t|tember)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\s+(\d{1,2})(?:,?\s*(\d{4}))?\b/,
  );
  if (monDay) {
    const mo = MONTHS[monDay[1]];
    const dayNum = Number(monDay[2]);
    const yr = monDay[3] ? Number(monDay[3]) : now.getFullYear();
    const d = new Date(yr, mo, dayNum);
    if (!Number.isNaN(+d)) return d;
  }
  const dayMon = lower.match(
    /\b(\d{1,2})\s+(jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|jun(?:e)?|jul(?:y)?|aug(?:ust)?|sep(?:t|tember)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)(?:,?\s*(\d{4}))?\b/,
  );
  if (dayMon) {
    const mo = MONTHS[dayMon[2]];
    const dayNum = Number(dayMon[1]);
    const yr = dayMon[3] ? Number(dayMon[3]) : now.getFullYear();
    const d = new Date(yr, mo, dayNum);
    if (!Number.isNaN(+d)) return d;
  }
  return null;
}

function buildCustomWindow(start: Date, end: Date): ParsedWindow | null {
  const sMin = localMinute(start);
  const eMin = localMinute(end);
  const res = customWindow(sMin, eMin);
  if (typeof res === "string") return null;
  return {
    period: "custom",
    range: res,
    label: `${sMin.replace("T", " ")} to ${eMin.replace("T", " ")}`,
  };
}

export function parseFromToWindow(fromRaw?: string, toRaw?: string): ParsedWindow | null {
  if (!fromRaw || !toRaw) return null;
  const parseOne = (s: string): Date | null => {
    const clean = s.trim();
    if (/^\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}$/.test(clean)) {
      const normalized = clean.replace(" ", "T");
      const d = new Date(normalized);
      return Number.isNaN(+d) ? null : d;
    }
    if (/^\d{4}-\d{2}-\d{2}$/.test(clean)) {
      const d = new Date(`${clean}T00:00`);
      return Number.isNaN(+d) ? null : d;
    }
    const d = new Date(clean);
    return Number.isNaN(+d) ? null : d;
  };
  const from = parseOne(fromRaw);
  const to = parseOne(toRaw);
  if (!from || !to) return null;
  if (to <= from) return null;
  const start = new Date(from.getFullYear(), from.getMonth(), from.getDate(), from.getHours(), from.getMinutes());
  const end = new Date(to.getFullYear(), to.getMonth(), to.getDate(), to.getHours(), to.getMinutes());
  return buildCustomWindow(start, end);
}

/**
 * Parses natural-language time expressions into an exact local TimeRange.
 * Examples:
 * - "yesterday morning 10am to 5pm"
 * - "between 2pm and 6pm today"
 * - "last 3 hours"
 * - "yesterday evening"
 * - "Dec 20 9:30am to 1:15pm"
 */
export function parseNaturalTimeRange(question: string, now = new Date()): ParsedWindow | null {
  const lower = question.toLowerCase();

  // 1) Relative durations: "last 3 hours", "past 90 minutes"
  const rel = lower.match(/\b(?:last|past)\s+(\d{1,3})\s*(min(?:ute)?s?|hr?s?|hours?)\b/);
  if (rel) {
    const n = Number(rel[1]);
    if (n > 0) {
      const isMin = rel[2].startsWith("min");
      const end = new Date(now);
      const start = new Date(now.getTime() - n * (isMin ? 60000 : 3600000));
      const win = buildCustomWindow(start, end);
      if (win) return { ...win, label: `last ${n} ${isMin ? "minutes" : "hours"}` };
    }
  }

  // 2) Explicit clock time range: "<time1> to/until/and/- <time2>"
  const timeToken = "(?:\\d{1,2}(?::\\d{2})?\\s*(?:am|pm)|\\d{1,2}:\\d{2}|noon|midday|midnight)";
  const rangeRe = new RegExp(
    `(?:from|between)?\\s*(${timeToken})\\s*(?:to|till|until|and|-|–|—)\\s*(${timeToken})`,
    "i",
  );
  const rm = lower.match(rangeRe);
  if (rm) {
    const t1 = parseClockToken(rm[1]);
    const t2 = parseClockToken(rm[2]);
    if (t1 && t2) {
      const anchor = parseAnchorDate(lower, now) ?? new Date(now.getFullYear(), now.getMonth(), now.getDate());
      const start = new Date(anchor.getFullYear(), anchor.getMonth(), anchor.getDate(), t1.h, t1.m);
      const end = new Date(anchor.getFullYear(), anchor.getMonth(), anchor.getDate(), t2.h, t2.m);
      if (end < start) end.setDate(end.getDate() + 1);
      const win = buildCustomWindow(start, end);
      if (win) return win;
    }
  }

  // 3) Single explicit anchor + part-of-day window (only when no explicit clock times matched)
  const anchor = parseAnchorDate(lower, now);
  if (anchor) {
    const mk = (sh: number, sm: number, eh: number, em: number) =>
      buildCustomWindow(
        new Date(anchor.getFullYear(), anchor.getMonth(), anchor.getDate(), sh, sm),
        new Date(anchor.getFullYear(), anchor.getMonth(), anchor.getDate(), eh, em),
      );
    if (/\bmorning\b/.test(lower)) return mk(6, 0, 12, 0);
    if (/\bafternoon\b/.test(lower)) return mk(12, 0, 17, 0);
    if (/\bevening\b/.test(lower)) return mk(17, 0, 21, 0);
    if (/\bnight\b/.test(lower)) return mk(21, 0, 23, 59);
    if (!/\b(today|yesterday)\b/.test(lower)) {
      return mk(0, 0, 23, 59);
    }
  }

  // 4) Standard presets
  if (/\byesterday\b/.test(lower)) return { period: "yesterday", range: presetWindow("yesterday", now), label: "yesterday" };
  if (/\btoday\b/.test(lower)) return { period: "today", range: presetWindow("today", now), label: "today" };
  if (/\blast month\b/.test(lower)) return { period: "lastMonth", range: presetWindow("lastMonth", now), label: "last month" };
  if (/\b(?:7 days|last week|past week|this week)\b/.test(lower)) return { period: "week", range: presetWindow("week", now), label: "last 7 days" };
  if (/\b(?:30 days|last 30 days|past 30 days)\b/.test(lower)) return { period: "day", range: presetWindow("day", now), label: "last 30 days" };
  if (/\byearly\b/.test(lower)) return { period: "year", range: presetWindow("year", now), label: "yearly" };
  if (/\bmonthly\b/.test(lower)) return { period: "month", range: presetWindow("month", now), label: "monthly" };

  return null;
}
