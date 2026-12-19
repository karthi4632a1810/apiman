import type { ControlFailure, ControlResult } from "./controlPlane";

export type ProviderAppItem = {
  applicationId: string;
  organizationId: string;
  name: string;
  slug: string;
  status: string;
  providerSlug: string;
  providerConnectionId: string;
  connectionName: string;
  connectionStatus: string;
  gatewayPathPrefix: string;
  hasPasswordKey: boolean;
  lastUsedAt: string | null;
  totalCalls: number;
  successCalls: number;
  failedCalls: number;
  createdAt: string;
};

export type CallCounts = { totalCalls: number; successCalls: number; failedCalls: number };
export type CallBucket = CallCounts & { bucket: string };
export type Interval = "hour" | "day" | "month" | "year";
export type TimeRange = { from: string; to: string; timezone: string; interval: Interval };
export type ServiceSeriesPoint = {
  bucket: string;
  seriesKey: string;
  totalCalls: number;
  successCalls: number;
  failedCalls: number;
};

export type WatiDeliverySummary = {
  queued: number;
  sent: number;
  delivered: number;
  read: number;
  replied: number;
  failed: number;
  webhookEvents: number;
  eventStatuses: Record<string, number>;
};

export type WatiWebhookEventItem = {
  senderSlug: string | null;
  id: string;
  applicationId: string | null;
  applicationSlug: string | null;
  requestId: string | null;
  eventType: string;
  statusString: string | null;
  normalizedStatus: string | null;
  localMessageId: string | null;
  watiMessageId: string | null;
  whatsappMessageId: string | null;
  templateName: string | null;
  failedCode: string | null;
  failedDetail: string | null;
  receivedAt: string;
};

export type WatiChannelFilter = "all" | "sent" | "webhook" | "sent_webhook";

export type ApplicationTraffic = {
  applicationId: string;
  name: string;
  slug: string;
  series: CallBucket[];
  serviceSeries: ServiceSeriesPoint[];
};
export type ProviderUsage = CallCounts & { providerSlug: string; avgLatencyMs: number };
export type ApiUsage = ProviderUsage & {
  method: string;
  routePath: string;
  operationId?: string;
  operationName?: string;
};

export type AnalyticsSummary = {
  windowDays: number;
  totals: CallCounts & { successRatePct: number; avgLatencyMs: number };
  series: CallBucket[];
  serviceSeries: ServiceSeriesPoint[];
  watiDelivery: WatiDeliverySummary;
  byProvider: ProviderUsage[];
  byApplication: Array<ProviderUsage & { applicationId: string; applicationSlug: string }>;
  byTemplate: Array<ProviderUsage & { templateName: string; lastCalledAt: string }>;
  byEndpoint: ApiUsage[];
  byFailure: Array<{
    errorCode: string;
    failureReason: string;
    count: number;
    lastSeenAt: string;
  }>;
};

export type RequestLogItem = {
  canViewExchange?: boolean;
  exchange?: Record<string, unknown>;
  documentMatch?: string;
  providerConnectionId?: string;
  environmentId?: string;
  id: string;
  requestId: string;
  correlationId: string;
  applicationId: string;
  applicationSlug: string;
  providerSlug: string;
  mode: string;
  method: string;
  routePath: string;
  templateName: string | null;
  httpStatus: number;
  upstreamStatus: number | null;
  success: boolean;
  errorCode: string | null;
  failureReason: string | null;
  latencyMs: number;
  deliveryStatus: string | null;
  watiLocalMessageId: string | null;
  watiMessageId: string | null;
  whatsappMessageId: string | null;
  deliveryFailedCode: string | null;
  deliveryFailedDetail: string | null;
  lastWebhookEvent: string | null;
  webhookReceivedAt: string | null;
  createdAt: string;
};

const uuidPattern = /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;

function readHeaderId(response: Response, headerName: string): string | undefined {
  const value = response.headers.get(headerName);
  return value && uuidPattern.test(value) ? value : undefined;
}

function asObj(raw: unknown): Record<string, unknown> | undefined {
  return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, unknown>) : undefined;
}

function asStr(v: unknown): string | undefined {
  return typeof v === "string" ? v : undefined;
}

function asNullableStr(v: unknown): string | null | undefined {
  return v === null ? null : typeof v === "string" ? v : undefined;
}

function asNum(v: unknown): number | undefined {
  return typeof v === "number" && Number.isFinite(v) ? v : undefined;
}

function asNullableNum(v: unknown): number | null | undefined {
  return v === null ? null : asNum(v);
}

function asBool(v: unknown): boolean | undefined {
  return typeof v === "boolean" ? v : undefined;
}

function mapFailureCode(status: number, rawCode?: unknown): ControlFailure["code"] {
  if (typeof rawCode === "string") {
    switch (rawCode) {
      case "INVALID_REQUEST":
      case "UNAUTHENTICATED":
      case "FORBIDDEN":
      case "CSRF_REJECTED":
      case "CONFLICT":
      case "NOT_FOUND":
      case "RATE_LIMITED":
      case "SERVICE_UNAVAILABLE":
        return rawCode;
    }
  }
  if (status === 400) return "INVALID_REQUEST";
  if (status === 401) return "UNAUTHENTICATED";
  if (status === 403) return "FORBIDDEN";
  if (status === 404) return "NOT_FOUND";
  if (status === 409) return "CONFLICT";
  if (status === 429) return "RATE_LIMITED";
  if (status === 502 || status === 503) return "SERVICE_UNAVAILABLE";
  return "INVALID_RESPONSE";
}

function mapFailureMessage(code: ControlFailure["code"]): string {
  switch (code) {
    case "INVALID_REQUEST":
      return "Check the submitted fields and password requirements.";
    case "UNAUTHENTICATED":
      return "Your session expired. Sign in again to continue.";
    case "FORBIDDEN":
      return "You do not have permission for this action.";
    case "CSRF_REJECTED":
      return "Request verification failed. Reload and try again.";
    case "CONFLICT":
      return "An application with that name already exists (or multiple active connections need selection).";
    case "NOT_FOUND":
      return "No active WATI connection was found. Configure WATI under Providers first.";
    case "RATE_LIMITED":
      return "Too many requests. Wait and try again.";
    case "TIMEOUT":
      return "The management API did not respond in time.";
    case "SERVICE_UNAVAILABLE":
      return "The management API is unavailable right now.";
    default:
      return "Unexpected response from the management API.";
  }
}

async function readFailure(response: Response): Promise<ControlFailure> {
  const requestId = readHeaderId(response, "x-request-id");
  let rawCode: unknown;
  if (response.headers.get("content-type")?.split(";")[0] === "application/json") {
    try {
      const json = (await response.json()) as { error?: { code?: unknown } };
      rawCode = json?.error?.code;
    } catch {
      return {
        ok: false,
        code: "INVALID_RESPONSE",
        message: mapFailureMessage("INVALID_RESPONSE"),
        requestId,
      };
    }
  }
  const code = mapFailureCode(response.status, rawCode);
  return { ok: false, code, message: mapFailureMessage(code), requestId };
}

function parseProviderApp(raw: unknown): ProviderAppItem | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const applicationId = asStr(o.application_id);
  const organizationId = asStr(o.organization_id);
  const name = asStr(o.name);
  const slug = asStr(o.slug);
  const status = asStr(o.status);
  const providerSlug = asStr(o.provider_slug);
  const providerConnectionId = asStr(o.provider_connection_id);
  const connectionName = asStr(o.connection_name);
  const connectionStatus = asStr(o.connection_status);
  const gatewayPathPrefix = asStr(o.gateway_path_prefix);
  const hasPasswordKey = asBool(o.has_password_key);
  const lastUsedAt = asNullableStr(o.last_used_at);
  const totalCalls = asNum(o.total_calls);
  const successCalls = asNum(o.success_calls);
  const failedCalls = asNum(o.failed_calls);
  const createdAt = asStr(o.created_at);
  if (
    !applicationId ||
    !organizationId ||
    !name ||
    !slug ||
    !status ||
    !providerSlug ||
    !providerConnectionId ||
    !connectionName ||
    !connectionStatus ||
    !gatewayPathPrefix ||
    hasPasswordKey === undefined ||
    lastUsedAt === undefined ||
    totalCalls === undefined ||
    successCalls === undefined ||
    failedCalls === undefined ||
    !createdAt
  ) {
    return undefined;
  }
  return {
    applicationId,
    organizationId,
    name,
    slug,
    status,
    providerSlug,
    providerConnectionId,
    connectionName,
    connectionStatus,
    gatewayPathPrefix,
    hasPasswordKey,
    lastUsedAt,
    totalCalls,
    successCalls,
    failedCalls,
    createdAt,
  };
}

type Row = Record<string, unknown>;

function parseRows<T>(raw: unknown, parse: (r: Row) => T | undefined): T[] | undefined {
  if (!Array.isArray(raw)) return;
  const rows: T[] = [];
  for (const item of raw) {
    const row = asObj(item);
    const parsed = row && parse(row);
    if (!parsed) return;
    rows.push(parsed);
  }
  return rows;
}

function counts(row: Row): CallCounts | undefined {
  const totalCalls = asNum(row.total_calls);
  const successCalls = asNum(row.success_calls);
  const failedCalls = asNum(row.failed_calls);
  if (
    totalCalls === undefined ||
    successCalls === undefined ||
    failedCalls === undefined ||
    ![totalCalls, successCalls, failedCalls].every((n) => Number.isSafeInteger(n) && n >= 0) ||
    successCalls + failedCalls !== totalCalls
  )
    return;
  return { totalCalls, successCalls, failedCalls };
}

function parseSeries(raw: unknown) {
  return parseRows(raw, (r) => {
    const value = counts(r);
    const bucket = asStr(r.bucket);
    if (!value || !bucket || !/^\d{4}-\d{2}-\d{2}T\d{2}:00:00$/.test(bucket)) return;
    return { ...value, bucket };
  });
}

function parseServiceSeries(raw: unknown): ServiceSeriesPoint[] | undefined {
  if (raw === undefined || raw === null) return [];
  return parseRows(raw, (r) => {
    const value = counts(r);
    const bucket = asStr(r.bucket);
    const seriesKey = asStr(r.series_key);
    if (!value || !bucket || !seriesKey || !/^\d{4}-\d{2}-\d{2}T\d{2}:00:00$/.test(bucket)) return;
    return { ...value, bucket, seriesKey };
  });
}

function parseWatiDelivery(raw: unknown): WatiDeliverySummary {
  const o = asObj(raw);
  const num = (k: string) => {
    const v = asNum(o?.[k]);
    return v !== undefined && Number.isSafeInteger(v) && v >= 0 ? v : 0;
  };
  return {
    queued: num("queued"),
    sent: num("sent"),
    delivered: num("delivered"),
    read: num("read"),
    replied: num("replied"),
    failed: num("failed"),
    webhookEvents: num("webhook_events"),
    eventStatuses: Object.fromEntries(Object.entries(asObj(o?.event_statuses) ?? {}).map(([k,v])=>[k,asNum(v)??0])),
  };
}

function parseWatiWebhookEvent(raw: unknown): WatiWebhookEventItem | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const eventType = asStr(o.event_type);
  const receivedAt = asStr(o.received_at);
  if (!id || !eventType || !receivedAt) return undefined;
  return {
    id,
    applicationId: asNullableStr(o.application_id) ?? null,
    senderSlug: asNullableStr(o.sender_slug)??null,
    applicationSlug: asNullableStr(o.application_slug) ?? null,
    requestId: asNullableStr(o.request_id) ?? null,
    eventType,
    statusString: asNullableStr(o.status_string) ?? null,
    normalizedStatus: asNullableStr(o.normalized_status) ?? null,
    localMessageId: asNullableStr(o.local_message_id) ?? null,
    watiMessageId: asNullableStr(o.wati_message_id) ?? null,
    whatsappMessageId: asNullableStr(o.whatsapp_message_id) ?? null,
    templateName: asNullableStr(o.template_name) ?? null,
    failedCode: asNullableStr(o.failed_code) ?? null,
    failedDetail: asNullableStr(o.failed_detail) ?? null,
    receivedAt,
  };
}

function providerUsage(row: Row): ProviderUsage | undefined {
  const value = counts(row);
  const providerSlug = asStr(row.provider_slug);
  const avgLatencyMs = asNum(row.avg_latency_ms);
  if (value && providerSlug && avgLatencyMs !== undefined) return { ...value, providerSlug, avgLatencyMs };
}

function parseAnalyticsSummary(raw: unknown): AnalyticsSummary | undefined {
  const o = asObj(raw);
  const t = asObj(o?.totals);
  if (!o || !t) return;
  const windowDays = asNum(o.window_days);
  const total = counts(t);
  const successRatePct = asNum(t.success_rate_pct);
  const avgLatencyMs = asNum(t.avg_latency_ms);
  if (!total || windowDays === undefined || successRatePct === undefined || avgLatencyMs === undefined)
    return;

  const series = parseSeries(o.series);
  const serviceSeries = parseServiceSeries(o.service_series);
  const watiDelivery = parseWatiDelivery(o.wati_delivery);
  const byProvider = parseRows(o.by_provider, providerUsage);
  const byApplication = parseRows(o.by_application, (r) => {
    const usage = providerUsage(r);
    const applicationId = asStr(r.application_id);
    const applicationSlug = asStr(r.application_slug);
    if (usage && applicationId && applicationSlug) return { ...usage, applicationId, applicationSlug };
  });
  const byTemplate = parseRows(o.by_template, (r) => {
    const usage = providerUsage(r);
    const templateName = asStr(r.template_name);
    const lastCalledAt = asStr(r.last_called_at);
    if (usage && templateName && lastCalledAt) return { ...usage, templateName, lastCalledAt };
  });
  const byEndpoint = parseRows<ApiUsage>(o.by_endpoint, (r) => {
    const usage = providerUsage(r);
    const method = asStr(r.method);
    const routePath = asStr(r.route_path);
    if (!usage || !method || !routePath) return;
    return {
      ...usage,
      method,
      routePath,
      operationId: asStr(r.operation_id),
      operationName: asStr(r.operation_name),
    };
  });
  const byFailure = parseRows(o.by_failure, (r) => {
    const errorCode = asStr(r.error_code);
    const failureReason = asStr(r.failure_reason);
    const count = asNum(r.count);
    const lastSeenAt = asStr(r.last_seen_at);
    if (errorCode && failureReason && count !== undefined && lastSeenAt) {
      return { errorCode, failureReason, count, lastSeenAt };
    }
  });
  if (!series || !serviceSeries || !byProvider || !byApplication || !byTemplate || !byEndpoint || !byFailure) return;
  return {
    windowDays,
    totals: { ...total, successRatePct, avgLatencyMs },
    series,
    serviceSeries,
    watiDelivery,
    byProvider,
    byApplication,
    byTemplate,
    byEndpoint,
    byFailure,
  };
}

function parseRequestLog(raw: unknown): RequestLogItem | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const requestId = asStr(o.request_id);
  const correlationId = asStr(o.correlation_id);
  const applicationId = asStr(o.application_id);
  const applicationSlug = asStr(o.application_slug);
  const providerSlug = asStr(o.provider_slug);
  const mode = asStr(o.mode);
  const method = asStr(o.method);
  const routePath = asStr(o.route_path);
  const templateName = asNullableStr(o.template_name);
  const httpStatus = asNum(o.http_status);
  const upstreamStatus = asNullableNum(o.upstream_status);
  const success = asBool(o.success);
  const errorCode = asNullableStr(o.error_code);
  const failureReason = asNullableStr(o.failure_reason);
  const latencyMs = asNum(o.latency_ms);
  const createdAt = asStr(o.created_at);
  if (
    !id ||
    !requestId ||
    !correlationId ||
    !applicationId ||
    !applicationSlug ||
    !providerSlug ||
    !mode ||
    !method ||
    !routePath ||
    templateName === undefined ||
    httpStatus === undefined ||
    upstreamStatus === undefined ||
    success === undefined ||
    errorCode === undefined ||
    failureReason === undefined ||
    latencyMs === undefined ||
    !createdAt
  ) {
    return undefined;
  }
  return {
    id,
    canViewExchange: typeof o.can_view_exchange === "boolean" ? o.can_view_exchange : undefined,
    exchange: o.can_view_exchange === false ? undefined : asObj(o.exchange),
    providerConnectionId: asStr(o.provider_connection_id),
    environmentId: asStr(o.environment_id),
    requestId,
    correlationId,
    applicationId,
    applicationSlug,
    providerSlug,
    mode,
    method,
    routePath,
    templateName,
    httpStatus,
    upstreamStatus,
    success,
    errorCode,
    failureReason,
    latencyMs,
    deliveryStatus: asNullableStr(o.delivery_status) ?? null,
    watiLocalMessageId: asNullableStr(o.wati_local_message_id) ?? null,
    watiMessageId: asNullableStr(o.wati_message_id) ?? null,
    whatsappMessageId: asNullableStr(o.whatsapp_message_id) ?? null,
    deliveryFailedCode: asNullableStr(o.delivery_failed_code) ?? null,
    deliveryFailedDetail: asNullableStr(o.delivery_failed_detail) ?? null,
    lastWebhookEvent: asNullableStr(o.last_webhook_event) ?? null,
    webhookReceivedAt: asNullableStr(o.webhook_received_at) ?? null,
    createdAt,
  };
}

export async function apiRequest<T>(
  path: string,
  options: {
    method?: string;
    csrfToken?: string;
    body?: unknown;
    parser: (raw: unknown) => T | undefined;
  },
): Promise<ControlResult<T>> {
  const headers: Record<string, string> = {};
  if (options.csrfToken) headers["X-CSRF-Token"] = options.csrfToken;
  if (options.body !== undefined) headers["Content-Type"] = "application/json";

  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 8000);
  try {
    const response = await fetch(`/api/v1${path}`, {
      method: options.method ?? "GET",
      credentials: "same-origin",
      cache: "no-store",
      redirect: "error",
      headers,
      body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
      signal: controller.signal,
    });
    if (!response.ok) return await readFailure(response);
    if (response.headers.get("content-type")?.split(";")[0] !== "application/json") {
      return { ok: false, code: "INVALID_RESPONSE", message: mapFailureMessage("INVALID_RESPONSE") };
    }
    const raw = await response.json();
    const parsed = options.parser(raw);
    if (!parsed) {
      return { ok: false, code: "INVALID_RESPONSE", message: mapFailureMessage("INVALID_RESPONSE") };
    }
    return { ok: true, data: parsed };
  } catch {
    return {
      ok: false,
      code: controller.signal.aborted ? "TIMEOUT" : "SERVICE_UNAVAILABLE",
      message: mapFailureMessage(controller.signal.aborted ? "TIMEOUT" : "SERVICE_UNAVAILABLE"),
    };
  } finally {
    clearTimeout(timer);
  }
}

export function listProviderApps(
  organizationId: string,
  providerSlug = "wati",
): Promise<ControlResult<ProviderAppItem[]>> {
  const params = new URLSearchParams({ provider_slug: providerSlug });
  return apiRequest(`/organizations/${encodeURIComponent(organizationId)}/provider-apps?${params}`, {
    parser(raw) {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items = o.items.map(parseProviderApp).filter((x): x is ProviderAppItem => Boolean(x));
      return items.length === o.items.length ? items : undefined;
    },
  });
}

export function createProviderApp(
  organizationId: string,
  csrfToken: string,
  payload: {
    providerSlug: string;
    name: string;
    password: string;
    providerConnectionId?: string;
  },
): Promise<ControlResult<ProviderAppItem>> {
  return apiRequest(`/organizations/${encodeURIComponent(organizationId)}/provider-apps`, {
    method: "POST",
    csrfToken,
    body: {
      provider_slug: payload.providerSlug,
      name: payload.name,
      password: payload.password,
      ...(payload.providerConnectionId ? { provider_connection_id: payload.providerConnectionId } : {}),
    },
    parser: parseProviderApp,
  });
}

export function updateAppPassword(
  organizationId: string,
  applicationId: string,
  csrfToken: string,
  password: string,
): Promise<ControlResult<{ applicationId: string; updated: boolean }>> {
  return apiRequest(
    `/organizations/${encodeURIComponent(organizationId)}/applications/${encodeURIComponent(applicationId)}/password`,
    {
      method: "POST",
      csrfToken,
      body: { password, provider_slug: "wati" },
      parser(raw) {
        const o = asObj(raw);
        if (!o) return undefined;
        const id = asStr(o.application_id);
        const updated = asBool(o.updated);
        return id && updated !== undefined ? { applicationId: id, updated } : undefined;
      },
    },
  );
}

export type AnalyticsFilters = {
  applicationId?: string;
  providerSlug?: string;
  operation?: string;
  watiChannel?: WatiChannelFilter;
  range?: TimeRange;
};

function analyticsParams(filters: AnalyticsFilters) {
  const params = new URLSearchParams();
  if (filters.providerSlug) params.set("provider_slug", filters.providerSlug);
  if (filters.applicationId) params.set("application_id", filters.applicationId);
  if (filters.operation) params.set("operation", filters.operation);
  if (
    filters.providerSlug === "wati" &&
    !filters.operation &&
    filters.watiChannel &&
    filters.watiChannel !== "all"
  ) {
    params.set("wati_channel", filters.watiChannel);
  }
  if (filters.range) {
    params.set("from", filters.range.from);
    params.set("to", filters.range.to);
  }
  return params;
}

// Analytics reads are cached for the session so the overview popup opens with
// data that was already loaded, without a loading state on every click.
const analyticsCache = new Map<string, ControlResult<unknown>>();
const analyticsPending = new Map<string, Promise<ControlResult<unknown>>>();

export function clearAnalyticsCache() {
  analyticsCache.clear();
  analyticsPending.clear();
}

export function peekAnalyticsCache<T>(path: string): ControlResult<T> | undefined {
  return analyticsCache.get(path) as ControlResult<T> | undefined;
}

function cachedAnalyticsGet<T>(
  path: string,
  parser: (raw: unknown) => T | undefined,
): Promise<ControlResult<T>> {
  const hit = analyticsCache.get(path);
  if (hit) return Promise.resolve(hit as ControlResult<T>);
  const pending = analyticsPending.get(path);
  if (pending) return pending as Promise<ControlResult<T>>;
  const request = apiRequest(path, { parser }).then((result) => {
    if (analyticsPending.get(path) !== request) return result;
    analyticsPending.delete(path);
    if (result.ok && !path.includes("/analytics/requests?")) analyticsCache.set(path, result);
    return result;
  });
  analyticsPending.set(path, request as Promise<ControlResult<unknown>>);
  return request;
}

function summaryPath(organizationId: string, filters: AnalyticsFilters & { days?: number }) {
  const params = analyticsParams(filters);
  if (filters.range) {
    params.set("interval", filters.range.interval);
    params.set("timezone", filters.range.timezone);
  } else if (filters.days) params.set("days", String(filters.days));
  const qs = params.toString();
  return `/organizations/${encodeURIComponent(organizationId)}/analytics/summary${qs ? `?${qs}` : ""}`;
}

function requestsPath(
  organizationId: string,
  filters: AnalyticsFilters & {
    outcome?: "all" | "success" | "failed";
    beforeId?: string;
    limit?: number;
  },
) {
  const params = analyticsParams(filters);
  if (filters.outcome && filters.outcome !== "all") params.set("outcome", filters.outcome);
  if (filters.beforeId) params.set("before_id", filters.beforeId);
  if (filters.limit) params.set("limit", String(filters.limit));
  const qs = params.toString();
  return `/organizations/${encodeURIComponent(organizationId)}/analytics/requests${qs ? `?${qs}` : ""}`;
}

export function analyticsSummaryKey(
  organizationId: string,
  filters: AnalyticsFilters & { days?: number } = {},
) {
  return summaryPath(organizationId, filters);
}

export function analyticsRequestsKey(
  organizationId: string,
  filters: AnalyticsFilters & {
    outcome?: "all" | "success" | "failed";
    beforeId?: string;
    limit?: number;
  } = {},
) {
  return requestsPath(organizationId, filters);
}

export function fetchApplicationTraffic(organizationId: string, range: TimeRange) {
  const params = analyticsParams({ range });
  params.set("interval", range.interval);
  params.set("timezone", range.timezone);
  return apiRequest<ApplicationTraffic[]>(
    `/organizations/${encodeURIComponent(organizationId)}/analytics/applications?${params}`,
    {
      parser(raw) {
        return parseRows(asObj(raw)?.items, (r) => {
          const applicationId = asStr(r.application_id);
          const name = asStr(r.name);
          const slug = asStr(r.slug);
          const series = parseSeries(r.series);
          const serviceSeries = parseServiceSeries(r.service_series);
          if (applicationId && name && slug && series && serviceSeries) {
            return { applicationId, name, slug, series, serviceSeries };
          }
        });
      },
    },
  );
}

export function fetchAnalyticsSummary(
  organizationId: string,
  filters: AnalyticsFilters & { days?: number } = {},
): Promise<ControlResult<AnalyticsSummary>> {
  return cachedAnalyticsGet(summaryPath(organizationId, filters), parseAnalyticsSummary);
}

export function prefetchAnalyticsSummary(
  organizationId: string,
  filters: AnalyticsFilters & { days?: number } = {},
) {
  void fetchAnalyticsSummary(organizationId, filters);
}

export function invalidateAnalyticsSummary(
  organizationId: string,
  filters: AnalyticsFilters & { days?: number } = {},
) {
  analyticsCache.delete(summaryPath(organizationId, filters));
}

export function fetchAnalyticsRequests(
  organizationId: string,
  filters: AnalyticsFilters & {
    outcome?: "all" | "success" | "failed";
    beforeId?: string;
    limit?: number;
  } = {},
): Promise<ControlResult<RequestLogItem[]>> {
  return cachedAnalyticsGet(requestsPath(organizationId, filters), (raw) => {
    const o = asObj(raw);
    if (!o || !Array.isArray(o.items)) return undefined;
    const items = o.items.map(parseRequestLog).filter((x): x is RequestLogItem => Boolean(x));
    return items.length === o.items.length ? items : undefined;
  });
}

export function prefetchAnalyticsRequests(
  organizationId: string,
  filters: AnalyticsFilters & {
    outcome?: "all" | "success" | "failed";
    beforeId?: string;
    limit?: number;
  } = {},
) {
  void fetchAnalyticsRequests(organizationId, filters);
}

export type WatiWebhookFilters = {
  applicationId?: string;
  includeUnmatched?: boolean;
  eventType?: string;
  status?: string;
  range?: TimeRange;
  beforeId?: string;
  limit?: number;
};

export function watiWebhooksPath(organizationId: string, filters: WatiWebhookFilters = {}) {
  const params = new URLSearchParams();
  if (filters.applicationId) params.set("application_id", filters.applicationId);
  if (filters.includeUnmatched !== undefined) {
    params.set("include_unmatched", String(filters.includeUnmatched));
  }
  if (filters.eventType) params.set("event_type", filters.eventType);
  if (filters.status) params.set("status", filters.status);
  if (filters.range) {
    params.set("from", filters.range.from);
    params.set("to", filters.range.to);
  }
  if (filters.beforeId) params.set("before_id", filters.beforeId);
  if (filters.limit) params.set("limit", String(filters.limit));
  const qs = params.toString();
  return `/organizations/${encodeURIComponent(organizationId)}/analytics/wati-webhooks${qs ? `?${qs}` : ""}`;
}

export function watiWebhooksKey(organizationId: string, filters: WatiWebhookFilters = {}) {
  return watiWebhooksPath(organizationId, filters);
}

export function fetchWatiWebhookEvents(
  organizationId: string,
  filters: WatiWebhookFilters = {},
): Promise<ControlResult<WatiWebhookEventItem[]>> {
  return cachedAnalyticsGet(watiWebhooksPath(organizationId, filters), (raw) => {
    const o = asObj(raw);
    if (!o || !Array.isArray(o.items)) return undefined;
    const items = o.items
      .map(parseWatiWebhookEvent)
      .filter((x): x is WatiWebhookEventItem => Boolean(x));
    return items.length === o.items.length ? items : undefined;
  });
}
