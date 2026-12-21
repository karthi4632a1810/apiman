import test from "node:test";
import assert from "node:assert/strict";
import {
  clampCaptions,
  isSafeClickLabel,
  parseCopilotResponse,
  parseUiActions,
  resolveWatiChannel,
  routeToScreen,
} from "../src/copilotActions.ts";

test("parseUiActions keeps only whitelisted routes, themes, filters, and UUID trace IDs", () => {
  const validTrace = "11111111-1111-4111-8111-111111111111";
  const actions = parseUiActions([
    { type: "NAVIGATE", route: "/analytics" },
    { type: "NAVIGATE", route: "/admin-secret" },
    { type: "SET_SERVICE_THEME", service: "wati" },
    { type: "SET_SERVICE_THEME", service: "unknown" },
    {
      type: "SET_FILTERS",
      period: "today",
      app: "HMS",
      provider: "wati",
      sent: true,
      webhook: false,
      outcome: "failed",
      status: "failed",
      event_status: "failed",
    },
    { type: "OPEN_CALL_MODAL", trace_id: validTrace },
    { type: "OPEN_CALL_MODAL", trace_id: "not-a-uuid" },
    { type: "DELETE_APP" },
  ]);
  assert.deepEqual(actions, [
    { type: "NAVIGATE", route: "/analytics" },
    { type: "SET_SERVICE_THEME", service: "wati" },
    {
      type: "SET_FILTERS",
      period: "today",
      app: "hms",
      provider: "wati",
      sent: true,
      webhook: false,
      outcome: "failed",
      status: "failed",
      event_status: "failed",
    },
    { type: "OPEN_CALL_MODAL", trace_id: validTrace },
  ]);
});

test("parseUiActions blocks destructive clicks and validates GENERATE_REPORT", () => {
  assert.equal(isSafeClickLabel("Templates"), true);
  assert.equal(isSafeClickLabel("Delete application"), false);
  assert.equal(isSafeClickLabel("Revoke key"), false);
  assert.equal(isSafeClickLabel("Sign out"), false);

  const actions = parseUiActions([
    { type: "CLICK_ELEMENT", label: "Templates" },
    { type: "CLICK_ELEMENT", label: "Delete application" },
    { type: "HIGHLIGHT_ELEMENT", label: "Failures" },
    { type: "HIGHLIGHT_ELEMENT", label: "Change password" },
    {
      type: "GENERATE_REPORT",
      format: "pdf",
      title: "Comparison",
      subtitle: "Today",
      theme: { primary: "#4f46e5", accent: "url(bad)" },
      summary: ["Line 1"],
      columns: [
        { key: "name", label: "App" },
        { key: "avg_sf", label: "Avg", formula: "AVG(success_calls, failed_calls)", type: "number" },
      ],
      rows: [{ name: "ip-report", success_calls: 10, failed_calls: 2 }],
      include_totals_row: true,
    },
  ]);

  assert.equal(actions.length, 3);
  assert.deepEqual(actions[0], { type: "CLICK_ELEMENT", label: "Templates" });
  assert.deepEqual(actions[1], { type: "HIGHLIGHT_ELEMENT", label: "Failures" });
  assert.equal(actions[2].type, "GENERATE_REPORT");
  if (actions[2].type === "GENERATE_REPORT") {
    assert.equal(actions[2].format, "pdf");
    assert.deepEqual(actions[2].theme, { primary: "#4f46e5" });
    assert.equal(actions[2].columns[1].formula, "AVG(success_calls, failed_calls)");
  }

  const jarvisActions = parseUiActions([
    { type: "SCROLL_TO", target: "Recent gateway calls", direction: "down" },
    { type: "NAV_HISTORY", steps_back: 2, restore_label: "webhook" },
    {
      type: "OPEN_CALL_MODAL",
      trace_id: "11111111-1111-4111-8111-111111111111",
      tab: "response",
    },
    {
      type: "SET_FILTERS",
      period: "custom",
      from: "2026-12-20T10:00",
      to: "2026-12-20T17:00",
      app: "ip-report",
      provider: "wati",
      sent: true,
      webhook: false,
      event_status: "failed",
      section: "calls",
    },
  ]);
  assert.equal(jarvisActions.length, 4);
  assert.deepEqual(jarvisActions[0], {
    type: "SCROLL_TO",
    target: "Recent gateway calls",
    direction: "down",
  });
  assert.deepEqual(jarvisActions[1], {
    type: "NAV_HISTORY",
    steps_back: 2,
    restore_label: "webhook",
  });
  assert.deepEqual(jarvisActions[2], {
    type: "OPEN_CALL_MODAL",
    trace_id: "11111111-1111-4111-8111-111111111111",
    tab: "response",
  });
  assert.equal(jarvisActions[3].type, "SET_FILTERS");
});

test("parseCopilotResponse handles full contract and clamps captions_summary", () => {
  const parsed = parseCopilotResponse({
    thought_summary: "Checked WATI logs and webhooks.",
    tool_calls: [{ tool: "query_analytics_postgres", args: { period: "today" } }],
    knowledge_sources: ["apiman", "app:ip-report", "apiman"],
    ui_actions: [{ type: "NAVIGATE", route: "/analytics" }],
    reply: "I found 3 failed WATI sends today — all hit 403 on the media URL.",
    captions_summary: "x".repeat(220),
    route_to_patient_search: false,
  });
  assert.ok(parsed);
  assert.equal(parsed.thoughtSummary, "Checked WATI logs and webhooks.");
  assert.equal(parsed.toolCalls.length, 1);
  assert.deepEqual(parsed.knowledgeSources, ["apiman", "app:ip-report"]);
  assert.equal(parsed.uiActions.length, 1);
  assert.equal(parsed.captionsSummary.length, 180);
  assert.ok(parsed.captionsSummary.endsWith("…"));
  assert.equal(routeToScreen("/services"), "services");
  assert.equal(routeToScreen("/nope"), undefined);
  assert.equal(resolveWatiChannel(true, true), "sent_webhook");
  assert.equal(resolveWatiChannel(true, false), "sent");
  assert.equal(resolveWatiChannel(false, true), "webhook");
  assert.equal(clampCaptions("Short"), "Short");
});
