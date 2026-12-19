import type { CallBucket, CallCounts, Interval, ServiceSeriesPoint, TimeRange } from "./watiAnalytics";

export type Period = "lastMonth" | "day" | "month" | "year" | "week" | "today" | "yesterday" | "24h";
const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
export const timezone = zone === "Asia/Calcutta" ? "Asia/Kolkata" : zone;
const hour = 3600000;
const day = 24 * hour;
const pad = (n: number) => String(n).padStart(2, "0");

// The API receives instants, and labels its buckets in the user's calendar zone.
export function localMinute(d: Date) {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function range(from: Date, to: Date, interval: Interval): TimeRange {
  return { from: from.toISOString(), to: to.toISOString(), interval, timezone };
}

export function preset(period: Period, now = new Date()): TimeRange {
  const y = now.getFullYear(),
    m = now.getMonth(),
    d = now.getDate();
  const end = new Date(now.getTime() + 1);
  switch (period) {
    case "lastMonth": return range(new Date(y,m-1,1), new Date(y,m,1),"day");
    case "today":
      return range(new Date(y, m, d), end, "hour");
    case "yesterday":
      return range(new Date(y, m, d - 1), new Date(y, m, d), "hour");
    case "24h":
      return range(new Date(+end - day), end, "hour");
    case "week":
      return range(new Date(y, m, d - 6), end, "day");
    case "day":
      return range(new Date(y, m, d - 29), end, "day");
    case "month":
      return range(new Date(y, m - 11, 1), end, "month");
    case "year":
      return range(new Date(y - 4, 0, 1), end, "year");
  }
}

// Both entered minutes are inclusive. Convert once to the API's exclusive upper bound.
export function customRange(start: string, end: string): TimeRange | string {
  const from = new Date(start),
    last = new Date(end);
  if (start.length !== 16 || end.length !== 16 || localMinute(from) !== start || localMinute(last) !== end) {
    return "Choose a valid local date and time for both fields.";
  }
  const to = new Date(+last + 60000);
  const span = +to - +from;
  if (span <= 0) return "The end time must be at or after the start time.";
  if (span > day * 3660) return "Choose a range of 10 years or less.";
  return range(
    from,
    to,
    span <= 2 * day ? "hour" : span <= 92 * day ? "day" : span <= 3 * 366 * day ? "month" : "year",
  );
}

export function bucketList(window: TimeRange): string[] {
  return fillSeries([], window).map((b) => b.bucket);
}

export function fillServiceSeries(
  serviceSeries: ServiceSeriesPoint[],
  window: TimeRange,
  includeKeys?: string[],
): Map<string, CallBucket[]> {
  const buckets = bucketList(window);
  const byKey = new Map<string, Map<string, CallBucket>>();
  for (const pt of serviceSeries) {
    let inner = byKey.get(pt.seriesKey);
    if (!inner) {
      inner = new Map<string, CallBucket>();
      byKey.set(pt.seriesKey, inner);
    }
    const prev = inner.get(pt.bucket);
    inner.set(pt.bucket, {
      bucket: pt.bucket,
      totalCalls: (prev?.totalCalls ?? 0) + pt.totalCalls,
      successCalls: (prev?.successCalls ?? 0) + pt.successCalls,
      failedCalls: (prev?.failedCalls ?? 0) + pt.failedCalls,
    });
  }
  const keys = includeKeys ?? Array.from(byKey.keys());
  const result = new Map<string, CallBucket[]>();
  for (const key of keys) {
    const inner = byKey.get(key);
    result.set(
      key,
      buckets.map(
        (bucket) =>
          inner?.get(bucket) ?? { bucket, totalCalls: 0, successCalls: 0, failedCalls: 0 },
      ),
    );
  }
  return result;
}

export function fillSeries(series: CallBucket[], window: TimeRange): CallBucket[] {
  const byBucket = new Map(series.map((item) => [item.bucket, item]));
  const cursor = new Date(window.from);
  const end = new Date(window.to);
  const filled: CallBucket[] = [];
  if (window.interval === "year") cursor.setMonth(0, 1);
  if (window.interval === "month") cursor.setDate(1);
  if (window.interval !== "hour") cursor.setHours(0);
  cursor.setMinutes(0, 0, 0);
  while (cursor < end) {
    const bucket = localMinute(cursor).slice(0, 13) + ":00:00";
    filled.push(byBucket.get(bucket) ?? { bucket, totalCalls: 0, successCalls: 0, failedCalls: 0 });
    // Calendar arithmetic also handles 23/25-hour days. Repeated hours share one SQL bucket.
    switch (window.interval) {
      case "hour":
        cursor.setHours(cursor.getHours() + 1);
        break;
      case "day":
        cursor.setDate(cursor.getDate() + 1);
        break;
      case "month":
        cursor.setMonth(cursor.getMonth() + 1);
        break;
      case "year":
        cursor.setFullYear(cursor.getFullYear() + 1);
        break;
    }
  }
  return filled;
}

const dates = {
  hour: new Intl.DateTimeFormat(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  }),
  day: new Intl.DateTimeFormat(undefined, { year: "numeric", month: "short", day: "numeric" }),
  month: new Intl.DateTimeFormat(undefined, { year: "numeric", month: "short" }),
  year: new Intl.DateTimeFormat(undefined, { year: "numeric" }),
};
const ticks = {
  hour: new Intl.DateTimeFormat(undefined, { hourCycle: "h23", hour: "2-digit", minute: "2-digit" }),
  day: new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" }),
  month: new Intl.DateTimeFormat(undefined, { month: "short", year: "2-digit" }),
  year: dates.year,
};

export function label(bucket: string, interval: Interval, compact = false) {
  return (compact ? ticks : dates)[interval].format(new Date(bucket));
}

export function describeRange(window: TimeRange, custom: boolean) {
  const formatter = dates[custom ? "hour" : window.interval];
  return formatter.formatRange(new Date(window.from), new Date(Date.parse(window.to) - 1));
}

export function sumCalls(series: CallCounts[]): CallCounts {
  return series.reduce(
    (a, b) => ({
      totalCalls: a.totalCalls + b.totalCalls,
      successCalls: a.successCalls + b.successCalls,
      failedCalls: a.failedCalls + b.failedCalls,
    }),
    { totalCalls: 0, successCalls: 0, failedCalls: 0 },
  );
}

export function successRate({ totalCalls, successCalls }: CallCounts) {
  return totalCalls ? ((100 * successCalls) / totalCalls).toFixed(1) + "%" : "—";
}

export function bucketWindow(parent:TimeRange, bucket:string):TimeRange {
  const start=new Date(bucket), end=new Date(start);
  switch(parent.interval){
    case "hour": end.setHours(end.getHours()+1); break;
    case "day": end.setDate(end.getDate()+1); break;
    case "month": end.setMonth(end.getMonth()+1); break;
    case "year": end.setFullYear(end.getFullYear()+1); break;
  }
  return range(new Date(Math.max(+start, Date.parse(parent.from))),new Date(Math.min(+end,Date.parse(parent.to))),
    parent.interval==="year"?"month":parent.interval==="month"?"day":"hour");
}
