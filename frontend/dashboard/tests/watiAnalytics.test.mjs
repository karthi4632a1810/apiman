import test from "node:test";
import assert from "node:assert/strict";
import {
  clearAnalyticsCache,
  createProviderApp,
  fetchAnalyticsRequests,
  fetchApplicationTraffic,
  fetchAnalyticsSummary,
  fetchWatiWebhookEvents,
  listProviderApps,
  updateAppPassword,
} from "../src/watiAnalytics.ts";

function jsonResponse(payload, status = 200, requestId = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa") {
  return new Response(JSON.stringify(payload), {
    status,
    headers: {
      "Content-Type": "application/json",
      "X-Request-ID": requestId,
    },
  });
}

test("listProviderApps, createProviderApp and updateAppPassword send CSRF and parse payloads", async () => {
  const originalFetch = globalThis.fetch;
  const calls = [];
  globalThis.fetch = async (url, init) => {
    calls.push({ url, init });
    if (String(url).includes("/password")) {
      return jsonResponse({ application_id: "app-1", updated: true });
    }
    if (init?.method === "POST") {
      return jsonResponse(
        {
          application_id: "app-1",
          organization_id: "org-1",
          name: "ipreport",
          slug: "ipreport",
          status: "active",
          provider_slug: "wati",
          provider_connection_id: "conn-1",
          connection_name: "WATI Live",
          connection_status: "active",
          gateway_path_prefix: "/wati/ipreport/api/",
          has_password_key: true,
          last_used_at: null,
          total_calls: 0,
          success_calls: 0,
          failed_calls: 0,
          created_at: "2026-12-14T10:00:00Z",
        },
        201,
      );
    }
    return jsonResponse({
      items: [
        {
          application_id: "app-1",
          organization_id: "org-1",
          name: "ipreport",
          slug: "ipreport",
          status: "active",
          provider_slug: "wati",
          provider_connection_id: "conn-1",
          connection_name: "WATI Live",
          connection_status: "active",
          gateway_path_prefix: "/wati/ipreport/api/",
          has_password_key: true,
          last_used_at: null,
          total_calls: 3,
          success_calls: 2,
          failed_calls: 1,
          created_at: "2026-12-14T10:00:00Z",
        },
      ],
    });
  };
  try {
    const created = await createProviderApp("org-1", "csrf-tok", {
      providerSlug: "wati",
      name: "ipreport",
      password: "ipreport-pass-123",
    });
    assert.equal(created.ok, true);
    assert.equal(created.data.gatewayPathPrefix, "/wati/ipreport/api/");
    assert.equal(calls[0].init.headers["X-CSRF-Token"], "csrf-tok");

    const listed = await listProviderApps("org-1", "wati");
    assert.equal(listed.ok, true);
    assert.equal(listed.data.length, 1);
    assert.equal(listed.data[0].failedCalls, 1);

    const rot = await updateAppPassword("org-1", "app-1", "csrf-tok", "new-pass-456");
    assert.equal(rot.ok, true);
    assert.equal(rot.data.updated, true);
    assert.equal(calls[2].init.headers["X-CSRF-Token"], "csrf-tok");
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("fetchAnalyticsSummary and fetchAnalyticsRequests parse breakdowns and failure logs", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async (url) => {
    if (String(url).includes("/analytics/summary")) {
      return jsonResponse({
        window_days: 30,
        totals: {
          total_calls: 4,
          success_calls: 3,
          failed_calls: 1,
          success_rate_pct: 75,
          avg_latency_ms: 42.5,
        },
        series: [{ bucket: "2026-12-14T00:00:00", total_calls: 4, success_calls: 3, failed_calls: 1 }],
        by_provider: [
          {
            provider_slug: "wati",
            total_calls: 4,
            success_calls: 3,
            failed_calls: 1,
            avg_latency_ms: 42.5,
          },
        ],
        by_application: [
          {
            application_id: "app-1",
            application_slug: "ipreport",
            provider_slug: "wati",
            total_calls: 4,
            success_calls: 3,
            failed_calls: 1,
            avg_latency_ms: 42.5,
          },
        ],
        by_template: [
          {
            template_name: "ip_alert_v1",
            provider_slug: "wati",
            total_calls: 4,
            success_calls: 3,
            failed_calls: 1,
            avg_latency_ms: 42.5,
            last_called_at: "2026-12-14T10:05:00Z",
          },
        ],
        by_endpoint: [
          {
            method: "POST",
            operation_id: "sendtemplatemessage",
            operation_name: "Send template message (v1)",
            route_path: "/api/v1/sendTemplateMessage",
            provider_slug: "wati",
            total_calls: 4,
            success_calls: 3,
            failed_calls: 1,
            avg_latency_ms: 42.5,
          },
        ],
        by_failure: [
          {
            error_code: "WATI_RESULT_FALSE",
            failure_reason: "Template paused",
            count: 1,
            last_seen_at: "2026-12-14T10:05:00Z",
          },
        ],
      });
    }
    return jsonResponse({
      items: [
        {
          id: "log-1",
          request_id: "req-1",
          can_view_exchange: false,
          exchange: { request: { body: "restricted" } },
          correlation_id: "cor-1",
          application_id: "app-1",
          application_slug: "ipreport",
          provider_slug: "wati",
          mode: "transparent",
          method: "POST",
          route_path: "/api/v1/sendTemplateMessage",
          template_name: "ip_alert_v1",
          http_status: 200,
          upstream_status: 200,
          success: false,
          error_code: "WATI_RESULT_FALSE",
          failure_reason: "Template paused",
          latency_ms: 44,
          created_at: "2026-12-14T10:05:00Z",
        },
      ],
    });
  };
  try {
    const sum = await fetchAnalyticsSummary("org-1", { providerSlug: "wati", days: 30 });
    assert.equal(sum.ok, true);
    assert.equal(sum.data.totals.failedCalls, 1);
    assert.equal(sum.data.series[0].successCalls, 3);
    assert.equal(sum.data.byProvider[0].totalCalls, 4);
    assert.equal(sum.data.byEndpoint[0].operationName, "Send template message (v1)");
    assert.equal(sum.data.byTemplate[0].templateName, "ip_alert_v1");

    const reqs = await fetchAnalyticsRequests("org-1", { outcome: "failed" });
    assert.equal(reqs.ok, true);
    assert.equal(reqs.data.length, 1);
    assert.equal(reqs.data[0].failureReason, "Template paused");
    assert.equal(reqs.data[0].canViewExchange, false);
    assert.equal(reqs.data[0].exchange, undefined);
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("the overview, summary and paginated log share one window, operation and application scope", async (t) => {
  const range = {
    from: "2026-12-13T18:30:00.000Z",
    to: "2026-12-14T18:30:00.000Z",
    interval: "hour",
    timezone: "Asia/Kolkata",
  };
  const filters = { range, providerSlug: "wati", applicationId: "my-app", operation: "sendtemplatemessage" };
  const queries = [];
  t.mock.method(globalThis, "fetch", async (url) => {
    queries.push(new URL(url, "http://localhost").searchParams);
    return jsonResponse({
      items: [{ application_id: "my-app", name: "My App", slug: "my-app", series: [] }],
    });
  });
  const result = await fetchApplicationTraffic("org", range);
  assert.equal(result.data[0].name, "My App");
  assert.deepEqual(result.data[0].series, []);
  assert.equal((await fetchAnalyticsSummary("org", filters)).code, "INVALID_RESPONSE");
  await fetchAnalyticsRequests("org", { ...filters, beforeId: "cursor", outcome: "failed" });
  for (const query of queries) {
    assert.equal(query.get("from"), range.from);
    assert.equal(query.get("to"), range.to);
    assert.equal(query.has("days"), false);
  }
  for (const query of queries.slice(1)) {
    assert.equal(query.get("operation"), filters.operation);
    assert.equal(query.get("provider_slug"), "wati");
    assert.equal(query.get("application_id"), "my-app");
  }
  assert.equal(queries[0].get("timezone"), range.timezone);
  assert.equal(queries[1].get("timezone"), range.timezone);
  assert.equal(queries[1].get("interval"), range.interval);
  assert.equal(queries[2].get("before_id"), "cursor");
  assert.equal(queries[2].get("outcome"), "failed");
  assert.equal(queries[2].has("interval"), false);
});

test("inconsistent daily totals never appear as zero traffic", async (t) => {
  const series = [{ bucket: "2026-12-15T00:00:00", total_calls: 3, success_calls: 1, failed_calls: 1 }];
  t.mock.method(globalThis, "fetch", async () =>
    jsonResponse({ items: [{ application_id: "app", name: "A", slug: "a", series }] }),
  );
  const response = await fetchApplicationTraffic("org", { from: "a", to: "b", timezone: "UTC" });
  assert.equal(response.code, "INVALID_RESPONSE");
});

test("WATI channel filters, delivery telemetry, service_series and webhook events parse cleanly", async (t) => {
  clearAnalyticsCache();
  const seenUrls = [];
  t.mock.method(globalThis, "fetch", async (url) => {
    seenUrls.push(new URL(url, "http://localhost"));
    if (String(url).includes("/analytics/wati-webhooks")) {
      return jsonResponse({
        items: [
          {
            id: "11111111-1111-4111-8111-111111111111",
            application_id: "app-1",
            application_slug: "ip-report",
            request_id: "22222222-2222-4222-8222-222222222222",
            event_type: "templateMessageFailed",
            status_string: "FAILED",
            normalized_status: "failed",
            local_message_id: "loc-1",
            wati_message_id: "wati-1",
            whatsapp_message_id: null,
            template_name: "ip_alert",
            failed_code: "131026",
            failed_detail: "403 Forbidden",
            received_at: "2026-12-18T10:00:00Z",
          },
        ],
      });
    }
    return jsonResponse({
      window_days: 7,
      totals: {
        total_calls: 2,
        success_calls: 1,
        failed_calls: 1,
        success_rate_pct: 50,
        avg_latency_ms: 120,
      },
      series: [{ bucket: "2026-12-18T00:00:00", total_calls: 2, success_calls: 1, failed_calls: 1 }],
      service_series: [
        { bucket: "2026-12-18T00:00:00", series_key: "wati_sent", total_calls: 2, success_calls: 1, failed_calls: 1 },
        { bucket: "2026-12-18T00:00:00", series_key: "wati_webhook", total_calls: 3, success_calls: 2, failed_calls: 1 },
      ],
      wati_delivery: {
        queued: 0,
        sent: 1,
        delivered: 0,
        read: 0,
        replied: 0,
        failed: 1,
        webhook_events: 3,
      },
      by_provider: [],
      by_application: [],
      by_template: [],
      by_endpoint: [],
      by_failure: [],
    });
  });

  const watiRes = await fetchAnalyticsSummary("org-wati", {
    providerSlug: "wati",
    watiChannel: "sent_webhook",
    days: 7,
  });
  assert.equal(watiRes.ok, true);
  assert.equal(seenUrls[0].searchParams.get("wati_channel"), "sent_webhook");
  assert.equal(watiRes.data.serviceSeries.length, 2);
  assert.equal(watiRes.data.serviceSeries[1].seriesKey, "wati_webhook");
  assert.equal(watiRes.data.watiDelivery.webhookEvents, 3);

  // Non-WATI provider must never attach wati_channel.
  await fetchAnalyticsSummary("org-gem", {
    providerSlug: "gemini",
    watiChannel: "sent_webhook",
    days: 7,
  });
  assert.equal(seenUrls[1].searchParams.has("wati_channel"), false);

  const hooks = await fetchWatiWebhookEvents("org-wati", {
    applicationId: "app-1",
    includeUnmatched: false,
    status: "failed",
  });
  assert.equal(hooks.ok, true);
  assert.equal(hooks.data[0].normalizedStatus, "failed");
  assert.equal(hooks.data[0].failedDetail, "403 Forbidden");
  assert.equal(seenUrls[2].searchParams.get("include_unmatched"), "false");
  assert.equal(seenUrls[2].searchParams.get("status"), "failed");
});
