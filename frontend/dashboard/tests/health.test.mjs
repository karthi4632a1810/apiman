import assert from "node:assert/strict";
import test from "node:test";
import { appendRound, checkAll, checkService, historyLimit } from "../src/health.ts";

const signal = new AbortController().signal;

test("each round uses one correlation and keeps failures independent", async (t) => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (path, init) => {
    calls.push([path, init]);
    const service = path.split("/").at(-1);
    const headers = {
      "x-correlation-id": init.headers["X-Correlation-ID"],
      "x-request-id": crypto.randomUUID(),
    };
    return service === "gateway"
      ? Response.json({ service, status: "ready", environment: "staging" }, { headers })
      : Response.json({ service, status: "not_ready" }, { status: 503, headers });
  });
  const {
    checks: [gateway, management],
  } = await checkAll(signal);
  assert.deepEqual(
    calls.map(([path]) => path),
    ["/status/gateway", "/status/management-api"],
  );
  for (const [, init] of calls) {
    assert.equal(init.credentials, "omit");
    assert.equal(init.cache, "no-store");
    assert.equal(init.redirect, "error");
  }
  assert.equal(gateway.result, "ready");
  assert.equal(gateway.environment, "staging");
  assert.equal(management.result, "not_ready");
  assert.equal(management.status, 503);
  assert.ok(gateway.correlationId && gateway.correlationId === management.correlationId);
  assert.notEqual(gateway.requestId, management.requestId);
});

test("malformed or mismatched responses cannot report readiness or reflect unsafe text", async (t) => {
  const bad = [
    Response.json({ service: "management-api", status: "ready" }),
    Response.json({ service: "gateway", status: "ready" }, { status: 503 }),
    Response.json({ service: "gateway", status: "not_ready" }),
    new Response("<html>secret</html>"),
    new Response("{secret", { headers: { "content-type": "application/json" } }),
    Response.json({ message: "secret" }, { headers: { "x-request-id": "secret" } }),
  ];
  t.mock.method(globalThis, "fetch", async () => bad.shift());
  while (bad.length) {
    const check = await checkService("gateway", undefined, signal);
    assert.equal(check.result, "invalid");
    assert.ok(!JSON.stringify(check).includes("secret"));
  }
});

test("network, proxy, timeout and cancellation have distinct behavior", async (t) => {
  const fetch = t.mock.method(globalThis, "fetch", async () => {
    throw new TypeError("network");
  });
  assert.equal((await checkService("gateway", undefined, signal)).result, "unavailable");
  fetch.mock.mockImplementation(async () => new Response(null, { status: 502 }));
  assert.equal((await checkService("gateway", undefined, signal)).status, 502);
  t.mock.method(AbortSignal, "timeout", () => AbortSignal.abort());
  fetch.mock.mockImplementation(async (_, init) => init.signal.throwIfAborted());
  assert.equal((await checkService("gateway", undefined, signal)).result, "timeout");
  await assert.rejects(checkService("gateway", undefined, AbortSignal.abort()), { name: "AbortError" });
});

test("only the newest 30 rounds survive", () => {
  let history = [];
  for (let time = 0; time <= historyLimit; time++) history = appendRound(history, { time, checks: [] });
  assert.equal(history.length, 30);
  assert.equal(history[0].time, 30);
  assert.equal(history.at(-1).time, 1);
});
