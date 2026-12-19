import test from "node:test";
import assert from "node:assert/strict";
import { asksForTopModel, endpointKey, rankModels } from "../src/modelRanking.ts";

const row = (name, successCalls, failedCalls, op = "generateContent") => ({
  providerSlug: "gemini",
  method: "POST",
  routePath: "/v1beta/models/" + name + ":" + op,
  successCalls,
  failedCalls,
  totalCalls: successCalls + failedCalls,
});

test("recognizes model questions separately from application rankings", () => {
  assert.ok(asksForTopModel("which gemini model usages most call today"));
  assert.ok(asksForTopModel("Most used Gemini model today?"));
  assert.ok(!asksForTopModel("Which application uses Gemini models the most?"));
});

test("ranks the full API summary and identifies the exact row from the screenshot", () => {
  const winner = row("gemini-3.5-flash-lite", 19, 663);
  const report = {
    totals: {totalCalls: 683},
    byEndpoint: [row("gemini-3.1-flash-lite", 1, 0), winner],
  };
  const result = rankModels(report, "all");
  assert.deepEqual(result.keys, [endpointKey(winner)]);
  assert.match(result.answer, /682 calls in total, 19 succeeded and 663 failed/);
  assert.ok(result.answer.includes("POST " + winner.routePath));
  assert.ok(!result.answer.includes("683"));
});

test("combines routes by model, handles ties, and identifies unmapped calls", () => {
  const a = row("a", 3, 2);
  const b = row("a", 1, 0, "streamGenerateContent");
  const c = row("c", 6, 0);
  const report = {
    totals: {totalCalls: 13},
    byEndpoint: [a,b,c,{...c,routePath:"/v1/chat/completions",totalCalls:1,successCalls:1}],
  };
  const result = rankModels(report, "all");
  assert.match(result.answer, /tie/);
  assert.match(result.answer, /excluded 1 call/);
  assert.deepEqual(result.keys, [a,b,c].map(endpointKey));
  assert.deepEqual(rankModels(report, "success").keys, [endpointKey(c)]);
  assert.deepEqual(rankModels(report, "failed").keys, [a,b].map(endpointKey));
  assert.deepEqual(rankModels({totals:{totalCalls:0},byEndpoint:[]}, "all").keys, []);
});
