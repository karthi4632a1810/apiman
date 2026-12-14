import assert from "node:assert/strict";
import test from "node:test";
import { fetchSession, selectOrganization, signIn, signOut } from "../src/auth.ts";

const sampleSession = {
  user: {
    id: "11111111-1111-4111-8111-111111111111",
    email: "admin@example.com",
    display_name: "Initial Admin",
    platform_role: "super_admin",
    platform_permissions: ["platform:read"],
  },
  active_organization_id: "22222222-2222-4222-8222-222222222222",
  organizations: [
    {
      organization_id: "22222222-2222-4222-8222-222222222222",
      organization_name: "Primary Org",
      organization_slug: "primary-org",
      role: "owner",
      role_label: "Organization Owner",
      permissions: ["organization:read"],
    },
  ],
  csrf_token: "csrf-token-value",
  idle_expires_at: "2026-12-14T18:00:00Z",
  absolute_expires_at: "2026-12-15T10:00:00Z",
};

test("fetchSession uses same-origin credentials and parses valid sessions", async (t) => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (path, init) => {
    calls.push([path, init]);
    return Response.json(sampleSession);
  });
  const result = await fetchSession();
  assert.equal(calls[0][0], "/api/v1/auth/me");
  assert.equal(calls[0][1].credentials, "same-origin");
  assert.equal(calls[0][1].cache, "no-store");
  assert.equal(result.ok, true);
  if (result.ok) {
    assert.equal(result.data.user.email, "admin@example.com");
    assert.equal(result.data.organizations[0].roleLabel, "Organization Owner");
  }
});

test("signIn maps invalid credentials, rate limits, and outages safely", async (t) => {
  const requestId = crypto.randomUUID();
  const responses = [
    Response.json(
      { error: { code: "INVALID_CREDENTIALS", message: "secret leak" } },
      { status: 401, headers: { "x-request-id": requestId } },
    ),
    Response.json(
      { error: { code: "RATE_LIMITED", message: "wait" } },
      { status: 429, headers: { "retry-after": "42" } },
    ),
    new Response("<html>bad gateway</html>", { status: 503 }),
  ];
  t.mock.method(globalThis, "fetch", async () => responses.shift());

  const invalid = await signIn("admin@example.com", "wrong");
  assert.equal(invalid.ok, false);
  if (!invalid.ok) {
    assert.equal(invalid.code, "INVALID_CREDENTIALS");
    assert.equal(invalid.requestId, requestId);
    assert.ok(!invalid.message.includes("secret leak"));
  }

  const throttled = await signIn("admin@example.com", "wrong");
  assert.equal(throttled.ok, false);
  if (!throttled.ok) {
    assert.equal(throttled.code, "RATE_LIMITED");
    assert.equal(throttled.retryAfterSecs, 42);
    assert.ok(throttled.message.includes("42"));
  }

  const down = await signIn("admin@example.com", "wrong");
  assert.equal(down.ok, false);
  if (!down.ok) {
    assert.equal(down.code, "SERVICE_UNAVAILABLE");
  }
});

test("signOut and selectOrganization send X-CSRF-Token and reject malformed responses", async (t) => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (path, init) => {
    calls.push([path, init]);
    if (path.endsWith("/logout")) return new Response(null, { status: 204 });
    return Response.json({ unexpected: true });
  });

  const out = await signOut("csrf-123");
  assert.equal(out.ok, true);
  assert.equal(calls[0][1].headers["X-CSRF-Token"], "csrf-123");

  const switched = await selectOrganization(sampleSession.active_organization_id, "csrf-123");
  assert.equal(switched.ok, false);
  if (!switched.ok) {
    assert.equal(switched.code, "INVALID_RESPONSE");
  }
});
