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
