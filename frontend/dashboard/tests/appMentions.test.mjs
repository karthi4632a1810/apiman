import test from "node:test";
import assert from "node:assert/strict";
import {
  appStatusMeta,
  buildMentionableApps,
  buildNoAppInfoLine,
  filterMentionableApps,
  findActiveMention,
  formatGatewayAppBreakdown,
  formatPerAppMentionReply,
  insertMention,
  isGatewayMetricQuery,
  monogramForApp,
  parseMentions,
  removeMentionFromText,
} from "../src/appMentions.ts";

const ORG_APPS = [
  { slug: "op-report", name: "OP Report", status: "active" },
  { slug: "ip-report", name: "IP Report", status: "active" },
  { slug: "apiman", name: "apiman", status: "active", isBuiltin: true },
  { slug: "old-app", name: "Old App", status: "archived" },
];

const CONNECTED_APPS = [
  {
    slug: "ip-report",
    name: "IP Report Portal",
    base_url: "https://ipreport.mapims.edu.in",
    credentials_configured: true,
    has_assistant_endpoint: true,
    has_health_endpoint: true,
  },
];

test("buildMentionableApps merges org apps and connected apps cleanly", () => {
  const apps = buildMentionableApps(ORG_APPS, CONNECTED_APPS);
  assert.deepEqual(
    apps.map((a) => a.slug),
    ["ip-report", "op-report", "apiman"],
  );
  assert.equal(apps[0].name, "IP Report");
  assert.equal(apps[0].connected, true);
  assert.equal(appStatusMeta(apps[0]).kind, "live");
  assert.equal(appStatusMeta(apps[1]).kind, "gateway_only");
  assert.equal(appStatusMeta(apps[2]).kind, "platform");
  assert.equal(monogramForApp(apps[0]), "IP");
  assert.equal(monogramForApp(apps[1]), "OP");
  assert.equal(monogramForApp(apps[2]), "AP");
});

test("findActiveMention, filterMentionableApps, and insertMention work like WhatsApp", () => {
  const apps = buildMentionableApps(ORG_APPS, CONNECTED_APPS);
  assert.deepEqual(findActiveMention("@", 1), { start: 0, end: 1, query: "" });
  assert.deepEqual(findActiveMention("compare @ip", 11), {
    start: 8,
    end: 11,
    query: "ip",
  });
  // Must not trigger inside email addresses
  assert.equal(findActiveMention("user@example.com", 16), null);

  assert.deepEqual(
    filterMentionableApps(apps, "iprep").map((a) => a.slug),
    ["ip-report"],
  );
  assert.deepEqual(
    filterMentionableApps(apps, "op").map((a) => a.slug),
    ["op-report"],
  );

  const inserted = insertMention("check @ip today", { start: 6, end: 9, query: "ip" }, "ip-report");
  assert.equal(inserted.value, "check @ip-report today");
  assert.equal(inserted.cursor, 17);
});

test("parseMentions, removeMentionFromText, and gateway detection behave predictably", () => {
  const apps = buildMentionableApps(ORG_APPS, CONNECTED_APPS);
  const parsed = parseMentions("@ipreport @op-report today's discharges", apps);
  assert.deepEqual(
    parsed.mentions.map((m) => m.slug),
    ["ip-report", "op-report"],
  );
  assert.equal(parsed.strippedQuery, "today's discharges");

  assert.equal(
    removeMentionFromText("@ip-report @op-report status", "ip-report"),
    "@op-report status",
  );

  assert.equal(isGatewayMetricQuery("wati calls today"), true);
  assert.equal(isGatewayMetricQuery("gemini 429 errors"), true);
  assert.equal(isGatewayMetricQuery("today's discharges"), false);
  assert.equal(isGatewayMetricQuery("is whatsapp sending working right now?"), false);
});

test("formats clear no-info lines, multi-app replies, and gateway breakdowns", () => {
  const apps = buildMentionableApps(ORG_APPS, CONNECTED_APPS);
  const op = apps.find((a) => a.slug === "op-report");
  assert.ok(buildNoAppInfoLine(op).includes("No info right now"));

  assert.equal(
    formatPerAppMentionReply([
      { slug: "ip-report", text: "15 discharged today." },
      { slug: "op-report", text: buildNoAppInfoLine(op) },
    ]),
    "@ip-report: 15 discharged today.\n\n@op-report: No info right now — OP Report doesn't have a connected app AI yet (only APIMAN gateway traffic is tracked).",
  );

  assert.equal(
    formatGatewayAppBreakdown(
      [{ applicationSlug: "ip-report", totalCalls: 34, successCalls: 34, failedCalls: 0 }],
      apps,
    ),
    "By app: @ip-report 34 calls (34 ok, 0 failed) · @op-report no calls in this window.",
  );
});
