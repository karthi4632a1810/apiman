import { apiRequest, type ProviderAppItem } from "./watiAnalytics.ts";

export type Endpoint = {
  id: string;
  name: string;
  method: string;
  path: string;
  group: string;
  query: string;
  docs: string;
  rpm: number | null;
  calls: number;
  failed: number;
};
export type Template = {
  name: string;
  status: string;
  body: string;
  language: string;
  category: string;
  parameters: string[];
};
export type Draft = Pick<Template, "name" | "category" | "language" | "body"> & {
  examples: Record<string, string>;
};
export const sendOperation = "messagetemplate_sendtemplatemessages";

function object(raw: unknown): raw is Record<string, unknown> {
  return !!raw && typeof raw === "object" && !Array.isArray(raw);
}
function strings<K extends string>(raw: unknown, keys: K[]): raw is Record<K, string> {
  return object(raw) && keys.every((k) => typeof raw[k] === "string");
}
function endpoints(org: string, app: string) {
  return `/organizations/${encodeURIComponent(org)}/applications/${encodeURIComponent(app)}/wati/endpoints`;
}
function templates(org: string, connection: string) {
  return `/organizations/${encodeURIComponent(org)}/provider-connections/${encodeURIComponent(connection)}/wati/templates`;
}
export async function getEndpoints(org: string, app: string) {
  const path = endpoints(org, app);
  const result = await apiRequest<Endpoint[]>(path, {
    parser(raw) {
      if (!object(raw) || !Array.isArray(raw.items)) return;
      const result: Endpoint[] = [];
      for (const item of raw.items) {
        if (!object(item)) return;
        const { operation, calls, failed, requests_per_minute: rpm } = item;
        if (
          !strings(operation, ["id", "name", "method", "path", "group", "query", "docs"]) ||
          !operation.path.startsWith("/api/") ||
          typeof calls !== "number" ||
          typeof failed !== "number" ||
          !(rpm === null || typeof rpm === "number")
        )
          return;
        result.push({ ...operation, calls, failed, rpm });
      }
      return result;
    },
  });
  if (result.ok || result.code !== "NOT_FOUND") return result;

  // Matched catalog routes authenticate before checking the assignment. A
  // credential-free HEAD distinguishes that 404 from an older server's fallback.
  let message = "Couldn’t load the WATI catalog. Refresh applications and try again.";
  try {
    const probe = await fetch(`/api/v1${path}`, {
      method: "HEAD",
      credentials: "omit",
      cache: "no-store",
      redirect: "error",
      signal: AbortSignal.timeout(2500),
    });
    if (probe.status === 404) {
      message = "This server lacks the WATI catalog route. Update management-api and gateway, then retry.";
    } else if (probe.status === 401) {
      message =
        "This application has no WATI assignment. Refresh applications or check its connection in Providers.";
    }
  } catch {
    // Keep the original request ID and avoid guessing the cause if the probe fails.
  }
  return { ...result, message };
}
export function saveLimit(
  org: string,
  app: string,
  csrfToken: string,
  operation: string,
  rpm: number | null,
) {
  return apiRequest(endpoints(org, app), {
    method: "PUT",
    csrfToken,
    body: { operation, requests_per_minute: rpm },
    parser: (raw) =>
      object(raw) && raw.operation === operation && raw.requests_per_minute === rpm ? { rpm } : undefined,
  });
}
export function getTemplates(org: string, connection: string, page: number) {
  return apiRequest<{ items: Template[]; more: boolean }>(templates(org, connection) + "?page=" + page, {
    parser(raw) {
      if (!object(raw) || !Array.isArray(raw.items) || typeof raw.has_more !== "boolean") return;
      const items: Template[] = [];
      for (const t of raw.items) {
        if (!object(t)) return;
        const parameters = t.parameters;
        if (
          !strings(t, ["name", "language", "body", "status", "category"]) ||
          !Array.isArray(parameters) ||
          !parameters.every((p) => typeof p === "string")
        )
          return;
        items.push({ ...t, parameters });
      }
      return { items, more: raw.has_more };
    },
  });
}
export function submitTemplate(org: string, connection: string, csrfToken: string, body: Draft) {
  return apiRequest(templates(org, connection), {
    method: "POST",
    csrfToken,
    body,
    parser: (raw) => (object(raw) && raw.submitted === true ? { submitted: true } : undefined),
  });
}
export function variables(body: string) {
  return [...new Set(Array.from(body.matchAll(/{{([a-z0-9_]{1,64})}}/g), (match) => match[1]))];
}
export function gatewayUrl(origin: string, app: ProviderAppItem, op?: Endpoint) {
  const prefix = origin + app.gatewayPathPrefix;
  return op ? prefix + op.path.slice(5) + (op.query ? "?" + op.query : "") : prefix;
}
function quote(value: string) {
  return "'" + value.replaceAll("'", "'\\''") + "'";
}
export function integrationExample(origin: string, app: ProviderAppItem, op: Endpoint, template?: Template) {
  const parts = [
    `curl --globoff -X ${op.method} ${quote(gatewayUrl(origin, app, op))}`,
    '-H "Authorization: Bearer $APIMAN_APP_PASSWORD"',
    "-H " + quote("X-APIMAN-Connection-ID: " + app.providerConnectionId),
  ];
  let body: unknown;
  if ([sendOperation, "sendtemplatemessage", "v2_sendtemplatemessage"].includes(op.id)) {
    const selected = template?.status === "APPROVED" ? template : undefined;
    const params = selected?.parameters.map((name) => ({ name, value: `<${name}>` })) ?? [];
    body = {
      template_name: selected?.name ?? "<approved_template>",
      broadcast_name: app.slug,
      ...(op.id === "v2_sendtemplatemessage" ? { channel_number: "<channel_number>" } : {}),
      ...(op.id === sendOperation
        ? { recipients: [{ target: "<country_code_and_number>", custom_params: params }] }
        : { parameters: params }),
    };
  } else if (op.id === "conversations_sendtext") {
    body = { target: "<active_conversation_target>", text: "<message>" };
  }
  if (body)
    parts.push("-H 'Content-Type: application/json'", "--data " + quote(JSON.stringify(body, null, 2)));
  return parts.join(" \\\n  ");
}
