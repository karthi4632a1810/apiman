import test from "node:test";
import assert from "node:assert/strict";
import {
  searchTerms,
  matches,
  describe,
  documentMatch,
  summaryAnswer,
} from "../src/assistantReport.ts";
import { bucketWindow, preset } from "../src/analyticsTime.ts";
test("hour clicks respect the exclusive end, and last month crosses years", () => {
  const now = new Date(2026, 0, 1, 9, 20);
  const day = preset("today", now);
  const clicked = bucketWindow(day, "2026-01-01T09:00:00");
  assert.equal(clicked.from, new Date(2026, 0, 1, 9).toISOString());
  assert.equal(clicked.to, day.to);
  assert.equal(
    preset("lastMonth", now).from,
    new Date(2025, 11, 1).toISOString(),
  );
  assert.equal(preset("lastMonth", now).to, day.from);
});
test("match requests only and count failures separately", () => {
  const r = {
    applicationSlug: "demo",
    success: true,
    exchange: {
      request: { target: "+91 90000 12345", file: "clip.mp4", name: "Karthi" },
      response: { file: "hidden.pdf" },
    },
  };
  assert.ok(matches(r, searchTerms("WATI videos 9000012345")));
  assert.ok(matches(r, searchTerms("patient name is Karthi")));
  assert.equal(matches(r, searchTerms("WATI PDF")), false);
  assert.match(
    describe([r, { ...r, success: false }], true),
    /1 failed.*demo \(2\)/,
  );
});
test("PDF evidence distinguishes exact uploads and filenames", () => {
  const files = [
    { name: "report.pdf", sha256: "file1", pages: ["intro", "example karthi"] },
  ];
  const row = {
    providerSlug: "wati",
    exchange: {
      request: { attachment: { filename: "report.pdf", sha256: "file1" } },
    },
  };
  assert.match(documentMatch(row, "karthi", files), /page 2 · identical file/);
  row.exchange.request.attachment.sha256 = "other";
  assert.equal(documentMatch(row, "karthi", files), undefined);
  delete row.exchange.request.attachment.sha256;
  assert.match(documentMatch(row, "karthi", files), /possible filename match/);
  assert.equal(searchTerms("find who sent WATI to 9000012345").text, undefined);
});
test("rankings combine providers before ordering and use full totals", () => {
  const summary = {
    totals: { totalCalls: 2200 },
    byApplication: [
      { applicationSlug: "alpha", totalCalls: 700 },
      { applicationSlug: "beta", totalCalls: 900 },
      { applicationSlug: "alpha", totalCalls: 600 },
    ],
    series: [],
    byFailure: [],
  };
  assert.match(
    summaryAnswer(summary, "all"),
    /2200.*alpha \(1300\), beta \(900\)/,
  );
});

import {
  remember,
  previousIndex,
  scope,
  explainReport,
} from "../src/assistantContext.ts";
test("keep a bounded per-view history and recover the last webhook status", () => {
  const history = [];
  const report = {
    period: "today",
    range: preset("today"),
    appName: "apiman",
    applicationId: "a",
    providerSlug: "wati",
    outcome: "all",
    watiChannel: "webhook",
  };
  remember(history, { screen: "overview", overviewPeriod: "today" });
  remember(history, { screen: "analytics", report });
  remember(history, {
    screen: "analytics",
    report: { ...report, range: preset("today") },
  });
  remember(history, {
    screen: "analytics",
    report: { ...report, statusFilter: "read" },
  });
  remember(history, { screen: "docs" });
  assert.equal(history.length, 4);
  assert.equal(previousIndex(history, "Go back 2 steps"), 1);
  assert.match(
    scope(history[previousIndex(history, "back to webhook filter")]),
    /read events/,
  );
  for (let i = 0; i < 100; i++)
    remember(history, { screen: "docs", selection: String(i) });
  assert.equal(history.length, 80);
  assert.equal(previousIndex(history, "back to webhook filter"), -1);
});
test("webhook explanations distinguish shared callbacks from API requests", () => {
  const report = {
    period: "today",
    appName: "apiman",
    watiChannel: "webhook",
    statusFilter: "read",
  };
  const data = {
    totals: { totalCalls: 0 },
    watiDelivery: {
      webhookEvents: 118,
      eventStatuses: { read: 78, delivered: 40 },
    },
  };
  const text = explainReport(report, data);
  assert.match(text, /118 delivery updates/);
  assert.match(text, /78 read/);
  assert.match(text, /webhook management API/);
  assert.match(text, /all statuses/);
});

import {
  recallQuery,
  relevant,
  recollect,
  safeTurn,
} from "../src/assistantMemory.ts";
test("recall uses local morning and calendar months across new year", () => {
  const now = new Date(2026, 0, 1, 13, 5);
  const morning = recallQuery("what did I ask today morning?", now);
  assert.equal(morning.since, +new Date(2026, 0, 1));
  assert.equal(morning.until, +new Date(2026, 0, 1, 12));
  assert.equal(
    relevant({ at: morning.until, question: "today" }, morning),
    false,
  );
  assert.equal(
    recallQuery("What did we discuss last last month?", now).since,
    +new Date(2025, 10, 1),
  );
  const last = recallQuery("What did I ask last month?", now);
  assert.equal(last.since, +new Date(2025, 11, 1));
  assert.equal(last.until, +new Date(2026, 0, 1));
  assert.equal(recallQuery("Find WATI videos last month", now), undefined);
});
test("recall distinguishes a saved phone mention from an owner identification", () => {
  const query = recallQuery("Do you remember that phone number?");
  const item = {
    at: Date.now(),
    question: "WATI +91 90000 12345",
    answer: "two calls",
  };
  assert.ok(relevant(item, query));
  assert.ok(relevant(item, recallQuery("Do you remember 9000012345?")));
  assert.equal(
    relevant(item, recallQuery("Do you remember 9999999999?")),
    false,
  );
  assert.equal(
    relevant({ question: "WATI usage today", at: Date.now() }, query),
    false,
  );
  assert.match(recollect([item], query, false), /can’t confirm who owns/);
  assert.equal(safeTurn("Bearer example", "test"), false);
  assert.equal(safeTurn("test", "api_key=example"), false);
});
