import type { ControlFailure, ControlResult } from "./controlPlane";

export const providerSlugs = ["wati", "sarvam", "openrouter", "gemini", "groq"] as const;
export type ProviderSlug = (typeof providerSlugs)[number];

export const providerNames: Record<string, string> = {
  wati: "WATI",
  sarvam: "Sarvam AI",
  openrouter: "OpenRouter",
  gemini: "Google Gemini",
  groq: "Groq",
};

export type ServiceSeriesKey =
  | "wati_sent"
  | "wati_webhook"
  | "wati_events"
  | "gemini"
  | "groq"
  | "openrouter"
  | "sarvam";

export const SERVICE_SERIES_ORDER: readonly ServiceSeriesKey[] = [
  "wati_sent",
  "wati_webhook",
  "wati_events",
  "gemini",
  "groq",
  "openrouter",
  "sarvam",
];

export type ServiceLineSpec = {
  key: ServiceSeriesKey;
  providerSlug: ProviderSlug;
  label: string;
  shortLabel: string;
  cssVar: string;
  darkColor: string;
  lightColor: string;
};

export const SERVICE_LINE_META: Record<ServiceSeriesKey, ServiceLineSpec> = {
  wati_sent: {
    key: "wati_sent",
    providerSlug: "wati",
    label: "WATI · Sent",
    shortLabel: "WATI Sent",
    cssVar: "var(--svc-wati-sent)",
    darkColor: "#38bdf8",
    lightColor: "#0284c7",
  },
  wati_events: {
    key:"wati_events",providerSlug:"wati",label:"Incoming events",shortLabel:"Events",
    cssVar:"var(--svc-wati-webhook)",darkColor:"#facc15",lightColor:"#a16207",
  },
  wati_webhook: {
    key: "wati_webhook",
    providerSlug: "wati",
    label: "Webhook API calls",
    shortLabel: "Webhook API",
    cssVar: "#a78bfa",
    darkColor: "#a78bfa",
    lightColor: "#6941bd",
  },
  gemini: {
    key: "gemini",
    providerSlug: "gemini",
    label: "Google Gemini",
    shortLabel: "Gemini",
    cssVar: "var(--svc-gemini)",
    darkColor: "#818cf8",
    lightColor: "#4338ca",
  },
  groq: {
    key: "groq",
    providerSlug: "groq",
    label: "Groq",
    shortLabel: "Groq",
    cssVar: "var(--svc-groq)",
    darkColor: "#c084fc",
    lightColor: "#7e22ce",
  },
  openrouter: {
    key: "openrouter",
    providerSlug: "openrouter",
    label: "OpenRouter",
    shortLabel: "OpenRouter",
    cssVar: "var(--svc-openrouter)",
    darkColor: "#e879f9",
    lightColor: "#a21caf",
  },
  sarvam: {
    key: "sarvam",
    providerSlug: "sarvam",
    label: "Sarvam AI",
    shortLabel: "Sarvam",
    cssVar: "var(--svc-sarvam)",
    darkColor: "#fb923c",
    lightColor: "#c2410c",
  },
};

export function getServiceLineSpec(key: string): ServiceLineSpec | undefined {
  return Object.hasOwn(SERVICE_LINE_META, key)
    ? SERVICE_LINE_META[key as ServiceSeriesKey]
    : undefined;
}

export function getSeriesKeysForProvider(slug?: string): ServiceSeriesKey[] {
  if (!slug) return [...SERVICE_SERIES_ORDER];
  if (slug === "wati") return ["wati_sent", "wati_webhook", "wati_events"];
  return SERVICE_SERIES_ORDER.filter((key) => SERVICE_LINE_META[key].providerSlug === slug);
}

export function isAllowedProviderSlug(slug: string | null | undefined) {
  return !!slug && (providerSlugs as readonly string[]).includes(slug);
}

export type ProviderCatalogItem = {
  id: string;
  slug: string;
  displayName: string;
  adapterKey: string;
  category: string;
  authScheme: string;
  defaultBaseUrl: string | null;
  capabilities: Record<string, unknown>;
  status: "active" | "disabled";
};

export type ProviderConnectionSummary = {
  id: string;
  organizationId: string;
  providerId: string;
  providerSlug: string;
  providerName: string;
  adapterKey: string;
  authScheme: string;
  name: string;
  baseUrl: string | null;
  encryptionKeyVersion: string;
  credentialVersion: number;
  credentialRotatedAt: string | null;
  config: Record<string, unknown>;
  status: "active" | "disabled" | "invalid";
  lastTestedAt: string | null;
  lastTestStatus: "ok" | "failed" | null;
  lastTestHttpStatus: number | null;
  createdAt: string;
  updatedAt: string;
};

export type ConnectionTestOutcome = {
  ok: boolean;
  outcome: string;
  upstreamStatus: number | null;
  latencyMs: number;
  testedAt: string;
};

export type AppConnectionAssignment = {
  id: string;
  applicationId: string;
  providerConnectionId: string;
  providerSlug: string;
  providerName: string;
  connectionName: string;
  connectionStatus: string;
  status: "active" | "disabled";
  createdAt: string;
};

const uuidPattern =
  /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;

function readHeaderId(response: Response, headerName: string): string | undefined {
  const value = response.headers.get(headerName);
  return value && uuidPattern.test(value) ? value : undefined;
}

function asObj(raw: unknown): Record<string, unknown> | undefined {
  return raw && typeof raw === "object" && !Array.isArray(raw)
    ? (raw as Record<string, unknown>)
    : undefined;
}

function asStr(v: unknown): string | undefined {
  return typeof v === "string" ? v : undefined;
}

function asNullableStr(v: unknown): string | null | undefined {
  return v === null ? null : typeof v === "string" ? v : undefined;
}

function asNullableNum(v: unknown): number | null | undefined {
  return v === null ? null : typeof v === "number" ? v : undefined;
}

function mapErrorMessage(code: ControlFailure["code"]): string {
  switch (code) {
    case "INVALID_REQUEST":
      return "Check the provider URL, connection name, and credential fields.";
    case "UNAUTHENTICATED":
      return "Your session expired. Sign in again to continue.";
    case "INVALID_CREDENTIALS":
      return "Authentication failed.";
    case "FORBIDDEN":
      return "You do not have permission to manage provider connections.";
    case "CSRF_REJECTED":
      return "Request verification failed. Reload the page and try again.";
    case "CONFLICT":
      return "That connection or assignment conflicts with the existing record state.";
    case "NOT_FOUND":
      return "The requested provider or connection was not found.";
    case "RATE_LIMITED":
      return "Too many requests. Wait and try again.";
    case "TIMEOUT":
      return "The management API did not respond in time.";
    case "INVALID_RESPONSE":
      return "Received an unexpected response from the management API.";
    case "SERVICE_UNAVAILABLE":
      return "The management API or database is unavailable right now.";
  }
}

async function readFailure(response: Response): Promise<ControlFailure> {
  const requestId = readHeaderId(response, "x-request-id");
  let code: ControlFailure["code"] | undefined;
  if (response.headers.get("content-type")?.split(";")[0] === "application/json") {
    try {
      const payload = (await response.json()) as { error?: { code?: unknown } };
      const raw = payload?.error?.code;
      if (typeof raw === "string") {
        switch (raw) {
          case "INVALID_REQUEST":
          case "UNAUTHENTICATED":
          case "FORBIDDEN":
          case "CSRF_REJECTED":
          case "CONFLICT":
          case "NOT_FOUND":
          case "RATE_LIMITED":
          case "SERVICE_UNAVAILABLE":
            code = raw;
            break;
        }
      }
    } catch {
      return {
        ok: false,
        code: "INVALID_RESPONSE",
        message: mapErrorMessage("INVALID_RESPONSE"),
        requestId,
      };
    }
  }
  if (!code) {
    if (response.status === 401) code = "UNAUTHENTICATED";
    else if (response.status === 403) code = "FORBIDDEN";
    else if (response.status === 404) code = "NOT_FOUND";
    else if (response.status === 409) code = "CONFLICT";
    else if (response.status === 502 || response.status === 503) code = "SERVICE_UNAVAILABLE";
    else code = "INVALID_RESPONSE";
  }
  return { ok: false, code, message: mapErrorMessage(code), requestId };
}

async function requestProviderApi<T>(
  path: string,
  init: RequestInit,
  parse: (raw: unknown) => T | undefined,
  csrfToken?: string,
): Promise<ControlResult<T>> {
  const deadline = AbortSignal.timeout(10_000);
  const headers = new Headers(init.headers);
  const correlationId = globalThis.crypto?.randomUUID?.();
  if (correlationId) headers.set("X-Correlation-ID", correlationId);
  if (csrfToken) headers.set("X-CSRF-Token", csrfToken);
  if (init.body && !headers.has("Content-Type")) {
    headers.set("Content-Type", "application/json");
  }

  let response: Response;
  try {
    response = await fetch(path, {
      ...init,
      headers,
      cache: "no-store",
      credentials: "same-origin",
      redirect: "error",
      referrerPolicy: "no-referrer",
      signal: deadline,
    });
  } catch {
    const code = deadline.aborted ? "TIMEOUT" : "SERVICE_UNAVAILABLE";
    return { ok: false, code, message: mapErrorMessage(code) };
  }

  if (!response.ok) return readFailure(response);
  if (response.status === 204) {
    const parsed = parse(null);
    return parsed !== undefined
      ? { ok: true, data: parsed }
      : { ok: false, code: "INVALID_RESPONSE", message: mapErrorMessage("INVALID_RESPONSE") };
  }
  if (response.headers.get("content-type")?.split(";")[0] !== "application/json") {
    return {
      ok: false,
      code: "INVALID_RESPONSE",
      message: mapErrorMessage("INVALID_RESPONSE"),
      requestId: readHeaderId(response, "x-request-id"),
    };
  }
  try {
    const parsed = parse(await response.json());
    if (parsed === undefined) {
      return {
        ok: false,
        code: "INVALID_RESPONSE",
        message: mapErrorMessage("INVALID_RESPONSE"),
        requestId: readHeaderId(response, "x-request-id"),
      };
    }
    return { ok: true, data: parsed };
  } catch {
    return {
      ok: false,
      code: "INVALID_RESPONSE",
      message: mapErrorMessage("INVALID_RESPONSE"),
      requestId: readHeaderId(response, "x-request-id"),
    };
  }
}

function parseProvider(raw: unknown): ProviderCatalogItem | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const slug = asStr(o.slug);
  const displayName = asStr(o.display_name);
  const adapterKey = asStr(o.adapter_key);
  const category = asStr(o.category);
  const authScheme = asStr(o.auth_scheme);
  const defaultBaseUrl = asNullableStr(o.default_base_url);
  const capabilities = asObj(o.capabilities);
  const status = asStr(o.status) as ProviderCatalogItem["status"] | undefined;
  if (
    !id ||
    !slug ||
    !displayName ||
    !adapterKey ||
    !category ||
    !authScheme ||
    defaultBaseUrl === undefined ||
    !capabilities ||
    !status
  ) {
    return undefined;
  }
  return {
    id,
    slug,
    displayName,
    adapterKey,
    category,
    authScheme,
    defaultBaseUrl,
    capabilities,
    status,
  };
}

function parseConnection(raw: unknown): ProviderConnectionSummary | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const organizationId = asStr(o.organization_id);
  const providerId = asStr(o.provider_id);
  const providerSlug = asStr(o.provider_slug);
  const providerName = asStr(o.provider_name);
  const adapterKey = asStr(o.adapter_key);
  const authScheme = asStr(o.auth_scheme);
  const name = asStr(o.name);
  const baseUrl = asNullableStr(o.base_url);
  const encryptionKeyVersion = asStr(o.encryption_key_version);
  const credentialVersion = typeof o.credential_version === "number" ? o.credential_version : undefined;
  const credentialRotatedAt = asNullableStr(o.credential_rotated_at);
  const config = asObj(o.config);
  const status = asStr(o.status) as ProviderConnectionSummary["status"] | undefined;
  const lastTestedAt = asNullableStr(o.last_tested_at);
  const lastTestStatus = asNullableStr(o.last_test_status) as "ok" | "failed" | null | undefined;
  const lastTestHttpStatus = asNullableNum(o.last_test_http_status);
  const createdAt = asStr(o.created_at);
  const updatedAt = asStr(o.updated_at);
  if (
    !id ||
    !organizationId ||
    !providerId ||
    !providerSlug ||
    !providerName ||
    !adapterKey ||
    !authScheme ||
    !name ||
    baseUrl === undefined ||
    !encryptionKeyVersion ||
    credentialVersion === undefined ||
    credentialRotatedAt === undefined ||
    !config ||
    !status ||
    lastTestedAt === undefined ||
    lastTestStatus === undefined ||
    lastTestHttpStatus === undefined ||
    !createdAt ||
    !updatedAt
  ) {
    return undefined;
  }
  return {
    id,
    organizationId,
    providerId,
    providerSlug,
    providerName,
    adapterKey,
    authScheme,
    name,
    baseUrl,
    encryptionKeyVersion,
    credentialVersion,
    credentialRotatedAt,
    config,
    status,
    lastTestedAt,
    lastTestStatus,
    lastTestHttpStatus,
    createdAt,
    updatedAt,
  };
}

function parseAssignment(raw: unknown): AppConnectionAssignment | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const applicationId = asStr(o.application_id);
  const providerConnectionId = asStr(o.provider_connection_id);
  const providerSlug = asStr(o.provider_slug);
  const providerName = asStr(o.provider_name);
  const connectionName = asStr(o.connection_name);
  const connectionStatus = asStr(o.connection_status);
  const status = asStr(o.status) as AppConnectionAssignment["status"] | undefined;
  const createdAt = asStr(o.created_at);
  if (
    !id ||
    !applicationId ||
    !providerConnectionId ||
    !providerSlug ||
    !providerName ||
    !connectionName ||
    !connectionStatus ||
    !status ||
    !createdAt
  ) {
    return undefined;
  }
  return {
    id,
    applicationId,
    providerConnectionId,
    providerSlug,
    providerName,
    connectionName,
    connectionStatus,
    status,
    createdAt,
  };
}

export async function listProviders(): Promise<ControlResult<ProviderCatalogItem[]>> {
  return requestProviderApi(
    "/api/v1/providers",
    { method: "GET" },
    (raw) => {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items: ProviderCatalogItem[] = [];
      for (const item of o.items) {
        const parsed = parseProvider(item);
        if (!parsed) return undefined;
        items.push(parsed);
      }
      return items;
    },
  );
}

export async function listProviderConnections(
  organizationId: string,
  provider?: string,
): Promise<ControlResult<ProviderConnectionSummary[]>> {
  return requestProviderApi(
    `/api/v1/organizations/${organizationId}/provider-connections` + (provider ? `?provider_slug=${encodeURIComponent(provider)}&limit=100` : ""),
    { method: "GET" },
    (raw) => {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items: ProviderConnectionSummary[] = [];
      for (const item of o.items) {
        const parsed = parseConnection(item);
        if (!parsed) return undefined;
        items.push(parsed);
      }
      return items;
    },
  );
}

export async function createProviderConnection(
  organizationId: string,
  input: {
    providerSlug: string;
    name: string;
    baseUrl?: string;
    credential: string;
  },
  csrfToken: string,
): Promise<ControlResult<ProviderConnectionSummary>> {
  return requestProviderApi(
    `/api/v1/organizations/${organizationId}/provider-connections`,
    {
      method: "POST",
      body: JSON.stringify({
        provider_slug: input.providerSlug,
        name: input.name,
        ...(input.baseUrl ? { base_url: input.baseUrl } : {}),
        credential: input.credential,
      }),
    },
    parseConnection,
    csrfToken,
  );
}

export async function updateProviderConnection(
  organizationId: string,
  connectionId: string,
  patch: { status?: "active" | "disabled"; name?: string; baseUrl?: string },
  csrfToken: string,
): Promise<ControlResult<ProviderConnectionSummary>> {
  return requestProviderApi(
    `/api/v1/organizations/${organizationId}/provider-connections/${connectionId}`,
    {
      method: "PATCH",
      body: JSON.stringify({
        ...(patch.status !== undefined ? { status: patch.status } : {}),
        ...(patch.name !== undefined ? { name: patch.name } : {}),
        ...(patch.baseUrl !== undefined ? { base_url: patch.baseUrl } : {}),
      }),
    },
    parseConnection,
    csrfToken,
  );
}

export async function rotateProviderConnection(
  organizationId: string,
  connectionId: string,
  credential: string,
  csrfToken: string,
): Promise<ControlResult<ProviderConnectionSummary>> {
  return requestProviderApi(
    `/api/v1/organizations/${organizationId}/provider-connections/${connectionId}/rotate`,
    { method: "POST", body: JSON.stringify({ credential }) },
    parseConnection,
    csrfToken,
  );
}

export async function testProviderConnection(
  organizationId: string,
  connectionId: string,
  csrfToken: string,
): Promise<ControlResult<ConnectionTestOutcome>> {
  return requestProviderApi(
    `/api/v1/organizations/${organizationId}/provider-connections/${connectionId}/test`,
    { method: "POST" },
    (raw) => {
      const o = asObj(raw);
      if (!o) return undefined;
      const ok = typeof o.ok === "boolean" ? o.ok : undefined;
      const outcome = asStr(o.outcome);
      const upstreamStatus = asNullableNum(o.upstream_status);
      const latencyMs = typeof o.latency_ms === "number" ? o.latency_ms : undefined;
      const testedAt = asStr(o.tested_at);
      if (
        ok === undefined ||
        !outcome ||
        upstreamStatus === undefined ||
        latencyMs === undefined ||
        !testedAt
      ) {
        return undefined;
      }
      return { ok, outcome, upstreamStatus, latencyMs, testedAt };
    },
    csrfToken,
  );
}

export async function listAppProviderConnections(
  organizationId: string,
  applicationId: string,
): Promise<ControlResult<AppConnectionAssignment[]>> {
  return requestProviderApi(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}/provider-connections`,
    { method: "GET" },
    (raw) => {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items: AppConnectionAssignment[] = [];
      for (const item of o.items) {
        const parsed = parseAssignment(item);
        if (!parsed) return undefined;
        items.push(parsed);
      }
      return items;
    },
  );
}

export async function assignAppProviderConnection(
  organizationId: string,
  applicationId: string,
  providerConnectionId: string,
  csrfToken: string,
): Promise<ControlResult<AppConnectionAssignment>> {
  return requestProviderApi(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}/provider-connections`,
    {
      method: "POST",
      body: JSON.stringify({ provider_connection_id: providerConnectionId }),
    },
    parseAssignment,
    csrfToken,
  );
}

export async function unassignAppProviderConnection(
  organizationId: string,
  applicationId: string,
  connectionId: string,
  csrfToken: string,
): Promise<ControlResult<null>> {
  return requestProviderApi(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}/provider-connections/${connectionId}`,
    { method: "DELETE" },
    () => null,
    csrfToken,
  );
}
