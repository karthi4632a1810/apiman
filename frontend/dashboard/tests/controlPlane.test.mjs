import assert from "node:assert/strict";
import test from "node:test";
import {
  addMember,
  createApplication,
  deleteAppServiceRateLimit,
  getAuditActivitySummary,
  issueApiKey,
  listApplicationServices,
  listApplications,
  listAuditLogs,
  listOrganizationServices,
  listServiceApplications,
  recordAuditActivity,
  revokeApiKey,
  rotateApiKey,
  setApplicationServices,
  updateApplicationPassword,
  upsertAppServiceRateLimit,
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

test("createApplication supports name+password, app services selection, and rate limit CRUD", async (t) => {
  const serviceId = "77777777-7777-4777-8777-777777777777";
  const providerId = "88888888-8888-4888-8888-888888888888";
  const policyId = "99999999-9999-4999-8999-999999999999";
  const calls = [];
  t.mock.method(globalThis, "fetch", async (path, init) => {
    calls.push([path, init]);
    if (init.method === "POST" && path.endsWith("/applications")) {
      return Response.json(
        {
          id: appId,
          organization_id: orgId,
          name: "IP Report",
          slug: "ip-report",
          description: null,
          status: "active",
          active_key_count: 1,
          has_password: true,
          service_count: 0,
          environments: [],
          created_at: "2026-12-16T10:00:00Z",
          updated_at: "2026-12-16T10:00:00Z",
        },
        { status: 201 },
      );
    }
    if (init.method === "POST" && path.endsWith("/password")) {
      return Response.json({ application_id: appId, updated: true });
    }
    if (path.includes("/services")) {
      return Response.json({
        items: [
          {
            id: serviceId,
            application_id: appId,
            provider_id: providerId,
            provider_slug: "wati",
            provider_name: "WATI",
            category: "messaging",
            provider_connection_id: null,
            connection_name: null,
            connection_status: null,
            gateway_path_prefix: "/wati/ip-report/api/",
            total_calls: 12,
            success_calls: 10,
            failed_calls: 2,
            rate_limit: {
              policy_id: policyId,
              requests_per_second: 10,
              requests_per_minute: 1000,
              requests_per_hour: 10000,
              daily_request_limit: null,
              monthly_request_limit: null,
              status: "active",
            },
            created_at: "2026-12-16T10:00:00Z",
          },
        ],
      });
    }
    if (init.method === "PUT" && path.includes("/usage-policies/application_service/")) {
      return Response.json({
        id: policyId,
        organization_id: orgId,
        scope_type: "application_service",
        scope_id: serviceId,
        requests_per_second: 10,
        requests_per_minute: 1000,
        requests_per_hour: 10000,
        daily_request_limit: null,
        monthly_request_limit: null,
        monthly_budget_microusd: null,
        estimated_request_cost_microusd: 10000,
        input_token_cost_microusd_per_1k: 1000,
        output_token_cost_microusd_per_1k: 3000,
        status: "active",
        created_at: "2026-12-16T10:00:00Z",
        updated_at: "2026-12-16T10:00:00Z",
      });
    }
    if (init.method === "DELETE") {
      return new Response(null, { status: 204 });
    }
    return new Response("not found", { status: 404 });
  });

  const created = await createApplication(
    orgId,
    { name: "IP Report", password: "secret-password" },
    "csrf-1",
  );
  assert.equal(created.ok, true);
  if (created.ok) {
    assert.equal(created.data.hasPassword, true);
    assert.equal(created.data.slug, "ip-report");
  }
  assert.equal(JSON.parse(calls[0][1].body).slug, undefined);

  const fetched = await listApplicationServices(orgId, appId);
  assert.equal(fetched.ok, true);
  if (fetched.ok) {
    assert.equal(fetched.data[0].providerName, "WATI");
    assert.equal(fetched.data[0].totalCalls, 12);
    assert.equal(fetched.data[0].rateLimit?.requestsPerMinute, 1000);
  }

  const updated = await setApplicationServices(orgId, appId, [], "csrf-1");
  assert.equal(updated.ok, true);
  assert.deepEqual(JSON.parse(calls[2][1].body), { provider_ids: [] });

  const limitRes = await upsertAppServiceRateLimit(
    orgId,
    serviceId,
    { requestsPerSecond: 10, requestsPerMinute: 1000, requestsPerHour: 10000 },
    "csrf-1",
  );
  assert.equal(limitRes.ok, true);
  if (limitRes.ok) {
    assert.equal(limitRes.data.requestsPerHour, 10000);
  }

  const delRes = await deleteAppServiceRateLimit(orgId, serviceId, "csrf-1");
  assert.equal(delRes.ok, true);

  const pwdRes = await updateApplicationPassword(orgId, appId, "new-secret-pw", "csrf-1");
  assert.equal(pwdRes.ok, true);
  assert.deepEqual(JSON.parse(calls.at(-1)[1].body), { password: "new-secret-pw" });
  assert.equal(calls.at(-1)[1].headers.get("X-CSRF-Token"), "csrf-1");
});

test("listOrganizationServices and listServiceApplications parse service summary and usage rows", async (t) => {
  const serviceId = "88888888-8888-4888-8888-888888888888";
  const rowId = "77777777-7777-4777-8777-777777777777";
  t.mock.method(globalThis, "fetch", async (path) => {
    if (path.endsWith("/services")) {
      return Response.json({
        items: [
          {
            id: serviceId,
            slug: "wati",
            display_name: "WATI",
            category: "messaging",
            default_base_url: null,
            status: "active",
            connection_name: "WATI Live",
            connection_status: "active",
            application_count: 1,
            total_calls: 12,
            success_calls: 9,
            failed_calls: 3,
          },
        ],
      });
    }
    return Response.json({
      items: [
        {
          id: rowId,
          application_id: appId,
          application_name: "Test",
          application_slug: "test",
          application_status: "active",
          provider_id: serviceId,
          provider_slug: "wati",
          provider_name: "WATI",
          gateway_path_prefix: "/wati/test/api/",
          total_calls: 12,
          success_calls: 9,
          failed_calls: 3,
          rate_limit: null,
          created_at: "2026-12-16T10:00:00Z",
        },
      ],
    });
  });

  const svcs = await listOrganizationServices(orgId);
  assert.equal(svcs.ok, true);
  if (svcs.ok) {
    assert.equal(svcs.data[0].displayName, "WATI");
    assert.equal(svcs.data[0].connectionName, "WATI Live");
    assert.equal(svcs.data[0].applicationCount, 1);
  }

  const apps = await listServiceApplications(orgId, serviceId);
  assert.equal(apps.ok, true);
  if (apps.ok) {
    assert.equal(apps.data[0].applicationName, "Test");
    assert.equal(apps.data[0].failedCalls, 3);
  }
});

test("recordAuditActivity, getAuditActivitySummary and filtered listAuditLogs validate requests", async (t) => {
  const seen = [];
  t.mock.method(globalThis, "fetch", async (url, init) => {
    seen.push({ url, method: init.method, csrf: init.headers.get("X-CSRF-Token"), body: init.body });
    if (String(url).endsWith("/audit-activity") && init.method === "POST") {
      return Response.json({ recorded: true, events_written: 1 });
    }
    if (String(url).endsWith("/audit-activity") && init.method === "GET") {
      return Response.json({
        presence: [
          {
            session_id: envId,
            user_id: keyId,
            actor_email: "super@admin.com",
            actor_display_name: "Super Admin",
            current_menu: "services",
            menu_entered_at: "2026-12-16T10:00:00Z",
            menu_elapsed_seconds: 95,
            tab_state: "live",
            effective_tab_state: "live",
            state_changed_at: "2026-12-16T09:58:00Z",
            state_elapsed_seconds: 215,
            live_seconds_total: 215,
            inactive_seconds_total: 40,
            current_service_slug: "wati",
            current_application_id: appId,
            current_application_name: "Test",
            last_heartbeat_at: "2026-12-16T10:01:30Z",
          },
        ],
        menu_totals: [{ menu: "services", total_seconds: 180, visits: 2 }],
        category_counts: [{ category: "service", count: 4 }],
      });
    }
    return Response.json({
      items: [
        {
          id: 42,
          organization_id: orgId,
          actor_user_id: keyId,
          actor_email: "super@admin.com",
          actor_display_name: "Super Admin",
          action: "ui.application_opened",
          resource_type: "application",
          resource_id: appId,
          request_id: null,
          correlation_id: null,
          category: "application",
          menu: "services",
          service_slug: "wati",
          application_id: appId,
          application_name: "Test",
          tab_state: "live",
          duration_seconds: null,
          metadata: { label: "Opened Test on WATI" },
          created_at: "2026-12-16T10:00:00Z",
        },
      ],
      next_before_id: null,
    });
  });

  const rec = await recordAuditActivity(
    orgId,
    {
      eventType: "app_open",
      menu: "services",
      tabState: "live",
      serviceSlug: "wati",
      applicationId: appId,
      actionLabel: "Opened Test",
    },
    "csrf-tok",
  );
  assert.equal(rec.ok, true);
  assert.equal(seen[0].csrf, "csrf-tok");

  const summary = await getAuditActivitySummary(orgId);
  assert.equal(summary.ok, true);
  if (summary.ok) {
    assert.equal(summary.data.presence[0].currentMenu, "services");
    assert.equal(summary.data.menuTotals[0].totalSeconds, 180);
  }

  const filtered = await listAuditLogs(orgId, {
    category: "application",
    menu: "services",
    serviceSlug: "wati",
    applicationId: appId,
    tabState: "live",
    search: "Opened",
  });
  assert.equal(filtered.ok, true);
  assert.match(seen[2].url, /category=application/);
  assert.match(seen[2].url, /menu=services/);
  assert.match(seen[2].url, /service_slug=wati/);
  assert.match(seen[2].url, /tab_state=live/);
  if (filtered.ok) {
    assert.equal(filtered.data.items[0].applicationName, "Test");
  }
});
