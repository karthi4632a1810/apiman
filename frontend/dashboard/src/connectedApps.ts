export type ConnectedAppQueryResult = {
  ok: boolean;
  app?: string;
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

  const isIpReportHealth =
    /\b(ip[\s_-]*report|ipreport)\b/.test(lower) &&
    /\b(health|online|alive|ping|up|working|status)\b/.test(lower) &&
    !/\b(wati|gemini|groq|openrouter|sarvam|calls?|traffic|latency|429|502|webhook)\b/.test(lower);
  if (isIpReportHealth) {
    return { app: "ip-report", mode: "health", question: q };
  }

  const isDischargeOrPortalQuery =
    /\bdischarg(?:e|es|ed)\b/.test(lower) ||
    /\bby department\b/.test(lower) ||
    /\bwhatsapp sending working\b/.test(lower) ||
    (/\b(ip[\s_-]*report|ipreport)\b/.test(lower) &&
      /\b(portal|scheduler|how many whatsapp|delivered today|summary ready|no lab|lab ready)\b/.test(
        lower,
      ));

  if (isDischargeOrPortalQuery) {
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

export async function queryConnectedApp(
  orgId: string,
  csrf: string,
  app: string,
  mode: "health" | "assistant",
  question: string,
): Promise<ConnectedAppQueryResult> {
  const resp = await fetch(
    `/api/v1/organizations/${encodeURIComponent(orgId)}/connected-apps/${encodeURIComponent(app)}/query`,
    {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-CSRF-Token": csrf,
      },
      body: JSON.stringify({ mode, question }),
      signal: AbortSignal.timeout(25000),
    },
  );
  if (!resp.ok) {
    return { ok: false, error: `http_${resp.status}`, message: `Request failed (HTTP ${resp.status}).` };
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
      signal: AbortSignal.timeout(20000),
    },
  );
  if (!resp.ok) {
    return { ok: false, error: `http_${resp.status}` };
  }
  return (await resp.json()) as ExternalPatientReport;
}
