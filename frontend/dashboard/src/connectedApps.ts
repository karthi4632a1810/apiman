export type ConnectedAppChatTurn = {
  role: "user" | "assistant";
  content: string;
};

export type ConnectedAppListItem = {
  slug: string;
  name: string;
  base_url?: string;
  description?: string;
  capabilities?: string[];
  sample_questions?: string[];
  credentials_configured?: boolean;
  has_health_endpoint?: boolean;
  has_assistant_endpoint?: boolean;
  has_patient_reports_endpoint?: boolean;
  patient_lookup_local_only?: boolean;
};

export async function listConnectedApps(
  orgId: string,
): Promise<ConnectedAppListItem[]> {
  try {
    const resp = await fetch(
      `/api/v1/organizations/${encodeURIComponent(orgId)}/connected-apps`,
      { method: "GET", signal: AbortSignal.timeout(10000) },
    );
    if (!resp.ok) return [];
    const data = (await resp.json()) as { apps?: unknown };
    return Array.isArray(data?.apps) ? (data.apps as ConnectedAppListItem[]) : [];
  } catch {
    return [];
  }
}

export type ConnectedAppQueryResult = {
  ok: boolean;
  app?: string;
  chatId?: string;
  knowledge_source?: string;
  knowledge_label?: string;
  reply?: string;
  message?: string;
  error?: string;
  http_status?: number;
  latency_ms?: number;
  health?: Record<string, unknown>;
  blocks?: Record<string, unknown>[];
  fallback?: boolean;
};

export type ReportFileLink = {
  available: boolean;
  name: string;
  mimeType: string;
  downloadUrl: string | null;
};

export type ExternalPatientReport = {
  ok: boolean;
  app?: string;
  patient?: {
    uhid?: string;
    ipNo?: string;
    name?: string;
    gender?: string;
    age?: string;
    admissionDate?: string;
    dischargeDate?: string;
    date?: string;
    doctor?: string;
    department?: string;
    ward?: string;
    bedNo?: string;
  } | null;
  reports?: {
    lab?: ReportFileLink | null;
    summary?: ReportFileLink | null;
    zip?: ReportFileLink | null;
  };
  downloadAllUrl?: string | null;
  error?: string;
};

export function detectConnectedAppLocalQuery(
  raw: string,
): { app: string; mode: "health" | "assistant"; question: string } | undefined {
  const q = raw.trim();
  const lower = q.toLowerCase();
  if (!q) return undefined;

  const isOpReportHealth =
    /\b(op[\s_-]*report|opreport)\b/.test(lower) &&
    /\b(health|online|alive|ping|up|working|status)\b/.test(lower) &&
    !/\b(wati|gemini|groq|openrouter|sarvam|calls?|traffic|latency|429|502|webhook)\b/.test(lower);
  if (isOpReportHealth) {
    return { app: "op-report", mode: "health", question: q };
  }

  const isIpReportHealth =
    /\b(ip[\s_-]*report|ipreport)\b/.test(lower) &&
    /\b(health|online|alive|ping|up|working|status)\b/.test(lower) &&
    !/\b(wati|gemini|groq|openrouter|sarvam|calls?|traffic|latency|429|502|webhook)\b/.test(lower);
  if (isIpReportHealth) {
    return { app: "ip-report", mode: "health", question: q };
  }

  // Keep APIMAN gateway telemetry queries routed to APIMAN itself.
  const isGatewayMetric =
    /\b(gemini|groq|openrouter|sarvam|gateway|rate limit|webhook events?|api calls?|latency|http 200|http 429|http 502|\b429\b|\b502\b)\b/.test(
      lower,
    );
  if (isGatewayMetric) return undefined;

  const isOpReportAppQuery =
    /\b(op[\s_-]*report|opreport|op[\s_-]*visits?|op[\s_-]*lab|outpatient|pending approval|lab pending|token\s*(?:no|number)|visit\s*type)\b/.test(
      lower,
    ) ||
    /\bpending\s+\d+\s*\/\s*\d+/i.test(q);
  if (isOpReportAppQuery) {
    return { app: "op-report", mode: "assistant", question: q };
  }

  const isIpReportAppQuery =
    /\bdischarg(?:e|es|ed)\b/.test(lower) ||
    /\bby department\b/.test(lower) ||
    /\bwhatsapp (?:sending working|report|monitor)\b/.test(lower) ||
    /\b(?:aosta|his|emr)\b/.test(lower) ||
    /\bno summary\b/.test(lower) ||
    /\blab (?:finder|test|tests|results?|report lookup|lookup)\b/.test(lower) ||
    /\bcompare patients?\b/.test(lower) ||
    /\bpatient (?:journey|details?|timeline)\b/.test(lower) ||
    /\bexport\s+#\d+/i.test(q) ||
    /\b(?:ip[\s_-]*report|ipreport)\b/.test(lower) &&
      /\b(portal|scheduler|how many whatsapp|delivered today|summary ready|no lab|lab ready|aosta|emr|his|help|manual|button|red|blue|export)\b/.test(
        lower,
      );

  if (isIpReportAppQuery) {
    return { app: "ip-report", mode: "assistant", question: q };
  }
  return undefined;
}

export function isSafeHttpsUrl(raw: string | null | undefined, expectedOrigin?: string): boolean {
  if (!raw) return false;
  try {
    const parsed = new URL(raw);
    if (parsed.protocol !== "https:") return false;
    if (expectedOrigin && parsed.origin !== expectedOrigin) return false;
    return true;
  } catch {
    return false;
  }
}

export function connectedAppFileUrl(
  orgId: string,
  app: string,
  upstreamPath: string,
  opts?: { download?: boolean; name?: string },
): string {
  const qs = new URLSearchParams({ path: upstreamPath });
  if (opts?.download) qs.set("download", "1");
  if (opts?.name) qs.set("name", opts.name);
  return `/api/v1/organizations/${encodeURIComponent(orgId)}/connected-apps/${encodeURIComponent(app)}/file?${qs.toString()}`;
}

export function buildExportQueryString(params: Record<string, unknown>, extra?: Record<string, string>): string {
  const qs = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v === undefined || v === null || v === "") continue;
    qs.set(k, String(v));
  }
  if (extra) {
    for (const [k, v] of Object.entries(extra)) {
      if (v) qs.set(k, v);
    }
  }
  return qs.toString();
}

export async function queryConnectedApp(
  orgId: string,
  csrf: string,
  app: string,
  mode: "health" | "assistant",
  question: string,
  extra?: {
    messages?: ConnectedAppChatTurn[];
    chatId?: string;
    context?: Record<string, unknown>;
  },
): Promise<ConnectedAppQueryResult> {
  const resp = await fetch(
    `/api/v1/organizations/${encodeURIComponent(orgId)}/connected-apps/${encodeURIComponent(app)}/query`,
    {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-CSRF-Token": csrf,
      },
      body: JSON.stringify({
        mode,
        question,
        messages: extra?.messages,
        chat_id: extra?.chatId,
        context: extra?.context,
      }),
      signal: AbortSignal.timeout(45000),
    },
  );
  if (!resp.ok) {
    return {
      ok: false,
      error: `http_${resp.status}`,
      message: `Request failed (HTTP ${resp.status}).`,
    };
  }
  return (await resp.json()) as ConnectedAppQueryResult;
}

export async function fetchConnectedAppReports(
  orgId: string,
  csrf: string,
  app: string,
  params: { uhid?: string; ipnumber?: string; lab?: boolean; summary?: boolean },
): Promise<ExternalPatientReport> {
  const resp = await fetch(
    `/api/v1/organizations/${encodeURIComponent(orgId)}/connected-apps/${encodeURIComponent(app)}/reports`,
    {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-CSRF-Token": csrf,
      },
      body: JSON.stringify({
        uhid: params.uhid,
        ipnumber: params.ipnumber,
        lab: params.lab ?? true,
        summary: params.summary ?? true,
      }),
      signal: AbortSignal.timeout(45000),
    },
  );
  if (!resp.ok) {
    return { ok: false, error: `http_${resp.status}` };
  }
  return (await resp.json()) as ExternalPatientReport;
}
