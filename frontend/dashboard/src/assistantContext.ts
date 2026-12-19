import type {
  AnalyticsFilters,
  AnalyticsSummary,
  TimeRange,
} from "./watiAnalytics";
import type { Period } from "./analyticsTime";

export type ReportState = AnalyticsFilters & {
  period: Period | "custom";
  range: TimeRange;
  appName?: string;
  outcome: "all" | "success" | "failed";
  statusFilter?: string;
  operationInfo?: { id: string; name: string };
  section?: string;
};
export type Visit = {
  screen: string;
  selection?: string;
  workspace?: string;
  tab?: string;
  filters?: Record<string, string>;
  report?: ReportState;
  overviewPeriod?: Period;
};
const labels: Record<string, string> = {
  today: "today",
  yesterday: "yesterday",
  week: "last 7 days",
  day: "last 30 days",
  month: "last 12 months",
  year: "last 5 years",
  lastMonth: "last month",
  custom: "custom range",
  overview: "Overview",
  analytics: "Analytics",
  services: "Services",
  applications: "Applications",
  docs: "Docs",
  audit: "Audit",
  trash: "Trash",
  trend: "Trends",
  breakdown: "API breakdown",
  calls: "Recent calls",
};
export function title(key: string) {
  return labels[key] ?? key;
}
export function scope(v: Visit) {
  const r = v.report;
  if (!r)
    return [
      title(v.screen),
      v.workspace || v.selection,
      v.tab,
      ...Object.values(v.filters ?? {}).filter(Boolean),
      v.overviewPeriod && title(v.overviewPeriod),
    ]
      .filter(Boolean)
      .join(" · ");
  const channel =
    r.watiChannel === "webhook"
      ? "webhooks only"
      : r.watiChannel === "sent"
        ? "sends only"
        : r.watiChannel === "sent_webhook"
          ? "sends & webhooks"
          : "";
  const time =
    r.period === "custom"
      ? new Date(r.range.from).toLocaleString() +
        " – " +
        new Date(Date.parse(r.range.to) - 1).toLocaleString()
      : title(r.period);
  return [
    title(v.screen),
    r.section && title(r.section),
    r.appName || "All applications",
    r.providerSlug?.toUpperCase() || "All providers",
    channel,
    r.operationInfo?.name,
    time,
    r.outcome !== "all" && r.outcome,
    r.statusFilter &&
      r.watiChannel?.includes("webhook") &&
      r.statusFilter + " events",
  ]
    .filter(Boolean)
    .join(" · ");
}
export function remember(history: Visit[], v: Visit) {
  const prev = history.at(-1);
  const key = (a: Visit) =>
    JSON.stringify([
      a.screen,
      a.selection,
      a.workspace,
      a.tab,
      a.filters,
      a.overviewPeriod,
      a.report?.applicationId,
      a.report?.providerSlug,
      a.report?.watiChannel,
      a.report?.period,
      a.report?.period === "custom" && a.report.range,
      a.report?.outcome,
      a.report?.operation,
      a.report?.statusFilter,
      a.report?.section,
    ]);
  if (prev && key(prev) === key(v)) history[history.length - 1] = v;
  else history.push(v);
  if (history.length > 80) history.shift();
}
export function previousIndex(history: Visit[], question: string) {
  const webhook = /web\s*hooks?/i.test(question);
  if (webhook) {
    const end = history.length - 1;
    for (let i = end; i >= 0; i--)
      if (history[i].report?.watiChannel === "webhook") return i;
    for (let i = end; i >= 0; i--)
      if (history[i].report?.watiChannel === "sent_webhook") return i;
    return -1;
  }
  const n = Number(question.match(/\b(\d+) steps?\b/i)?.[1] ?? 1);
  return history.length - 1 - n;
}
export function explainReport(r: ReportState, data: AnalyticsSummary) {
  const { totalCalls, failedCalls } = data.totals;
  const { webhookEvents, eventStatuses } = data.watiDelivery;
  if (r.watiChannel === "webhook") {
    const who = r.appName || "all applications";
    const counts = Object.entries(eventStatuses)
      .filter(([, n]) => n)
      .sort((a, b) => b[1] - a[1])
      .map(([name, n]) => n + " " + name)
      .join(", ");
    return (
      "You're looking at webhook activity for " +
      who +
      " (" +
      title(r.period) +
      "). " +
      (webhookEvents
        ? "APIMAN received " +
          webhookEvents +
          " delivery updates" +
          (counts ? ", including " + counts : "") +
          ". One message can generate several updates. "
        : "There are no incoming events in this view. The shared callback belongs to apiman, even when another app sent the message. ") +
      (totalCalls
        ? "I also found " + totalCalls + " calls to manage webhooks."
        : "No one called the webhook management API here.") +
      (r.statusFilter
        ? " The event list is narrowed to " +
          r.statusFilter +
          ". The chart covers all statuses."
        : "")
    );
  }
  const peak = data.series
    .slice()
    .sort((a, b) => b.totalCalls - a.totalCalls)[0];
  const error = data.byFailure.slice().sort((a, b) => b.count - a.count)[0];
  return (
    "You're looking at " +
    scope({ screen: "analytics", report: r }) +
    ". " +
    (totalCalls
      ? "I counted " +
        totalCalls +
        " gateway calls. " +
        (failedCalls
          ? failedCalls + " failed."
          : "All succeeded at the gateway.")
      : "I didn't find any gateway calls in this range.") +
    (webhookEvents
      ? " The yellow line counts " +
        webhookEvents +
        " separate delivery updates."
      : "") +
    (peak
      ? " The busiest interval started " +
        new Date(peak.bucket).toLocaleString() +
        " with " +
        peak.totalCalls +
        " calls."
      : "") +
    (error
      ? " The most common recorded error was " +
        error.errorCode +
        " (" +
        error.count +
        ")."
      : "")
  );
}
