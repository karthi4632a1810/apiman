import type { Period } from "./analyticsTime";

export type CopilotToolCall = {
  tool: string;
  args: Record<string, unknown>;
};

export type UiAction =
  | { type: "NAVIGATE"; route: string }
  | { type: "SET_SERVICE_THEME"; service: string }
  | {
      type: "SET_FILTERS";
      period?: Period;
      app?: string;
      provider?: string;
      sent?: boolean;
      webhook?: boolean;
      outcome?: "all" | "success" | "failed";
      status?: string;
    }
  | { type: "OPEN_CALL_MODAL"; trace_id: string }
  | { type: "OPEN_PATIENT_SEARCH" };

export type CopilotResponse = {
  thoughtSummary: string;
  toolCalls: CopilotToolCall[];
  uiActions: UiAction[];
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
const ALLOWED_PERIODS = new Set<Period>(["today", "yesterday", "week", "day", "lastMonth"]);
const ALLOWED_OUTCOMES = new Set<"all" | "success" | "failed">(["all", "success", "failed"]);
const ALLOWED_STATUSES = new Set(["queued", "sent", "delivered", "read", "replied", "failed"]);
const UUID_RE = /^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/i;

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

export function parseUiActions(raw: unknown): UiAction[] {
  if (!Array.isArray(raw)) return [];
  const out: UiAction[] = [];
  for (const item of raw.slice(0, 8)) {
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
        if (typeof o.period === "string" && ALLOWED_PERIODS.has(o.period as Period)) {
          action.period = o.period as Period;
        }
        if (typeof o.app === "string") {
          const clean = o.app.trim().toLowerCase();
          if (clean && clean !== "null" && clean.length <= 80) action.app = clean;
        }
        if (typeof o.provider === "string") {
          const svc = o.provider.trim().toLowerCase();
          if (ALLOWED_SERVICES.has(svc)) action.provider = svc;
        }
        if (typeof o.sent === "boolean") action.sent = o.sent;
        if (typeof o.webhook === "boolean") action.webhook = o.webhook;
        if (typeof o.outcome === "string") {
          const outVal = o.outcome.trim().toLowerCase();
          if (ALLOWED_OUTCOMES.has(outVal as "all" | "success" | "failed")) {
            action.outcome = outVal as "all" | "success" | "failed";
          }
        }
        if (typeof o.status === "string") {
          const st = o.status.trim().toLowerCase();
          if (ALLOWED_STATUSES.has(st)) action.status = st;
        }
        out.push(action);
        break;
      }
      case "OPEN_CALL_MODAL": {
        if (typeof o.trace_id === "string" && UUID_RE.test(o.trace_id.trim())) {
          out.push({ type: "OPEN_CALL_MODAL", trace_id: o.trace_id.trim() });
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
        .filter((tc): tc is Record<string, unknown> => !!tc && typeof tc === "object" && !Array.isArray(tc))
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

  return {
    thoughtSummary: typeof o.thought_summary === "string" ? o.thought_summary.trim() : "",
    toolCalls,
    uiActions: parseUiActions(o.ui_actions),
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
