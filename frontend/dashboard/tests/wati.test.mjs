import test from "node:test";
import assert from "node:assert/strict";
import {
  gatewayUrl,
  getEndpoints,
  getTemplates,
  integrationExample,
  saveLimit,
  sendOperation,
  variables,
} from "../src/wati.ts";

const origin = "https://example.org:2008";
const app = { slug: "hrms", gatewayPathPrefix: "/wati/hrms/api/", providerConnectionId: "conn" };
const send = { id: sendOperation, path: "/api/ext/v3/messageTemplates/send", method: "POST", query: "" };

test("catalog failures distinguish outdated deployments from missing assignments", async (t) => {
  const requestId = "abababab-1111-4111-8111-222222222222";
  let status = 404;
  const requests = t.mock.method(globalThis, "fetch", async (_url, init) => {
    if (init.method === "HEAD") {
      return new Response(null, { status });
    }
    return Response.json(
      { error: { code: "NOT_FOUND" } },
      {
        status: 404,
        headers: { "X-Request-ID": requestId },
      },
    );
  });
  for (const [response, expected] of [
    [404, /Update management-api/],
    [401, /no WATI assignment/],
    [503, /Couldn’t load/],
  ]) {
    status = response;
    const result = await getEndpoints("org", "app");
    assert.equal(result.ok, false);
    assert.match(result.message, expected);
    assert.equal(result.requestId, requestId);
    const [path, init] = requests.mock.calls.at(-1).arguments;
    assert.equal(path, "/api/v1/organizations/org/applications/app/wati/endpoints");
    assert.equal(init.method, "HEAD");
    assert.equal(init.credentials, "omit");
  }
});

test("cURL uses the application route, selected connection and approved parameter names", () => {
  const template = { name: "order_update", parameters: ["name", "reference"], status: "APPROVED" };
  const curl = integrationExample(origin, app, send, template);
  assert.ok(curl.includes("https://example.org:2008/wati/hrms/api/ext/v3/messageTemplates/send"));
  assert.ok(curl.includes("X-APIMAN-Connection-ID: conn"));
  assert.ok(curl.includes("Authorization: Bearer $APIMAN_APP_PASSWORD"));
  assert.ok(curl.includes('"template_name": "order_update"'));
  assert.ok(curl.includes('"name": "reference"'));
  assert.ok(
    !integrationExample(origin, app, send, { ...template, status: "PENDING" }).includes("order_update"),
  );
  assert.equal(
    gatewayUrl(origin, app, {
      path: "/api/v1/sendTemplateMessage",
      query: "whatsappNumber={whatsappNumber}",
    }),
    origin + "/wati/hrms/api/v1/sendTemplateMessage?whatsappNumber={whatsappNumber}",
  );
});

test("template variables are deduplicated and validated", () => {
  assert.deepEqual(variables("Hi {{first_name}}, ticket {{id}} for {{first_name}} {{bad name}}"), [
    "first_name",
    "id",
  ]);
});

test("limit writes require the exact application, operation, explicit removal and CSRF", async (t) => {
  const fetch = t.mock.method(globalThis, "fetch", async (url, init) => Response.json(JSON.parse(init.body)));
  for (const rpm of [5, null]) {
    const res = await saveLimit("org", "app", "csrf", sendOperation, rpm);
    assert.deepEqual(res, { ok: true, data: { rpm } });
    const [url, init] = fetch.mock.calls.at(-1).arguments;
    assert.equal(url, "/api/v1/organizations/org/applications/app/wati/endpoints");
    assert.equal(init.method, "PUT");
    assert.equal(init.headers["X-CSRF-Token"], "csrf");
    assert.deepEqual(JSON.parse(init.body), { operation: sendOperation, requests_per_minute: rpm });
  }
});

test("unexpected template response is rejected", async (t) => {
  t.mock.method(globalThis, "fetch", async () =>
    Response.json({ items: [{ name: "incomplete" }], has_more: false }),
  );
  const res = await getTemplates("org", "conn", 1);
  assert.equal(res.code, "INVALID_RESPONSE");
});
