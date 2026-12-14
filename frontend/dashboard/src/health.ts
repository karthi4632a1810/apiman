export const services = {
  gateway: { name: "Gateway", port: 2008, scope: "HTTP, PostgreSQL and DragonflyDB" },
  "management-api": { name: "Management API", port: 3008, scope: "PostgreSQL and schema" },
} as const;
export type Service = keyof typeof services;
export const serviceKeys = Object.keys(services) as Service[];
export const historyLimit = 30;

export const labels = {
  ready: "Ready",
  not_ready: "Not ready",
  unavailable: "Unavailable",
  timeout: "Timed out",
  invalid: "Invalid response",
};
export type Result = keyof typeof labels;
export type Check = {
  service: Service;
  result: Result;
  status?: number;
  elapsed: number;
  environment?: string;
  requestId?: string;
  correlationId?: string;
};

export type Round = { time: number; checks: Check[] };

const uuid = /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;
function readId(response: Response, name: string) {
  const id = response.headers.get(name);
  return id && uuid.test(id) ? id : undefined;
}

export async function checkService(
  service: Service,
  correlationId: string | undefined,
  signal: AbortSignal,
): Promise<Check> {
  const start = performance.now();
  const deadline = AbortSignal.timeout(5000);
  const combined = AbortSignal.any([signal, deadline]);
  const elapsed = () => Math.round(performance.now() - start);
  let response: Response | undefined;
  try {
    response = await fetch(`/status/${service}`, {
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
      referrerPolicy: "no-referrer",
      signal: combined,
      headers: correlationId ? { "X-Correlation-ID": correlationId } : {},
    });
    const { status } = response;
    const meta = {
      service,
      status,
      requestId: readId(response, "x-request-id"),
      correlationId: readId(response, "x-correlation-id"),
    };
    if (status !== 200 && status !== 503) {
      return { ...meta, elapsed: elapsed(), result: "unavailable" };
    }
    if (response.headers.get("content-type")?.split(";")[0] !== "application/json") {
      return { ...meta, elapsed: elapsed(), result: "invalid" };
    }
    const body = await response.json();
    const expected = status === 200 ? "ready" : "not_ready";
    if (body?.service !== service || body.status !== expected) {
      return { ...meta, elapsed: elapsed(), result: "invalid" };
    }
    const environment =
      service === "gateway" &&
      typeof body.environment === "string" &&
      /^[a-z0-9._-]{1,64}$/i.test(body.environment)
        ? body.environment
        : undefined;
    return { ...meta, environment, elapsed: elapsed(), result: expected };
  } catch {
    // Never display an untrusted server body or a raw network exception.
    signal.throwIfAborted();
    const result = deadline.aborted ? "timeout" : response ? "invalid" : "unavailable";
    return { service, status: response?.status, elapsed: elapsed(), result };
  }
}

export async function checkAll(signal: AbortSignal): Promise<Round> {
  // randomUUID is available on localhost and in secure browser contexts.
  const correlationId = globalThis.crypto?.randomUUID?.();
  const checks = await Promise.all(
    serviceKeys.map((service) => checkService(service, correlationId, signal)),
  );
  return { time: Date.now(), checks };
}

export function appendRound(history: Round[], round: Round) {
  return [round, ...history.slice(0, historyLimit - 1)];
}
