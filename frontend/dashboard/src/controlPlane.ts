import type { AuthErrorCode, AuthFailure, AuthResult, OrganizationRole, PlatformRole } from "./auth";

export type OrganizationItem = {
  id: string;
  name: string;
  slug: string;
  status: "active" | "suspended";
  role: OrganizationRole | null;
  roleLabel: string | null;
  createdAt: string;
  updatedAt: string;
};

export type MemberItem = {
  userId: string;
  email: string;
  displayName: string;
  userStatus: string;
  platformRole: PlatformRole;
  role: OrganizationRole;
  roleLabel: string;
  membershipStatus: "active" | "disabled";
  createdAt: string;
  updatedAt: string;
};

export type EnvironmentSummary = {
  id: string;
  applicationId: string;
  name: "development" | "staging" | "production";
  status: "active" | "disabled";
  createdAt: string;
  updatedAt: string;
};

export type ApplicationSummary = {
  id: string;
  organizationId: string;
  name: string;
  slug: string;
  description: string | null;
  status: "active" | "suspended" | "archived";
  activeKeyCount: number;
  isBuiltin?: boolean;
  hasPassword: boolean;
  serviceCount: number;
  environments: EnvironmentSummary[];
  createdAt: string;
  updatedAt: string;
};

export type AppServiceRateLimit = {
  policyId: string;
  requestsPerSecond: number | null;
  requestsPerMinute: number | null;
  requestsPerHour: number | null;
  dailyRequestLimit: number | null;
  monthlyRequestLimit: number | null;
  status: "active" | "disabled";
};

export type ApplicationServiceItem = {
  id: string;
  applicationId: string;
  providerId: string;
  providerSlug: string;
  providerName: string;
  category: string;
  providerConnectionId: string | null;
  connectionName: string | null;
  connectionStatus: string | null;
  gatewayPathPrefix: string;
  totalCalls: number;
  successCalls: number;
  failedCalls: number;
  rateLimit: AppServiceRateLimit | null;
  createdAt: string;
};

export type OrgServiceSummary = {
  id: string;
  slug: string;
  displayName: string;
  category: string;
  defaultBaseUrl: string | null;
  status: "active" | "disabled";
  connectionName: string | null;
  connectionStatus: string | null;
  applicationCount: number;
  totalCalls: number;
  successCalls: number;
  failedCalls: number;
};

export type ServiceApplicationUsageItem = {
  id: string;
  applicationId: string;
  applicationName: string;
  applicationSlug: string;
  applicationStatus: "active" | "suspended" | "archived";
  providerId: string;
  providerSlug: string;
  providerName: string;
  providerConnectionId: string | null;
  connectionName: string | null;
  connectionStatus: string | null;
  hasPasswordKey: boolean;
  lastUsedAt: string | null;
  gatewayPathPrefix: string;
  totalCalls: number;
  successCalls: number;
  failedCalls: number;
  rateLimit: AppServiceRateLimit | null;
  createdAt: string;
};

export type UpsertRateLimitInput = {
  requestsPerSecond?: number | null;
  requestsPerMinute?: number | null;
  requestsPerHour?: number | null;
  dailyRequestLimit?: number | null;
  monthlyRequestLimit?: number | null;
};

export type ApiKeySummary = {
  id: string;
  applicationId: string;
  environmentId: string;
  environmentName: "development" | "staging" | "production";
  name: string;
  keyPrefix: string;
  scopes: string[];
  status: "active" | "revoked" | "expired";
  rotatedFromKeyId: string | null;
  revocationReason: string | null;
  expiresAt: string | null;
  lastUsedAt: string | null;
  createdAt: string;
  revokedAt: string | null;
};

export type IssuedKeyPayload = {
  key: ApiKeySummary;
  secret: string;
};

export type RotatedKeyPayload = {
  key: ApiKeySummary;
  previousKey: ApiKeySummary;
  secret: string;
};

export type AuditCategory =
  | "menu"
  | "service"
  | "application"
  | "action"
  | "presence"
  | "policy"
  | "auth";

export type AuditMenu = "overview" | "applications" | "services" | "analytics" | "docs" | "audit";

export type AuditLogItem = {
  id: number;
  organizationId: string | null;
  actorUserId: string | null;
  actorEmail: string | null;
  actorDisplayName: string | null;
  action: string;
  resourceType: string;
  resourceId: string | null;
  requestId: string | null;
  correlationId: string | null;
  category: string;
  menu: string | null;
  serviceSlug: string | null;
  applicationId: string | null;
  applicationName: string | null;
  tabState: "live" | "inactive" | null;
  durationSeconds: number | null;
  metadata: Record<string, unknown>;
  createdAt: string;
};

export type ActivePresenceItem = {
  sessionId: string;
  userId: string;
  actorEmail: string | null;
  actorDisplayName: string | null;
  currentMenu: string;
  menuEnteredAt: string;
  menuElapsedSeconds: number;
  tabState: "live" | "inactive";
  effectiveTabState: "live" | "inactive";
  stateChangedAt: string;
  stateElapsedSeconds: number;
  liveSecondsTotal: number;
  inactiveSecondsTotal: number;
  currentServiceSlug: string | null;
  currentApplicationId: string | null;
  currentApplicationName: string | null;
  lastHeartbeatAt: string;
};

export type MenuTimeSummary = {
  menu: string;
  totalSeconds: number;
  visits: number;
};

export type CategoryCountItem = {
  category: string;
  count: number;
};

export type AuditActivitySummary = {
  presence: ActivePresenceItem[];
  menuTotals: MenuTimeSummary[];
  categoryCounts: CategoryCountItem[];
};

export type AuditActivityInput = {
  eventType:
    | "menu_enter"
    | "service_open"
    | "app_open"
    | "action_click"
    | "tab_state"
    | "heartbeat"
    | "session_end";
  menu: AuditMenu;
  tabState?: "live" | "inactive";
  serviceSlug?: string;
  applicationId?: string;
  actionLabel?: string;
  detail?: Record<string, string | number | boolean | null>;
};

export type AuditLogPage = {
  items: AuditLogItem[];
  nextBeforeId: number | null;
};

export type ControlErrorCode = AuthErrorCode | "CONFLICT" | "NOT_FOUND";

export type ControlFailure = {
  ok: false;
  code: ControlErrorCode;
  message: string;
  requestId?: string;
};

export type ControlResult<T> = { ok: true; data: T } | ControlFailure;

const uuidPattern =
  /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;

function readHeaderId(response: Response, headerName: string): string | undefined {
  const value = response.headers.get(headerName);
  return value && uuidPattern.test(value) ? value : undefined;
}

function mapControlErrorMessage(code: ControlErrorCode): string {
  switch (code) {
    case "INVALID_REQUEST":
      return "Check the submitted fields and try again.";
    case "UNAUTHENTICATED":
      return "Your session expired. Sign in again to continue.";
    case "INVALID_CREDENTIALS":
      return "Authentication failed.";
    case "FORBIDDEN":
      return "You do not have permission for this action.";
    case "CSRF_REJECTED":
      return "Request verification failed. Reload the page and try again.";
    case "CONFLICT":
      return "That name or identifier already exists. Use a different name or add a suffix (e.g. -2).";
    case "NOT_FOUND":
      return "The requested resource was not found.";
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

async function readControlFailure(response: Response): Promise<ControlFailure> {
  const requestId = readHeaderId(response, "x-request-id");
  let code: ControlErrorCode | undefined;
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
        message: mapControlErrorMessage("INVALID_RESPONSE"),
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
  return {
    ok: false,
    code,
    message: mapControlErrorMessage(code),
    requestId,
  };
}

async function requestJson<T>(
  path: string,
  init: RequestInit,
  parse: (raw: unknown) => T | undefined,
  csrfToken?: string,
  externalSignal?: AbortSignal,
): Promise<ControlResult<T>> {
  const deadline = AbortSignal.timeout(8000);
  const signal = externalSignal ? AbortSignal.any([externalSignal, deadline]) : deadline;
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
      signal,
    });
  } catch (error) {
    if (externalSignal?.aborted) throw error;
    const code: ControlErrorCode = deadline.aborted ? "TIMEOUT" : "SERVICE_UNAVAILABLE";
    return { ok: false, code, message: mapControlErrorMessage(code) };
  }

  if (!response.ok) return readControlFailure(response);
  if (response.headers.get("content-type")?.split(";")[0] !== "application/json") {
    return {
      ok: false,
      code: "INVALID_RESPONSE",
      message: mapControlErrorMessage("INVALID_RESPONSE"),
      requestId: readHeaderId(response, "x-request-id"),
    };
  }
  try {
    const parsed = parse(await response.json());
    if (parsed === undefined) {
      return {
        ok: false,
        code: "INVALID_RESPONSE",
        message: mapControlErrorMessage("INVALID_RESPONSE"),
        requestId: readHeaderId(response, "x-request-id"),
      };
    }
    return { ok: true, data: parsed };
  } catch {
    return {
      ok: false,
      code: "INVALID_RESPONSE",
      message: mapControlErrorMessage("INVALID_RESPONSE"),
      requestId: readHeaderId(response, "x-request-id"),
    };
  }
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

function parseEnvironment(raw: unknown): EnvironmentSummary | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const applicationId = asStr(o.application_id);
  const name = asStr(o.name) as EnvironmentSummary["name"] | undefined;
  const status = asStr(o.status) as EnvironmentSummary["status"] | undefined;
  const createdAt = asStr(o.created_at);
  const updatedAt = asStr(o.updated_at);
  if (!id || !applicationId || !name || !status || !createdAt || !updatedAt) return undefined;
  return { id, applicationId, name, status, createdAt, updatedAt };
}

function asNullableNum(v: unknown): number | null | undefined {
  return v === null ? null : typeof v === "number" ? v : undefined;
}

function parseApplication(raw: unknown): ApplicationSummary | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const organizationId = asStr(o.organization_id);
  const name = asStr(o.name);
  const slug = asStr(o.slug);
  const description = asNullableStr(o.description);
  const status = asStr(o.status) as ApplicationSummary["status"] | undefined;
  const activeKeyCount = typeof o.active_key_count === "number" ? o.active_key_count : undefined;
  const hasPassword = typeof o.has_password === "boolean" ? o.has_password : false;
  const serviceCount = typeof o.service_count === "number" ? o.service_count : 0;
  const createdAt = asStr(o.created_at);
  const updatedAt = asStr(o.updated_at);
  if (
    !id ||
    !organizationId ||
    !name ||
    !slug ||
    description === undefined ||
    !status ||
    activeKeyCount === undefined ||
    !Array.isArray(o.environments) ||
    !createdAt ||
    !updatedAt
  ) {
    return undefined;
  }
  const environments: EnvironmentSummary[] = [];
  for (const envRaw of o.environments) {
    const env = parseEnvironment(envRaw);
    if (!env) return undefined;
    environments.push(env);
  }
  return {
    id,
    organizationId,
    name,
    slug,
    description,
    status,
    activeKeyCount,
    isBuiltin: o.is_builtin === true,
    hasPassword,
    serviceCount,
    environments,
    createdAt,
    updatedAt,
  };
}

function parseAppServiceRateLimit(raw: unknown): AppServiceRateLimit | null | undefined {
  if (raw === null || raw === undefined) return null;
  const o = asObj(raw);
  if (!o) return undefined;
  const policyId = asStr(o.policy_id);
  const requestsPerSecond = asNullableNum(o.requests_per_second);
  const requestsPerMinute = asNullableNum(o.requests_per_minute);
  const requestsPerHour = asNullableNum(o.requests_per_hour);
  const dailyRequestLimit = asNullableNum(o.daily_request_limit);
  const monthlyRequestLimit = asNullableNum(o.monthly_request_limit);
  const status = asStr(o.status) as AppServiceRateLimit["status"] | undefined;
  if (
    !policyId ||
    requestsPerSecond === undefined ||
    requestsPerMinute === undefined ||
    requestsPerHour === undefined ||
    dailyRequestLimit === undefined ||
    monthlyRequestLimit === undefined ||
    (status !== "active" && status !== "disabled")
  ) {
    return undefined;
  }
  return {
    policyId,
    requestsPerSecond,
    requestsPerMinute,
    requestsPerHour,
    dailyRequestLimit,
    monthlyRequestLimit,
    status,
  };
}

function parseApplicationService(raw: unknown): ApplicationServiceItem | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const applicationId = asStr(o.application_id);
  const providerId = asStr(o.provider_id);
  const providerSlug = asStr(o.provider_slug);
  const providerName = asStr(o.provider_name);
  const category = asStr(o.category);
  const providerConnectionId = asNullableStr(o.provider_connection_id);
  const connectionName = asNullableStr(o.connection_name);
  const connectionStatus = asNullableStr(o.connection_status);
  const gatewayPathPrefix = asStr(o.gateway_path_prefix);
  const totalCalls = typeof o.total_calls === "number" ? o.total_calls : undefined;
  const successCalls = typeof o.success_calls === "number" ? o.success_calls : undefined;
  const failedCalls = typeof o.failed_calls === "number" ? o.failed_calls : undefined;
  const rateLimit = parseAppServiceRateLimit(o.rate_limit);
  const createdAt = asStr(o.created_at);
  if (
    !id ||
    !applicationId ||
    !providerId ||
    !providerSlug ||
    !providerName ||
    !category ||
    providerConnectionId === undefined ||
    connectionName === undefined ||
    connectionStatus === undefined ||
    !gatewayPathPrefix ||
    totalCalls === undefined ||
    successCalls === undefined ||
    failedCalls === undefined ||
    rateLimit === undefined ||
    !createdAt
  ) {
    return undefined;
  }
  return {
    id,
    applicationId,
    providerId,
    providerSlug,
    providerName,
    category,
    providerConnectionId,
    connectionName,
    connectionStatus,
    gatewayPathPrefix,
    totalCalls,
    successCalls,
    failedCalls,
    rateLimit,
    createdAt,
  };
}

function parseApiKey(raw: unknown): ApiKeySummary | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const applicationId = asStr(o.application_id);
  const environmentId = asStr(o.environment_id);
  const environmentName = asStr(o.environment_name) as ApiKeySummary["environmentName"] | undefined;
  const name = asStr(o.name);
  const keyPrefix = asStr(o.key_prefix);
  const status = asStr(o.status) as ApiKeySummary["status"] | undefined;
  const rotatedFromKeyId = asNullableStr(o.rotated_from_key_id);
  const revocationReason = asNullableStr(o.revocation_reason);
  const expiresAt = asNullableStr(o.expires_at);
  const lastUsedAt = asNullableStr(o.last_used_at);
  const createdAt = asStr(o.created_at);
  const revokedAt = asNullableStr(o.revoked_at);
  if (
    !id ||
    !applicationId ||
    !environmentId ||
    !environmentName ||
    !name ||
    !keyPrefix ||
    !Array.isArray(o.scopes) ||
    !o.scopes.every((s) => typeof s === "string") ||
    !status ||
    rotatedFromKeyId === undefined ||
    revocationReason === undefined ||
    expiresAt === undefined ||
    lastUsedAt === undefined ||
    !createdAt ||
    revokedAt === undefined
  ) {
    return undefined;
  }
  return {
    id,
    applicationId,
    environmentId,
    environmentName,
    name,
    keyPrefix,
    scopes: o.scopes as string[],
    status,
    rotatedFromKeyId,
    revocationReason,
    expiresAt,
    lastUsedAt,
    createdAt,
    revokedAt,
  };
}

function parseMember(raw: unknown): MemberItem | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const userId = asStr(o.user_id);
  const email = asStr(o.email);
  const displayName = asStr(o.display_name);
  const userStatus = asStr(o.user_status);
  const platformRole = asStr(o.platform_role) as PlatformRole | undefined;
  const role = asStr(o.role) as OrganizationRole | undefined;
  const roleLabel = asStr(o.role_label);
  const membershipStatus = asStr(o.membership_status) as MemberItem["membershipStatus"] | undefined;
  const createdAt = asStr(o.created_at);
  const updatedAt = asStr(o.updated_at);
  if (
    !userId ||
    !email ||
    !displayName ||
    !userStatus ||
    !platformRole ||
    !role ||
    !roleLabel ||
    !membershipStatus ||
    !createdAt ||
    !updatedAt
  ) {
    return undefined;
  }
  return {
    userId,
    email,
    displayName,
    userStatus,
    platformRole,
    role,
    roleLabel,
    membershipStatus,
    createdAt,
    updatedAt,
  };
}

function parseOrganization(raw: unknown): OrganizationItem | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const name = asStr(o.name);
  const slug = asStr(o.slug);
  const status = asStr(o.status) as OrganizationItem["status"] | undefined;
  const role = asNullableStr(o.role) as OrganizationRole | null | undefined;
  const roleLabel = asNullableStr(o.role_label);
  const createdAt = asStr(o.created_at);
  const updatedAt = asStr(o.updated_at);
  if (
    !id ||
    !name ||
    !slug ||
    !status ||
    role === undefined ||
    roleLabel === undefined ||
    !createdAt ||
    !updatedAt
  ) {
    return undefined;
  }
  return { id, name, slug, status, role, roleLabel, createdAt, updatedAt };
}

function parseAuditLog(raw: unknown): AuditLogItem | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = typeof o.id === "number" ? o.id : undefined;
  const organizationId = asNullableStr(o.organization_id);
  const actorUserId = asNullableStr(o.actor_user_id);
  const actorEmail = asNullableStr(o.actor_email);
  const actorDisplayName = asNullableStr(o.actor_display_name);
  const action = asStr(o.action);
  const resourceType = asStr(o.resource_type);
  const resourceId = asNullableStr(o.resource_id);
  const requestId = asNullableStr(o.request_id);
  const correlationId = asNullableStr(o.correlation_id);
  const metadata = asObj(o.metadata);
  const createdAt = asStr(o.created_at);
  if (
    id === undefined ||
    organizationId === undefined ||
    actorUserId === undefined ||
    actorEmail === undefined ||
    actorDisplayName === undefined ||
    !action ||
    !resourceType ||
    resourceId === undefined ||
    requestId === undefined ||
    correlationId === undefined ||
    !metadata ||
    !createdAt
  ) {
    return undefined;
  }
  const category = asStr(o.category) ?? "action";
  const menu = o.menu === undefined ? null : asNullableStr(o.menu) ?? null;
  const serviceSlug = o.service_slug === undefined ? null : asNullableStr(o.service_slug) ?? null;
  const applicationId =
    o.application_id === undefined ? null : asNullableStr(o.application_id) ?? null;
  const applicationName =
    o.application_name === undefined ? null : asNullableStr(o.application_name) ?? null;
  const tabState =
    o.tab_state === "live" || o.tab_state === "inactive" ? o.tab_state : null;
  const durationSeconds =
    typeof o.duration_seconds === "number" ? o.duration_seconds : null;
  return {
    id,
    organizationId,
    actorUserId,
    actorEmail,
    actorDisplayName,
    action,
    resourceType,
    resourceId,
    requestId,
    correlationId,
    category,
    menu,
    serviceSlug,
    applicationId,
    applicationName,
    tabState,
    durationSeconds,
    metadata,
    createdAt,
  };
}

export async function createOrganization(
  name: string,
  slug: string,
  csrfToken: string,
): Promise<ControlResult<OrganizationItem>> {
  return requestJson(
    "/api/v1/organizations",
    { method: "POST", body: JSON.stringify({ name, slug }) },
    parseOrganization,
    csrfToken,
  );
}

export async function listMembers(organizationId: string): Promise<ControlResult<MemberItem[]>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/members`,
    { method: "GET" },
    (raw) => {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items: MemberItem[] = [];
      for (const item of o.items) {
        const parsed = parseMember(item);
        if (!parsed) return undefined;
        items.push(parsed);
      }
      return items;
    },
  );
}

export async function addMember(
  organizationId: string,
  input: { email: string; displayName: string; role: OrganizationRole; password?: string },
  csrfToken: string,
): Promise<ControlResult<MemberItem>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/members`,
    {
      method: "POST",
      body: JSON.stringify({
        email: input.email,
        display_name: input.displayName,
        role: input.role,
        ...(input.password ? { password: input.password } : {}),
      }),
    },
    parseMember,
    csrfToken,
  );
}

export async function updateMember(
  organizationId: string,
  userId: string,
  patch: { role?: OrganizationRole; status?: "active" | "disabled" },
  csrfToken: string,
): Promise<ControlResult<MemberItem>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/members/${userId}`,
    { method: "PATCH", body: JSON.stringify(patch) },
    parseMember,
    csrfToken,
  );
}

export async function listApplications(
  organizationId: string,
  options?: { trash?: boolean },
): Promise<ControlResult<ApplicationSummary[]>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications${options?.trash ? "?trash=true" : ""}`,
    { method: "GET" },
    (raw) => {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items: ApplicationSummary[] = [];
      for (const item of o.items) {
        const parsed = parseApplication(item);
        if (!parsed) return undefined;
        items.push(parsed);
      }
      return items;
    },
  );
}

export async function createApplication(
  organizationId: string,
  input: {
    name: string;
    slug?: string;
    description?: string;
    password?: string;
    serviceProviderIds?: string[];
  },
  csrfToken: string,
): Promise<ControlResult<ApplicationSummary>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications`,
    {
      method: "POST",
      body: JSON.stringify({
        name: input.name,
        ...(input.slug ? { slug: input.slug } : {}),
        ...(input.description ? { description: input.description } : {}),
        ...(input.password ? { password: input.password } : {}),
        ...(input.serviceProviderIds ? { service_provider_ids: input.serviceProviderIds } : {}),
      }),
    },
    parseApplication,
    csrfToken,
  );
}

export async function deleteApplication(
  organizationId: string,
  applicationId: string,
  csrfToken: string,
): Promise<ControlResult<{ id: string; deleted: boolean }>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}`,
    { method: "DELETE" },
    (raw) => {
      const o = asObj(raw);
      if (!o) return undefined;
      const id = asStr(o.id);
      const deleted = typeof o.deleted === "boolean" ? o.deleted : undefined;
      return id && deleted !== undefined ? { id, deleted } : undefined;
    },
    csrfToken,
  );
}

export async function restoreApplication(
  organizationId: string,
  applicationId: string,
  csrfToken: string,
): Promise<ControlResult<{ id: string; restored: boolean }>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}/restore`,
    { method: "POST" },
    (raw) => {
      const o = asObj(raw);
      if (!o) return undefined;
      const id = asStr(o.id);
      const restored = typeof o.restored === "boolean" ? o.restored : undefined;
      return id && restored !== undefined ? { id, restored } : undefined;
    },
    csrfToken,
  );
}

export async function updateApplicationPassword(
  organizationId: string,
  applicationId: string,
  password: string,
  csrfToken: string,
): Promise<ControlResult<{ applicationId: string; updated: boolean }>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}/password`,
    {
      method: "POST",
      body: JSON.stringify({ password }),
    },
    (raw) => {
      const o = asObj(raw);
      if (!o) return undefined;
      const appId = asStr(o.application_id);
      const updated = typeof o.updated === "boolean" ? o.updated : undefined;
      return appId && updated !== undefined ? { applicationId: appId, updated } : undefined;
    },
    csrfToken,
  );
}

export async function listApplicationServices(
  organizationId: string,
  applicationId: string,
): Promise<ControlResult<ApplicationServiceItem[]>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}/services`,
    { method: "GET" },
    (raw) => {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items: ApplicationServiceItem[] = [];
      for (const item of o.items) {
        const parsed = parseApplicationService(item);
        if (!parsed) return undefined;
        items.push(parsed);
      }
      return items;
    },
  );
}

export async function setApplicationServices(
  organizationId: string,
  applicationId: string,
  providerIds: string[],
  csrfToken: string,
): Promise<ControlResult<ApplicationServiceItem[]>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}/services`,
    { method: "PUT", body: JSON.stringify({ provider_ids: providerIds }) },
    (raw) => {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items: ApplicationServiceItem[] = [];
      for (const item of o.items) {
        const parsed = parseApplicationService(item);
        if (!parsed) return undefined;
        items.push(parsed);
      }
      return items;
    },
    csrfToken,
  );
}

export async function upsertAppServiceRateLimit(
  organizationId: string,
  applicationServiceId: string,
  input: UpsertRateLimitInput,
  csrfToken: string,
): Promise<ControlResult<AppServiceRateLimit>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/usage-policies/application_service/${applicationServiceId}`,
    {
      method: "PUT",
      body: JSON.stringify({
        requests_per_second: input.requestsPerSecond ?? null,
        requests_per_minute: input.requestsPerMinute ?? null,
        requests_per_hour: input.requestsPerHour ?? null,
        daily_request_limit: input.dailyRequestLimit ?? null,
        monthly_request_limit: input.monthlyRequestLimit ?? null,
      }),
    },
    (raw) => {
      const o = asObj(raw);
      if (!o) return undefined;
      return parseAppServiceRateLimit({ ...o, policy_id: o.id }) ?? undefined;
    },
    csrfToken,
  );
}

export async function deleteAppServiceRateLimit(
  organizationId: string,
  applicationServiceId: string,
  csrfToken: string,
): Promise<ControlResult<null>> {
  const deadline = AbortSignal.timeout(8000);
  const headers = new Headers();
  const correlationId = globalThis.crypto?.randomUUID?.();
  if (correlationId) headers.set("X-Correlation-ID", correlationId);
  headers.set("X-CSRF-Token", csrfToken);

  try {
    const response = await fetch(
      `/api/v1/organizations/${organizationId}/usage-policies/application_service/${applicationServiceId}`,
      {
        method: "DELETE",
        headers,
        cache: "no-store",
        credentials: "same-origin",
        redirect: "error",
        referrerPolicy: "no-referrer",
        signal: deadline,
      },
    );
    if (response.status === 204 || response.ok) {
      return { ok: true, data: null };
    }
    return readControlFailure(response);
  } catch {
    const code: ControlErrorCode = deadline.aborted ? "TIMEOUT" : "SERVICE_UNAVAILABLE";
    return { ok: false, code, message: mapControlErrorMessage(code) };
  }
}

export async function createEnvironment(
  organizationId: string,
  applicationId: string,
  name: EnvironmentSummary["name"],
  csrfToken: string,
): Promise<ControlResult<EnvironmentSummary>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}/environments`,
    { method: "POST", body: JSON.stringify({ name }) },
    parseEnvironment,
    csrfToken,
  );
}

export async function updateEnvironmentStatus(
  organizationId: string,
  applicationId: string,
  environmentId: string,
  status: "active" | "disabled",
  csrfToken: string,
): Promise<ControlResult<EnvironmentSummary>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}/environments/${environmentId}`,
    { method: "PATCH", body: JSON.stringify({ status }) },
    parseEnvironment,
    csrfToken,
  );
}

export async function listApiKeys(
  organizationId: string,
  applicationId: string,
): Promise<ControlResult<ApiKeySummary[]>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}/keys`,
    { method: "GET" },
    (raw) => {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items: ApiKeySummary[] = [];
      for (const item of o.items) {
        const parsed = parseApiKey(item);
        if (!parsed) return undefined;
        items.push(parsed);
      }
      return items;
    },
  );
}

export async function issueApiKey(
  organizationId: string,
  applicationId: string,
  input: { environmentId: string; name: string; scopes: string[]; expiresInDays?: number },
  csrfToken: string,
): Promise<ControlResult<IssuedKeyPayload>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications/${applicationId}/keys`,
    {
      method: "POST",
      body: JSON.stringify({
        environment_id: input.environmentId,
        name: input.name,
        scopes: input.scopes,
        ...(input.expiresInDays !== undefined ? { expires_in_days: input.expiresInDays } : {}),
      }),
    },
    (raw) => {
      const o = asObj(raw);
      if (!o) return undefined;
      const key = parseApiKey(o.key);
      const secret = asStr(o.secret);
      if (!key || !secret) return undefined;
      return { key, secret };
    },
    csrfToken,
  );
}

export async function rotateApiKey(
  organizationId: string,
  keyId: string,
  csrfToken: string,
): Promise<ControlResult<RotatedKeyPayload>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/keys/${keyId}/rotate`,
    { method: "POST", body: "{}" },
    (raw) => {
      const o = asObj(raw);
      if (!o) return undefined;
      const key = parseApiKey(o.key);
      const previousKey = parseApiKey(o.previous_key);
      const secret = asStr(o.secret);
      if (!key || !previousKey || !secret) return undefined;
      return { key, previousKey, secret };
    },
    csrfToken,
  );
}

export async function revokeApiKey(
  organizationId: string,
  keyId: string,
  csrfToken: string,
): Promise<ControlResult<ApiKeySummary>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/keys/${keyId}/revoke`,
    { method: "POST", body: "{}" },
    parseApiKey,
    csrfToken,
  );
}

export async function listAuditLogs(
  organizationId: string,
  filters: {
    action?: string;
    category?: string;
    menu?: string;
    serviceSlug?: string;
    applicationId?: string;
    tabState?: "live" | "inactive";
    search?: string;
    beforeId?: number;
    limit?: number;
  } = {},
): Promise<ControlResult<AuditLogPage>> {
  const params = new URLSearchParams();
  if (filters.action) params.set("action", filters.action);
  if (filters.category) params.set("category", filters.category);
  if (filters.menu) params.set("menu", filters.menu);
  if (filters.serviceSlug) params.set("service_slug", filters.serviceSlug);
  if (filters.applicationId) params.set("application_id", filters.applicationId);
  if (filters.tabState) params.set("tab_state", filters.tabState);
  if (filters.search) params.set("search", filters.search);
  if (filters.beforeId) params.set("before_id", String(filters.beforeId));
  if (filters.limit) params.set("limit", String(filters.limit));
  const qs = params.toString();
  return requestJson(
    `/api/v1/organizations/${organizationId}/audit-logs${qs ? `?${qs}` : ""}`,
    { method: "GET" },
    (raw) => {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items: AuditLogItem[] = [];
      for (const item of o.items) {
        const parsed = parseAuditLog(item);
        if (!parsed) return undefined;
        items.push(parsed);
      }
      const nextBeforeId =
        o.next_before_id === null
          ? null
          : typeof o.next_before_id === "number"
            ? o.next_before_id
            : undefined;
      if (nextBeforeId === undefined) return undefined;
      return { items, nextBeforeId };
    },
  );
}

function buildAuditActivityBody(input: AuditActivityInput): string {
  return JSON.stringify({
    event_type: input.eventType,
    menu: input.menu,
    ...(input.tabState ? { tab_state: input.tabState } : {}),
    ...(input.serviceSlug ? { service_slug: input.serviceSlug } : {}),
    ...(input.applicationId ? { application_id: input.applicationId } : {}),
    ...(input.actionLabel ? { action_label: input.actionLabel } : {}),
    ...(input.detail ? { detail: input.detail } : {}),
  });
}

export async function recordAuditActivity(
  organizationId: string,
  input: AuditActivityInput,
  csrfToken: string,
): Promise<ControlResult<{ recorded: boolean; eventsWritten: number }>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/audit-activity`,
    {
      method: "POST",
      body: buildAuditActivityBody(input),
    },
    (raw) => {
      const o = asObj(raw);
      if (!o || typeof o.recorded !== "boolean" || typeof o.events_written !== "number") {
        return undefined;
      }
      return { recorded: o.recorded, eventsWritten: o.events_written };
    },
    csrfToken,
  );
}

export function sendAuditActivityKeepalive(
  organizationId: string,
  input: AuditActivityInput,
  csrfToken: string,
): void {
  try {
    void fetch(`/api/v1/organizations/${organizationId}/audit-activity`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-CSRF-Token": csrfToken,
      },
      body: buildAuditActivityBody(input),
      credentials: "same-origin",
      keepalive: true,
    });
  } catch {
    /* ignore unload network cancellation */
  }
}

export async function getAuditActivitySummary(
  organizationId: string,
): Promise<ControlResult<AuditActivitySummary>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/audit-activity`,
    { method: "GET" },
    (raw) => {
      const o = asObj(raw);
      if (
        !o ||
        !Array.isArray(o.presence) ||
        !Array.isArray(o.menu_totals) ||
        !Array.isArray(o.category_counts)
      ) {
        return undefined;
      }
      const presence: ActivePresenceItem[] = [];
      for (const item of o.presence) {
        const p = asObj(item);
        if (!p) return undefined;
        const sessionId = asStr(p.session_id);
        const userId = asStr(p.user_id);
        const actorEmail = asNullableStr(p.actor_email);
        const actorDisplayName = asNullableStr(p.actor_display_name);
        const currentMenu = asStr(p.current_menu);
        const menuEnteredAt = asStr(p.menu_entered_at);
        const menuElapsedSeconds =
          typeof p.menu_elapsed_seconds === "number" ? p.menu_elapsed_seconds : undefined;
        const tabState = p.tab_state === "live" || p.tab_state === "inactive" ? p.tab_state : undefined;
        const effectiveTabState =
          p.effective_tab_state === "live" || p.effective_tab_state === "inactive"
            ? p.effective_tab_state
            : undefined;
        const stateChangedAt = asStr(p.state_changed_at);
        const stateElapsedSeconds =
          typeof p.state_elapsed_seconds === "number" ? p.state_elapsed_seconds : undefined;
        const liveSecondsTotal =
          typeof p.live_seconds_total === "number" ? p.live_seconds_total : undefined;
        const inactiveSecondsTotal =
          typeof p.inactive_seconds_total === "number" ? p.inactive_seconds_total : undefined;
        const currentServiceSlug = asNullableStr(p.current_service_slug);
        const currentApplicationId = asNullableStr(p.current_application_id);
        const currentApplicationName = asNullableStr(p.current_application_name);
        const lastHeartbeatAt = asStr(p.last_heartbeat_at);
        if (
          !sessionId ||
          !userId ||
          actorEmail === undefined ||
          actorDisplayName === undefined ||
          !currentMenu ||
          !menuEnteredAt ||
          menuElapsedSeconds === undefined ||
          !tabState ||
          !effectiveTabState ||
          !stateChangedAt ||
          stateElapsedSeconds === undefined ||
          liveSecondsTotal === undefined ||
          inactiveSecondsTotal === undefined ||
          currentServiceSlug === undefined ||
          currentApplicationId === undefined ||
          currentApplicationName === undefined ||
          !lastHeartbeatAt
        ) {
          return undefined;
        }
        presence.push({
          sessionId,
          userId,
          actorEmail,
          actorDisplayName,
          currentMenu,
          menuEnteredAt,
          menuElapsedSeconds,
          tabState,
          effectiveTabState,
          stateChangedAt,
          stateElapsedSeconds,
          liveSecondsTotal,
          inactiveSecondsTotal,
          currentServiceSlug,
          currentApplicationId,
          currentApplicationName,
          lastHeartbeatAt,
        });
      }
      const menuTotals: MenuTimeSummary[] = [];
      for (const item of o.menu_totals) {
        const m = asObj(item);
        if (
          !m ||
          !asStr(m.menu) ||
          typeof m.total_seconds !== "number" ||
          typeof m.visits !== "number"
        ) {
          return undefined;
        }
        menuTotals.push({
          menu: asStr(m.menu)!,
          totalSeconds: m.total_seconds,
          visits: m.visits,
        });
      }
      const categoryCounts: CategoryCountItem[] = [];
      for (const item of o.category_counts) {
        const c = asObj(item);
        if (!c || !asStr(c.category) || typeof c.count !== "number") {
          return undefined;
        }
        categoryCounts.push({
          category: asStr(c.category)!,
          count: c.count,
        });
      }
      return { presence, menuTotals, categoryCounts };
    },
  );
}

export type { AuthFailure };

function parseOrgService(raw: unknown): OrgServiceSummary | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const slug = asStr(o.slug);
  const displayName = asStr(o.display_name);
  const category = asStr(o.category);
  const defaultBaseUrl = asNullableStr(o.default_base_url);
  const status = asStr(o.status) as OrgServiceSummary["status"] | undefined;
  const connectionName = asNullableStr(o.connection_name);
  const connectionStatus = asNullableStr(o.connection_status);
  const applicationCount = typeof o.application_count === "number" ? o.application_count : undefined;
  const totalCalls = typeof o.total_calls === "number" ? o.total_calls : undefined;
  const successCalls = typeof o.success_calls === "number" ? o.success_calls : undefined;
  const failedCalls = typeof o.failed_calls === "number" ? o.failed_calls : undefined;
  if (
    !id ||
    !slug ||
    !displayName ||
    !category ||
    defaultBaseUrl === undefined ||
    (status !== "active" && status !== "disabled") ||
    connectionName === undefined ||
    connectionStatus === undefined ||
    applicationCount === undefined ||
    totalCalls === undefined ||
    successCalls === undefined ||
    failedCalls === undefined
  ) {
    return undefined;
  }
  return {
    id,
    slug,
    displayName,
    category,
    defaultBaseUrl,
    status,
    connectionName,
    connectionStatus,
    applicationCount,
    totalCalls,
    successCalls,
    failedCalls,
  };
}

function parseServiceApplicationUsage(raw: unknown): ServiceApplicationUsageItem | undefined {
  const o = asObj(raw);
  if (!o) return undefined;
  const id = asStr(o.id);
  const applicationId = asStr(o.application_id);
  const applicationName = asStr(o.application_name);
  const applicationSlug = asStr(o.application_slug);
  const applicationStatus = asStr(o.application_status) as
    | ServiceApplicationUsageItem["applicationStatus"]
    | undefined;
  const providerId = asStr(o.provider_id);
  const providerSlug = asStr(o.provider_slug);
  const providerName = asStr(o.provider_name);
  const gatewayPathPrefix = asStr(o.gateway_path_prefix);
  const totalCalls = typeof o.total_calls === "number" ? o.total_calls : undefined;
  const successCalls = typeof o.success_calls === "number" ? o.success_calls : undefined;
  const failedCalls = typeof o.failed_calls === "number" ? o.failed_calls : undefined;
  const rateLimit = parseAppServiceRateLimit(o.rate_limit);
  const createdAt = asStr(o.created_at);
  if (
    !id ||
    !applicationId ||
    !applicationName ||
    !applicationSlug ||
    !applicationStatus ||
    !providerId ||
    !providerSlug ||
    !providerName ||
    !gatewayPathPrefix ||
    totalCalls === undefined ||
    successCalls === undefined ||
    failedCalls === undefined ||
    rateLimit === undefined ||
    !createdAt
  ) {
    return undefined;
  }
  const providerConnectionId =
    o.provider_connection_id === undefined ? null : asNullableStr(o.provider_connection_id) ?? null;
  const connectionName =
    o.connection_name === undefined ? null : asNullableStr(o.connection_name) ?? null;
  const connectionStatus =
    o.connection_status === undefined ? null : asNullableStr(o.connection_status) ?? null;
  const hasPasswordKey = typeof o.has_password_key === "boolean" ? o.has_password_key : true;
  const lastUsedAt = o.last_used_at === undefined ? null : asNullableStr(o.last_used_at) ?? null;
  return {
    id,
    applicationId,
    applicationName,
    applicationSlug,
    applicationStatus,
    providerId,
    providerSlug,
    providerName,
    providerConnectionId,
    connectionName,
    connectionStatus,
    hasPasswordKey,
    lastUsedAt,
    gatewayPathPrefix,
    totalCalls,
    successCalls,
    failedCalls,
    rateLimit,
    createdAt,
  };
}

export async function listOrganizationServices(
  organizationId: string,
): Promise<ControlResult<OrgServiceSummary[]>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/services`,
    { method: "GET" },
    (raw) => {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items: OrgServiceSummary[] = [];
      for (const item of o.items) {
        const parsed = parseOrgService(item);
        if (!parsed) return undefined;
        items.push(parsed);
      }
      return items;
    },
  );
}

export async function listServiceApplications(
  organizationId: string,
  serviceId: string,
): Promise<ControlResult<ServiceApplicationUsageItem[]>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/services/${serviceId}/applications`,
    { method: "GET" },
    (raw) => {
      const o = asObj(raw);
      if (!o || !Array.isArray(o.items)) return undefined;
      const items: ServiceApplicationUsageItem[] = [];
      for (const item of o.items) {
        const parsed = parseServiceApplicationUsage(item);
        if (!parsed) return undefined;
        items.push(parsed);
      }
      return items;
    },
  );
}
