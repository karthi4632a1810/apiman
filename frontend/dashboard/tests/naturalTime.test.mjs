import test from "node:test";
import assert from "node:assert/strict";
import { parseFromToWindow, parseNaturalTimeRange } from "../src/naturalTime.ts";

test("parseNaturalTimeRange resolves yesterday 10am to 5pm exactly", () => {
  const now = new Date(2026, 11, 21, 11, 10, 0); // Dec 21, 2026 11:10 local
  const parsed = parseNaturalTimeRange("yesterday morning 10am to 5pm Ip report wati status", now);
  assert.ok(parsed);
  assert.equal(parsed.period, "custom");
  assert.equal(parsed.range.interval, "hour");
  assert.equal(new Date(parsed.range.from).getDate(), 20);
  assert.equal(new Date(parsed.range.from).getHours(), 10);
  assert.equal(new Date(parsed.range.from).getMinutes(), 0);
  const inclusiveEnd = new Date(Date.parse(parsed.range.to) - 60000);
  assert.equal(inclusiveEnd.getDate(), 20);
  assert.equal(inclusiveEnd.getHours(), 17);
  assert.equal(inclusiveEnd.getMinutes(), 0);
});

test("parseNaturalTimeRange handles parts of day, dates, and relative durations", () => {
  const now = new Date(2026, 11, 21, 11, 10, 0);
  const eve = parseNaturalTimeRange("wati status yesterday evening", now);
  assert.ok(eve);
  assert.equal(new Date(eve.range.from).getHours(), 17);
  assert.equal(new Date(Date.parse(eve.range.to) - 60000).getHours(), 21);

  const rel = parseNaturalTimeRange("failed calls last 3 hours", now);
  assert.ok(rel);
  assert.equal(rel.period, "custom");
  assert.equal(rel.label, "last 3 hours");

  const explicit = parseNaturalTimeRange("Dec 19 9:30am to 1:15pm", now);
  assert.ok(explicit);
  assert.equal(new Date(explicit.range.from).getMonth(), 11);
  assert.equal(new Date(explicit.range.from).getDate(), 19);
  assert.equal(new Date(explicit.range.from).getHours(), 9);
  assert.equal(new Date(explicit.range.from).getMinutes(), 30);

  const ft = parseFromToWindow("2026-12-20T10:00", "2026-12-20T17:00");
  assert.ok(ft);
  assert.equal(ft.period, "custom");
  assert.equal(new Date(ft.range.from).getHours(), 10);
});
