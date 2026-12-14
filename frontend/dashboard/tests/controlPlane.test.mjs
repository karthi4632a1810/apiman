import assert from "node:assert/strict";
import test from "node:test";
import {
  addMember,
  createApplication,
  issueApiKey,
  listAuditLogs,
  revokeApiKey,
  rotateApiKey,
} from "../src/controlPlane.ts";

const orgId = "11111111-1111-4111-8111-111111111111";
const appId = "22222222-2222-4222-8222-222222222222";
const envId = "33333333-3333-4333-8333-333333333333";
const keyId = "44444444-4444-4444-8444-444444444444";

const sampleKey = {
  id: keyId,
  application_id: appId,
  environment_id: envId,
  environment_name: "production",
  name: "Primary Gateway Key",
  key_prefix: "apm_prd_abc12345",
  scopes: ["proxy:wati", "chat:completions"],
  status: "active",
  rotated_from_key_id: null,
  revocation_reason: null,
  expires_at: null,
  last_used_at: null,
  created_at: "2026-12-14T10:00:00Z",
  revoked_at: null,
};

test("issueApiKey, rotateApiKey and revokeApiKey attach CSRF headers and parse one-time secrets", async (t) => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (path, init) => {
    calls.push([path, init]);
    if (path.endsWith("/keys")) {
      return Response.json({ key: sampleKey, secret: "apm_prd_abc12345_secretvalue" }, { status: 201 });
    }
    if (path.endsWith("/rotate")) {
      return Response.json(
        {
          key: { ...sampleKey, id: "55555555-5555-4555-8555-555555555555", rotated_from_key_id: keyId },
          previous_key: { ...sampleKey, status: "revoked", revocation_reason: "rotated" },
          secret: "apm_prd_def67890_newsecret",
        },
        { status: 201 },
      );
    }
    return Response.json({ ...sampleKey, status: "revoked", revocation_reason: "manual_revocation" });
  });

  const issued = await issueApiKey(
    orgId,
    appId,
    { environmentId: envId, name: "Primary Gateway Key", scopes: ["proxy:wati"] },
    "csrf-abc",
  );
  assert.equal(issued.ok, true);
  if (issued.ok) {
    assert.equal(issued.data.secret, "apm_prd_abc12345_secretvalue");
    assert.equal(issued.data.key.keyPrefix, "apm_prd_abc12345");
  }
  assert.equal(calls[0][1].credentials, "same-origin");
  assert.equal(calls[0][1].headers.get("X-CSRF-Token"), "csrf-abc");

  const rotated = await rotateApiKey(orgId, keyId, "csrf-abc");
  assert.equal(rotated.ok, true);
  if (rotated.ok) {
    assert.equal(rotated.data.previousKey.status, "revoked");
    assert.equal(rotated.data.secret, "apm_prd_def67890_newsecret");
  }

  const revoked = await revokeApiKey(orgId, keyId, "csrf-abc");
  assert.equal(revoked.ok, true);
  if (revoked.ok) {
    assert.equal(revoked.data.status, "revoked");
  }
});

test("control plane errors redact raw server messages and map conflicts", async (t) => {
  t.mock.method(globalThis, "fetch", async () =>
    Response.json(
      { error: { code: "CONFLICT", message: "raw internal constraint detail" } },
      { status: 409 },
    ),
  );

  const conflict = await createApplication(orgId, { name: "Billing", slug: "billing" }, "csrf-1");
  assert.equal(conflict.ok, false);
  if (!conflict.ok) {
    assert.equal(conflict.code, "CONFLICT");
    assert.ok(!conflict.message.includes("raw internal constraint"));
  }
});

test("addMember and listAuditLogs validate payloads and query params", async (t) => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (path, init) => {
    calls.push([path, init]);
    if (path.includes("/members")) {
      return Response.json(
        {
          user_id: "66666666-6666-4666-8666-666666666666",
          email: "dev@example.com",
          display_name: "Dev User",
          user_status: "active",
          platform_role: "user",
          role: "developer",
          role_label: "Developer",
          membership_status: "active",
          created_at: "2026-12-14T10:00:00Z",
          updated_at: "2026-12-14T10:00:00Z",
        },
        { status: 201 },
      );
    }
    return Response.json({ items: [], next_before_id: null });
  });

  const added = await addMember(
    orgId,
    { email: "dev@example.com", displayName: "Dev User", role: "developer" },
    "csrf-1",
  );
  assert.equal(added.ok, true);

  const logs = await listAuditLogs(orgId, { action: "api_key.issued", limit: 25 });
  assert.equal(logs.ok, true);
  assert.ok(calls[1][0].includes("action=api_key.issued"));
  assert.ok(calls[1][0].includes("limit=25"));
});
