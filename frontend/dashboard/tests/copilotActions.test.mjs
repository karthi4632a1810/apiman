import test from "node:test";
import assert from "node:assert/strict";
import {
  clampCaptions,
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
    },
    { type: "OPEN_CALL_MODAL", trace_id: validTrace },
  ]);
});

test("parseCopilotResponse handles full contract and clamps captions_summary", () => {
  const parsed = parseCopilotResponse({
    thought_summary: "Checked WATI logs and webhooks.",
    tool_calls: [{ tool: "query_analytics_postgres", args: { period: "today" } }],
    ui_actions: [{ type: "NAVIGATE", route: "/analytics" }],
    reply: "I found 3 failed WATI sends today — all hit 403 on the media URL.",
    captions_summary: "x".repeat(220),
    route_to_patient_search: false,
  });
  assert.ok(parsed);
  assert.equal(parsed.thoughtSummary, "Checked WATI logs and webhooks.");
  assert.equal(parsed.toolCalls.length, 1);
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
