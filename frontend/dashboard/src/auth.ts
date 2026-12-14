export type PlatformRole = "user" | "super_admin";
export type OrganizationRole = "owner" | "admin" | "developer" | "analyst" | "viewer";

export type AuthUser = {
  id: string;
  email: string;
  displayName: string;
  platformRole: PlatformRole;
  platformPermissions: string[];
};

export type OrganizationMembership = {
  organizationId: string;
  organizationName: string;
  organizationSlug: string;
  role: OrganizationRole;
  roleLabel: string;
  permissions: string[];
};

export type AuthSession = {
  user: AuthUser;
  activeOrganizationId: string | null;
  organizations: OrganizationMembership[];
  csrfToken: string;
  idleExpiresAt: string;
  absoluteExpiresAt: string;
};

export type AuthErrorCode =
  | "UNAUTHENTICATED"
  | "INVALID_CREDENTIALS"
  | "INVALID_REQUEST"
  | "RATE_LIMITED"
  | "CSRF_REJECTED"
  | "FORBIDDEN"
  | "SERVICE_UNAVAILABLE"
  | "TIMEOUT"
  | "INVALID_RESPONSE";

export type AuthFailure = {
  ok: false;
  code: AuthErrorCode;
  message: string;
  retryAfterSecs?: number;
  requestId?: string;
};

export type AuthResult<T> = { ok: true; data: T } | AuthFailure;

const uuidPattern =
  /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;
const validPlatformRoles = new Set<PlatformRole>(["user", "super_admin"]);
const validOrgRoles = new Set<OrganizationRole>([
  "owner",
  "admin",
  "developer",
  "analyst",
  "viewer",
]);

function readUuid(value: unknown): string | undefined {
  return typeof value === "string" && uuidPattern.test(value) ? value : undefined;
}

function readHeaderId(response: Response, headerName: string): string | undefined {
  return readUuid(response.headers.get(headerName));
}

function stringList(value: unknown): string[] | undefined {
  if (!Array.isArray(value)) return undefined;
  return value.every((item) => typeof item === "string") ? value : undefined;
}

function parseSession(raw: unknown): AuthSession | undefined {
  if (!raw || typeof raw !== "object") return undefined;
  const record = raw as Record<string, unknown>;
  const userRaw = record.user as Record<string, unknown> | undefined;
  if (!userRaw || typeof userRaw !== "object") return undefined;

  const id = typeof userRaw.id === "string" ? userRaw.id : undefined;
  const email = typeof userRaw.email === "string" ? userRaw.email : undefined;
  const displayName =
    typeof userRaw.display_name === "string" ? userRaw.display_name : undefined;
  const platformRole = userRaw.platform_role as PlatformRole;
  const platformPermissions = stringList(userRaw.platform_permissions);

  if (
    !id ||
    !email ||
    !displayName ||
    !validPlatformRoles.has(platformRole) ||
    !platformPermissions
  ) {
    return undefined;
  }

  if (!Array.isArray(record.organizations)) return undefined;
  const organizations: OrganizationMembership[] = [];
  for (const item of record.organizations) {
    if (!item || typeof item !== "object") return undefined;
    const m = item as Record<string, unknown>;
    const organizationId = typeof m.organization_id === "string" ? m.organization_id : undefined;
    const organizationName =
      typeof m.organization_name === "string" ? m.organization_name : undefined;
    const organizationSlug =
      typeof m.organization_slug === "string" ? m.organization_slug : undefined;
    const role = m.role as OrganizationRole;
    const roleLabel = typeof m.role_label === "string" ? m.role_label : undefined;
    const permissions = stringList(m.permissions);
    if (
      !organizationId ||
      !organizationName ||
      !organizationSlug ||
      !validOrgRoles.has(role) ||
      !roleLabel ||
      !permissions
    ) {
      return undefined;
    }
    organizations.push({
      organizationId,
      organizationName,
      organizationSlug,
      role,
      roleLabel,
      permissions,
    });
  }

  const activeOrganizationId =
    record.active_organization_id === null
      ? null
      : typeof record.active_organization_id === "string"
        ? record.active_organization_id
        : undefined;
  const csrfToken = typeof record.csrf_token === "string" ? record.csrf_token : undefined;
  const idleExpiresAt =
    typeof record.idle_expires_at === "string" ? record.idle_expires_at : undefined;
  const absoluteExpiresAt =
    typeof record.absolute_expires_at === "string" ? record.absolute_expires_at : undefined;

  if (
    activeOrganizationId === undefined ||
    !csrfToken ||
    !idleExpiresAt ||
    !absoluteExpiresAt
  ) {
    return undefined;
  }

  return {
    user: {
      id,
      email,
      displayName,
      platformRole,
      platformPermissions,
    },
    activeOrganizationId,
    organizations,
    csrfToken,
    idleExpiresAt,
    absoluteExpiresAt,
  };
}

function mapErrorMessage(code: AuthErrorCode, retryAfterSecs?: number): string {
  switch (code) {
    case "INVALID_CREDENTIALS":
      return "Invalid email or password.";
    case "INVALID_REQUEST":
      return "Enter a valid email address and password.";
    case "RATE_LIMITED":
      return retryAfterSecs
        ? `Too many sign-in attempts. Try again in ${retryAfterSecs} seconds.`
        : "Too many sign-in attempts. Please wait and try again.";
    case "CSRF_REJECTED":
      return "Request verification failed. Reload the page and try again.";
    case "FORBIDDEN":
      return "You do not have access to that organization.";
    case "UNAUTHENTICATED":
      return "Sign in to access the APIMAN management console.";
    case "TIMEOUT":
      return "The management API did not respond in time. Try again.";
    case "INVALID_RESPONSE":
      return "Received an unexpected response from the management API.";
    case "SERVICE_UNAVAILABLE":
      return "The management API or database is unavailable right now.";
  }
}

async function readFailure(response: Response): Promise<AuthFailure> {
  const requestId = readHeaderId(response, "x-request-id");
  const retryHeader = response.headers.get("retry-after");
  const retryAfterSecs =
    retryHeader && /^\d+$/.test(retryHeader.trim())
      ? Number.parseInt(retryHeader.trim(), 10)
      : undefined;

  let code: AuthErrorCode | undefined;
  if (response.headers.get("content-type")?.split(";")[0] === "application/json") {
    try {
      const payload = (await response.json()) as { error?: { code?: unknown } };
      const rawCode = payload?.error?.code;
      if (typeof rawCode === "string") {
        switch (rawCode) {
          case "UNAUTHENTICATED":
          case "INVALID_CREDENTIALS":
          case "INVALID_REQUEST":
          case "RATE_LIMITED":
          case "CSRF_REJECTED":
          case "FORBIDDEN":
          case "SERVICE_UNAVAILABLE":
            code = rawCode;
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
    else if (response.status === 429) code = "RATE_LIMITED";
    else if (response.status === 503 || response.status === 502) code = "SERVICE_UNAVAILABLE";
    else code = "INVALID_RESPONSE";
  }

  return {
    ok: false,
    code,
    message: mapErrorMessage(code, retryAfterSecs),
    retryAfterSecs,
    requestId,
  };
}

type TransportOutcome =
  | { kind: "response"; response: Response }
  | { kind: "failure"; failure: AuthFailure };

async function requestAuth(
  path: string,
  init: RequestInit,
  externalSignal?: AbortSignal,
): Promise<TransportOutcome> {
  const deadline = AbortSignal.timeout(8000);
  const signal = externalSignal ? AbortSignal.any([externalSignal, deadline]) : deadline;
  try {
    const response = await fetch(path, {
      ...init,
      cache: "no-store",
      credentials: "same-origin",
      redirect: "error",
      referrerPolicy: "no-referrer",
      signal,
    });
    return { kind: "response", response };
  } catch (error) {
    if (externalSignal?.aborted) throw error;
    const code: AuthErrorCode = deadline.aborted ? "TIMEOUT" : "SERVICE_UNAVAILABLE";
    return { kind: "failure", failure: { ok: false, code, message: mapErrorMessage(code) } };
  }
}

async function readSessionOutcome(outcome: TransportOutcome): Promise<AuthResult<AuthSession>> {
  if (outcome.kind === "failure") return outcome.failure;
  const res = outcome.response;
  if (!res.ok) return readFailure(res);
  if (res.headers.get("content-type")?.split(";")[0] !== "application/json") {
    return {
      ok: false,
      code: "INVALID_RESPONSE",
      message: mapErrorMessage("INVALID_RESPONSE"),
      requestId: readHeaderId(res, "x-request-id"),
    };
  }
  try {
    const parsed = parseSession(await res.json());
    if (!parsed) {
      return {
        ok: false,
        code: "INVALID_RESPONSE",
        message: mapErrorMessage("INVALID_RESPONSE"),
        requestId: readHeaderId(res, "x-request-id"),
      };
    }
    return { ok: true, data: parsed };
  } catch {
    return {
      ok: false,
      code: "INVALID_RESPONSE",
      message: mapErrorMessage("INVALID_RESPONSE"),
      requestId: readHeaderId(res, "x-request-id"),
    };
  }
}

export async function fetchSession(signal?: AbortSignal): Promise<AuthResult<AuthSession>> {
  const outcome = await requestAuth("/api/v1/auth/me", { method: "GET" }, signal);
  return readSessionOutcome(outcome);
}

export async function signIn(
  email: string,
  password: string,
  signal?: AbortSignal,
): Promise<AuthResult<AuthSession>> {
  const correlationId = globalThis.crypto?.randomUUID?.();
  const headers: Record<string, string> = { "Content-Type": "application/json" };
  if (correlationId) headers["X-Correlation-ID"] = correlationId;

  const outcome = await requestAuth(
    "/api/v1/auth/login",
    {
      method: "POST",
      headers,
      body: JSON.stringify({ email, password }),
    },
    signal,
  );
  return readSessionOutcome(outcome);
}

export async function signOut(csrfToken: string, signal?: AbortSignal): Promise<AuthResult<null>> {
  const correlationId = globalThis.crypto?.randomUUID?.();
  const headers: Record<string, string> = { "X-CSRF-Token": csrfToken };
  if (correlationId) headers["X-Correlation-ID"] = correlationId;

  const outcome = await requestAuth(
    "/api/v1/auth/logout",
    { method: "POST", headers },
    signal,
  );
  if (outcome.kind === "failure") return outcome.failure;
  const res = outcome.response;
  if (res.status === 204) return { ok: true, data: null };
  return readFailure(res);
}

export async function selectOrganization(
  organizationId: string,
  csrfToken: string,
  signal?: AbortSignal,
): Promise<AuthResult<AuthSession>> {
  const correlationId = globalThis.crypto?.randomUUID?.();
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    "X-CSRF-Token": csrfToken,
  };
  if (correlationId) headers["X-Correlation-ID"] = correlationId;

  const outcome = await requestAuth(
    "/api/v1/auth/active-organization",
    {
      method: "POST",
      headers,
      body: JSON.stringify({ organization_id: organizationId }),
    },
    signal,
  );
  return readSessionOutcome(outcome);
}
