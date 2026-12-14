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
  environments: EnvironmentSummary[];
  createdAt: string;
  updatedAt: string;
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
  metadata: Record<string, unknown>;
  createdAt: string;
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
      return "That change conflicts with the existing record state.";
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
    environments,
    createdAt,
    updatedAt,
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
): Promise<ControlResult<ApplicationSummary[]>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications`,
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
  input: { name: string; slug: string; description?: string },
  csrfToken: string,
): Promise<ControlResult<ApplicationSummary>> {
  return requestJson(
    `/api/v1/organizations/${organizationId}/applications`,
    {
      method: "POST",
      body: JSON.stringify({
        name: input.name,
        slug: input.slug,
        ...(input.description ? { description: input.description } : {}),
      }),
    },
    parseApplication,
    csrfToken,
  );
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
  filters: { action?: string; beforeId?: number; limit?: number } = {},
): Promise<ControlResult<AuditLogPage>> {
  const params = new URLSearchParams();
  if (filters.action) params.set("action", filters.action);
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

export type { AuthFailure };
