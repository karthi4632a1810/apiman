import test from "node:test";
import assert from "node:assert/strict";
import { customRange, fillSeries, fillServiceSeries, preset, successRate, sumCalls } from "../src/analyticsTime.ts";

test("presets use local calendar boundaries, including the current day on a leap year", () => {
  const now = new Date(2024, 2, 31, 14, 0);
  for (const [period, size, start, end] of [
    ["day", 30, "2024-03-02", "2024-03-31"],
    ["month", 12, "2023-04-01", "2024-03-01"],
    ["year", 5, "2020-01-01", "2024-01-01"],
    ["week", 7, "2024-03-25", "2024-03-31"],
  ]) {
    const series = fillSeries([], preset(period, now));
    assert.equal(series.length, size);
    assert.equal(series[0].bucket, start + "T00:00:00");
    assert.equal(series.at(-1).bucket, end + "T00:00:00");
  }
});

test("custom ranges include the end minute, reject reversed or excessive ranges and choose a useful interval", () => {
  const from = "2026-12-01T13:00";
  const result = customRange(from, from);
  assert.equal(result.interval, "hour");
  assert.equal(Date.parse(result.to) - Date.parse(result.from), 60_000);
  assert.equal(typeof customRange(from, ""), "string");
  assert.equal(typeof customRange(from, "2026-12-01T12:59"), "string");
  assert.equal(typeof customRange(from, "2040-12-01T12:59"), "string");
  assert.equal(customRange(from, "2026-12-12T09:00").interval, "day");
  assert.equal(customRange(from, "2027-12-01T12:59").interval, "month");
  assert.equal(customRange(from, "2036-12-01T12:59").interval, "year");
});

test("missing days have zero calls and no invented success percentage", () => {
  const range = customRange("2024-02-28T11:00", "2024-03-01T12:00");
  const leap = { bucket: "2024-02-29T00:00:00", successCalls: 12, failedCalls: 3, totalCalls: 15 };
  const rows = fillSeries([leap], range);
  assert.deepEqual(
    rows.map((r) => r.totalCalls),
    [0, 15, 0],
  );
  assert.equal(successRate(rows[0]), "—");
  assert.equal(successRate(sumCalls(rows)), "80.0%");
});

test("hourly labels respect local clock changes and match repeated SQL hours", () => {
  const local = process.env.TZ;
  try {
    process.env.TZ = "America/New_York";
    const spring = fillSeries([], customRange("2026-03-08T00:00", "2026-03-08T03:59"));
    assert.deepEqual(
      spring.map((b) => b.bucket.slice(11, 13)),
      ["00", "01", "03"],
    );
    assert.equal(typeof customRange("2026-03-08T02:15", "2026-03-08T03:59"), "string");
    const fall = fillSeries([], customRange("2026-11-01T00:00", "2026-11-01T02:59"));
    assert.deepEqual(
      fall.map((b) => b.bucket.slice(11, 13)),
      ["00", "01", "02"],
    );
  } finally {
    if (local === undefined) delete process.env.TZ;
    else process.env.TZ = local;
  }
});

test("fillServiceSeries aligns multiple services and zero-fills requested keys", () => {
  const range = customRange("2026-12-16T09:00", "2026-12-18T12:00");
  const mapped = fillServiceSeries(
    [
      {
        bucket: "2026-12-17T00:00:00",
        seriesKey: "wati_sent",
        totalCalls: 4,
        successCalls: 4,
        failedCalls: 0,
      },
      {
        bucket: "2026-12-18T00:00:00",
        seriesKey: "gemini",
        totalCalls: 7,
        successCalls: 6,
        failedCalls: 1,
      },
    ],
    range,
    ["wati_sent", "wati_webhook", "gemini"],
  );
  assert.deepEqual(
    mapped.get("wati_sent")?.map((b) => b.totalCalls),
    [0, 4, 0],
  );
  assert.deepEqual(
    mapped.get("wati_webhook")?.map((b) => b.totalCalls),
    [0, 0, 0],
  );
  assert.deepEqual(
    mapped.get("gemini")?.map((b) => b.totalCalls),
    [0, 0, 7],
  );
});
