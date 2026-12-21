import type { Period } from "./analyticsTime";
import type {
  ReportColumn,
  ReportColumnType,
  ReportFormat,
  ReportSpec,
  ReportTheme,
} from "./customReport";

const HEX_RE = /^#[0-9a-fA-F]{6}$/;

function isSafeHex(value: unknown): value is string {
  return typeof value === "string" && HEX_RE.test(value.trim());
}

export type CopilotToolCall = {
  tool: string;
  args: Record<string, unknown>;
};

export type DialogTab = "overview" | "request" | "response" | "metadata";
export type DetailSection = "trend" | "breakdown" | "calls";

export type FocusState = {
  app?: string;
  provider?: string;
  trace_id?: string;
  date_range?: string;
  template?: string;
  error_code?: string;
};

export type UiAction =
  | { type: "NAVIGATE"; route: string }
  | { type: "SET_SERVICE_THEME"; service: string }
  | {
      type: "SET_FILTERS";
      period?: Period | "custom";
      from?: string;
      to?: string;
      app?: string;
      provider?: string;
      sent?: boolean;
      webhook?: boolean;
      outcome?: "all" | "success" | "failed";
      status?: string;
      event_status?: string;
      section?: DetailSection;
    }
  | { type: "OPEN_CALL_MODAL"; trace_id: string; tab?: DialogTab }
  | { type: "NAV_HISTORY"; steps_back?: number; restore_label?: string }
  | { type: "SCROLL_TO"; target?: string; direction?: "up" | "down" | "top" | "bottom" }
  | { type: "CLICK_ELEMENT"; label: string }
  | { type: "HIGHLIGHT_ELEMENT"; label: string }
  | ({ type: "GENERATE_REPORT" } & ReportSpec)
  | { type: "OPEN_PATIENT_SEARCH" };

export type CopilotResponse = {
  thoughtSummary: string;
  toolCalls: CopilotToolCall[];
  knowledgeSources: string[];
  uiActions: UiAction[];
  focusUpdates?: FocusState;
  reply: string;
  captionsSummary: string;
  routeToPatientSearch: boolean;
  screen?: string;
  provider?: string;
  period?: Period;
  outcome?: "all" | "success" | "failed";
};

const ALLOWED_SCREENS = new Set([
  "overview",
  "applications",
  "services",
  "analytics",
  "docs",
  "audit",
  "trash",
]);

const ALLOWED_SERVICES = new Set(["wati", "gemini", "groq", "openrouter", "sarvam"]);
const ALLOWED_PERIODS = new Set<Period>([
  "today",
  "yesterday",
  "week",
  "day",
  "lastMonth",
  "month",
  "year",
  "24h",
]);
const ALLOWED_TABS = new Set<DialogTab>(["overview", "request", "response", "metadata"]);
const ALLOWED_SECTIONS = new Set<DetailSection>(["trend", "breakdown", "calls"]);
const ALLOWED_DIRECTIONS = new Set(["up", "down", "top", "bottom"]);
const ALLOWED_OUTCOMES = new Set<"all" | "success" | "failed">(["all", "success", "failed"]);
const ALLOWED_STATUSES = new Set(["queued", "sent", "delivered", "read", "replied", "failed"]);
const ALLOWED_FORMATS = new Set<ReportFormat>(["excel", "pdf", "csv", "json"]);
const ALLOWED_COL_TYPES = new Set<ReportColumnType>([
  "string",
  "number",
  "percent",
  "currency",
  "ms",
]);
const UUID_RE = /^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/i;

export const BLOCKED_CLICK_KEYWORDS = [
  "delete",
  "remove",
  "revoke",
  "sign out",
  "logout",
  "log out",
  "save password",
  "change password",
  "create application",
  "update",
  "rotate",
  "trash",
  "issue key",
  "issue assistant",
  "disable",
  "clear conversation",
];

export function isSafeClickLabel(raw: string): boolean {
  const lower = raw.trim().toLowerCase();
  if (!lower || lower.length > 100) return false;
  return !BLOCKED_CLICK_KEYWORDS.some((kw) => lower.includes(kw));
}

export function routeToScreen(route: string): string | undefined {
  const clean = route.trim().replace(/^\/+/, "").toLowerCase();
  return ALLOWED_SCREENS.has(clean) ? clean : undefined;
}

export function resolveWatiChannel(
  sent?: boolean,
  webhook?: boolean,
): "all" | "sent" | "webhook" | "sent_webhook" | undefined {
  if (sent === undefined && webhook === undefined) return undefined;
  const s = sent ?? true;
  const w = webhook ?? true;
  if (s && w) return "sent_webhook";
  if (s) return "sent";
  if (w) return "webhook";
  return "all";
}

function clampString(raw: unknown, max: number, fallback = ""): string {
  if (typeof raw !== "string") return fallback;
  const trimmed = raw.trim();
  if (!trimmed) return fallback;
  return trimmed.length <= max ? trimmed : `${trimmed.slice(0, max - 1).trimEnd()}…`;
}

export function parseReportAction(o: Record<string, unknown>): ReportSpec | undefined {
  const rawFormat = typeof o.format === "string" ? o.format.trim().toLowerCase() : "excel";
  const format: ReportFormat = ALLOWED_FORMATS.has(rawFormat as ReportFormat)
    ? (rawFormat as ReportFormat)
    : "excel";

  const columns: ReportColumn[] = [];
  if (Array.isArray(o.columns)) {
    for (const item of o.columns.slice(0, 15)) {
      if (!item || typeof item !== "object" || Array.isArray(item)) continue;
      const c = item as Record<string, unknown>;
      const key = typeof c.key === "string" ? c.key.trim() : "";
      const label = typeof c.label === "string" ? c.label.trim() : "";
      if (!key || !label || key.length > 64 || label.length > 80) continue;
      const col: ReportColumn = { key, label };
      if (typeof c.type === "string" && ALLOWED_COL_TYPES.has(c.type as ReportColumnType)) {
        col.type = c.type as ReportColumnType;
      }
      if (typeof c.formula === "string") {
        const f = c.formula.trim();
        if (f && f.length <= 200) col.formula = f;
      }
      columns.push(col);
    }
  }
  if (!columns.length) return undefined;

  const theme: ReportTheme = {};
  if (o.theme && typeof o.theme === "object" && !Array.isArray(o.theme)) {
    const t = o.theme as Record<string, unknown>;
    if (isSafeHex(t.primary)) theme.primary = t.primary.trim();
    if (isSafeHex(t.accent)) theme.accent = t.accent.trim();
    if (isSafeHex(t.headerText)) theme.headerText = t.headerText.trim();
    if (isSafeHex(t.stripe)) theme.stripe = t.stripe.trim();
  }

  const summary: string[] = Array.isArray(o.summary)
    ? o.summary
        .filter((s): s is string => typeof s === "string" && s.trim().length > 0)
        .map((s) => clampString(s, 260))
        .slice(0, 10)
    : [];

  const rows: Record<string, unknown>[] = Array.isArray(o.rows)
    ? o.rows
        .filter((r): r is Record<string, unknown> => !!r && typeof r === "object" && !Array.isArray(r))
        .slice(0, 200)
    : [];

  return {
    format,
    title: clampString(o.title, 120, "APIMAN Custom Report"),
    subtitle: clampString(o.subtitle, 180, ""),
    theme,
    summary,
    columns,
    rows,
    include_totals_row: typeof o.include_totals_row === "boolean" ? o.include_totals_row : true,
  };
}

export function parseUiActions(raw: unknown): UiAction[] {
  if (!Array.isArray(raw)) return [];
  const out: UiAction[] = [];
  for (const item of raw.slice(0, 10)) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const o = item as Record<string, unknown>;
    switch (o.type) {
      case "NAVIGATE": {
        if (typeof o.route === "string" && routeToScreen(o.route)) {
          out.push({ type: "NAVIGATE", route: `/${routeToScreen(o.route)}` });
        }
        break;
      }
      case "SET_SERVICE_THEME": {
        if (typeof o.service === "string") {
          const svc = o.service.trim().toLowerCase();
          if (svc === "" || ALLOWED_SERVICES.has(svc)) {
            out.push({ type: "SET_SERVICE_THEME", service: svc });
          }
        }
        break;
      }
      case "SET_FILTERS": {
        const action: Extract<UiAction, { type: "SET_FILTERS" }> = { type: "SET_FILTERS" };
        if (typeof o.period === "string") {
          if (o.period === "custom") action.period = "custom";
          else if (ALLOWED_PERIODS.has(o.period as Period)) action.period = o.period as Period;
        }
        if (typeof o.from === "string" && o.from.trim().length <= 40) action.from = o.from.trim();
        if (typeof o.to === "string" && o.to.trim().length <= 40) action.to = o.to.trim();
        if (typeof o.app === "string") {
          const clean = o.app.trim().toLowerCase();
          if (clean && clean !== "null" && clean.length <= 80) action.app = clean;
        }
        if (typeof o.provider === "string") {
          const svc = o.provider.trim().toLowerCase();
          if (svc === "" || ALLOWED_SERVICES.has(svc)) action.provider = svc;
        }
        if (typeof o.sent === "boolean") action.sent = o.sent;
        if (typeof o.webhook === "boolean") action.webhook = o.webhook;
        if (typeof o.outcome === "string") {
          const outVal = o.outcome.trim().toLowerCase();
          if (ALLOWED_OUTCOMES.has(outVal as "all" | "success" | "failed")) {
            action.outcome = outVal as "all" | "success" | "failed";
          }
        }
        const statusRaw = typeof o.event_status === "string" ? o.event_status : o.status;
        if (typeof statusRaw === "string") {
          const st = statusRaw.trim().toLowerCase();
          if (st === "" || ALLOWED_STATUSES.has(st)) {
            action.status = st;
            action.event_status = st;
          }
        }
        if (typeof o.section === "string" && ALLOWED_SECTIONS.has(o.section as DetailSection)) {
          action.section = o.section as DetailSection;
        }
        out.push(action);
        break;
      }
      case "OPEN_CALL_MODAL": {
        if (typeof o.trace_id === "string" && UUID_RE.test(o.trace_id.trim())) {
          const act: Extract<UiAction, { type: "OPEN_CALL_MODAL" }> = {
            type: "OPEN_CALL_MODAL",
            trace_id: o.trace_id.trim(),
          };
          if (typeof o.tab === "string" && ALLOWED_TABS.has(o.tab.trim().toLowerCase() as DialogTab)) {
            act.tab = o.tab.trim().toLowerCase() as DialogTab;
          }
          out.push(act);
        }
        break;
      }
      case "NAV_HISTORY": {
        const act: Extract<UiAction, { type: "NAV_HISTORY" }> = { type: "NAV_HISTORY" };
        if (typeof o.steps_back === "number" && Number.isFinite(o.steps_back)) {
          act.steps_back = Math.max(1, Math.min(20, Math.trunc(o.steps_back)));
        }
        if (typeof o.restore_label === "string" && o.restore_label.trim()) {
          act.restore_label = clampString(o.restore_label, 80);
        }
        out.push(act);
        break;
      }
      case "SCROLL_TO": {
        const act: Extract<UiAction, { type: "SCROLL_TO" }> = { type: "SCROLL_TO" };
        if (typeof o.direction === "string") {
          const dir = o.direction.trim().toLowerCase();
          if (ALLOWED_DIRECTIONS.has(dir)) {
            act.direction = dir as "up" | "down" | "top" | "bottom";
          }
        }
        if (typeof o.target === "string" && o.target.trim()) {
          act.target = clampString(o.target, 100);
        }
        if (act.direction || act.target) out.push(act);
        break;
      }
      case "CLICK_ELEMENT": {
        if (typeof o.label === "string" && isSafeClickLabel(o.label)) {
          out.push({ type: "CLICK_ELEMENT", label: o.label.trim() });
        }
        break;
      }
      case "HIGHLIGHT_ELEMENT": {
        if (typeof o.label === "string" && isSafeClickLabel(o.label)) {
          out.push({ type: "HIGHLIGHT_ELEMENT", label: o.label.trim() });
        }
        break;
      }
      case "GENERATE_REPORT": {
        const report = parseReportAction(o);
        if (report) {
          out.push({ type: "GENERATE_REPORT", ...report });
        }
        break;
      }
      case "OPEN_PATIENT_SEARCH": {
        out.push({ type: "OPEN_PATIENT_SEARCH" });
        break;
      }
      default:
        break;
    }
  }
  return out;
}

export function clampCaptions(text: string, maxChars = 180): string {
  const clean = text.trim();
  if (clean.length <= maxChars) return clean;
  return clean.slice(0, maxChars - 1).trimEnd() + "…";
}

export function parseCopilotResponse(raw: unknown): CopilotResponse | undefined {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return undefined;
  const o = raw as Record<string, unknown>;
  const replyRaw =
    typeof o.reply === "string" && o.reply.trim()
      ? o.reply.trim()
      : typeof o.answer === "string" && o.answer.trim()
        ? o.answer.trim()
        : "";
  if (!replyRaw) return undefined;

  const toolCalls: CopilotToolCall[] = Array.isArray(o.tool_calls)
    ? o.tool_calls
        .filter(
          (tc): tc is Record<string, unknown> =>
            !!tc && typeof tc === "object" && !Array.isArray(tc),
        )
        .filter((tc) => typeof tc.tool === "string" && tc.tool.trim().length > 0)
        .map((tc) => ({
          tool: String(tc.tool),
          args:
            tc.args && typeof tc.args === "object" && !Array.isArray(tc.args)
              ? (tc.args as Record<string, unknown>)
              : {},
        }))
    : [];

  const captionsRaw =
    typeof o.captions_summary === "string" && o.captions_summary.trim()
      ? o.captions_summary.trim()
      : replyRaw;

  let focusUpdates: FocusState | undefined;
  if (o.focus_updates && typeof o.focus_updates === "object" && !Array.isArray(o.focus_updates)) {
    const f = o.focus_updates as Record<string, unknown>;
    const next: FocusState = {};
    for (const k of ["app", "provider", "trace_id", "date_range", "template", "error_code"] as const) {
      if (typeof f[k] === "string" && f[k].trim()) next[k] = clampString(f[k], 120);
    }
    if (Object.keys(next).length) focusUpdates = next;
  }

  const knowledgeSources: string[] = Array.isArray(o.knowledge_sources)
    ? Array.from(
        new Set(
          o.knowledge_sources
            .filter((s): s is string => typeof s === "string" && s.trim().length > 0)
            .map((s) => s.trim().toLowerCase().slice(0, 60)),
        ),
      )
    : [];

  return {
    thoughtSummary: typeof o.thought_summary === "string" ? o.thought_summary.trim() : "",
    toolCalls,
    knowledgeSources,
    uiActions: parseUiActions(o.ui_actions),
    focusUpdates,
    reply: replyRaw,
    captionsSummary: clampCaptions(captionsRaw, 180),
    routeToPatientSearch: o.route_to_patient_search === true,
    screen: typeof o.screen === "string" ? routeToScreen(o.screen) : undefined,
    provider:
      typeof o.provider === "string" && ALLOWED_SERVICES.has(o.provider.toLowerCase())
        ? o.provider.toLowerCase()
        : undefined,
    period:
      typeof o.period === "string" && ALLOWED_PERIODS.has(o.period as Period)
        ? (o.period as Period)
        : undefined,
    outcome:
      typeof o.outcome === "string" &&
      ALLOWED_OUTCOMES.has(o.outcome.toLowerCase() as "all" | "success" | "failed")
        ? (o.outcome.toLowerCase() as "all" | "success" | "failed")
        : undefined,
  };
}
