import assert from "node:assert/strict";
import test from "node:test";
import {
  assignAppProviderConnection,
  createProviderConnection,
  listProviders,
  rotateProviderConnection,
  testProviderConnection,
  unassignAppProviderConnection,
} from "../src/providers.ts";

const orgId = "11111111-1111-4111-8111-111111111111";
const appId = "22222222-2222-4222-8222-222222222222";
const connId = "33333333-3333-4333-8333-333333333333";
const providerId = "44444444-4444-4444-8444-444444444444";

const sampleConn = {
  id: connId,
  organization_id: orgId,
  provider_id: providerId,
  provider_slug: "openrouter",
  provider_name: "OpenRouter",
  adapter_key: "openrouter",
  auth_scheme: "bearer_header",
  name: "Primary OpenRouter",
  base_url: "https://openrouter.ai/api",
  encryption_key_version: "v1",
  credential_version: 1,
  credential_rotated_at: null,
  config: {},
  status: "active",
  last_tested_at: null,
  last_test_status: null,
  last_test_http_status: null,
  created_at: "2026-12-14T10:00:00Z",
  updated_at: "2026-12-14T10:00:00Z",
};

test("listProviders, createProviderConnection, rotateProviderConnection and testProviderConnection validate responses and send CSRF", async (t) => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (path, init) => {
    calls.push([path, init]);
    if (path === "/api/v1/providers") {
      return Response.json({
        items: [
          {
            id: providerId,
            slug: "openrouter",
            display_name: "OpenRouter",
            adapter_key: "openrouter",
            category: "ai",
            auth_scheme: "bearer_header",
            default_base_url: "https://openrouter.ai/api",
            capabilities: { transparent_proxy: true, unified_chat: true },
            status: "active",
          },
        ],
      });
    }
    if (path.endsWith("/rotate")) {
      return Response.json({ ...sampleConn, credential_version: 2 });
    }
    if (path.endsWith("/test")) {
      return Response.json({
        ok: true,
        outcome: "reachable_authenticated",
        upstream_status: 200,
        latency_ms: 14,
        tested_at: "2026-12-14T10:01:00Z",
      });
    }
    return Response.json(sampleConn, { status: 201 });
  });

  const catalog = await listProviders();
  assert.equal(catalog.ok, true);
  if (catalog.ok) assert.equal(catalog.data[0].slug, "openrouter");

  const created = await createProviderConnection(
    orgId,
    { providerSlug: "openrouter", name: "Primary OpenRouter", credential: "sk-secret" },
    "csrf-1",
  );
  assert.equal(created.ok, true);
  assert.equal(calls[1][1].headers.get("X-CSRF-Token"), "csrf-1");

  const rotated = await rotateProviderConnection(orgId, connId, "sk-new-secret", "csrf-1");
  assert.equal(rotated.ok, true);
  if (rotated.ok) assert.equal(rotated.data.credentialVersion, 2);

  const tested = await testProviderConnection(orgId, connId, "csrf-1");
  assert.equal(tested.ok, true);
  if (tested.ok) assert.equal(tested.data.outcome, "reachable_authenticated");
});

test("assignAppProviderConnection and unassignAppProviderConnection enforce CSRF and handle 204/errors", async (t) => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (path, init) => {
    calls.push([path, init]);
    if (init.method === "POST") {
      return Response.json(
        {
          id: "55555555-5555-4555-8555-555555555555",
          application_id: appId,
          provider_connection_id: connId,
          provider_slug: "openrouter",
          provider_name: "OpenRouter",
          connection_name: "Primary OpenRouter",
          connection_status: "active",
          status: "active",
          created_at: "2026-12-14T10:00:00Z",
        },
        { status: 201 },
      );
    }
    return new Response(null, { status: 204 });
  });

  const assigned = await assignAppProviderConnection(orgId, appId, connId, "csrf-2");
  assert.equal(assigned.ok, true);
  assert.equal(calls[0][1].headers.get("X-CSRF-Token"), "csrf-2");

  const unassigned = await unassignAppProviderConnection(orgId, appId, connId, "csrf-2");
  assert.equal(unassigned.ok, true);
  assert.equal(calls[1][1].method, "DELETE");
});
