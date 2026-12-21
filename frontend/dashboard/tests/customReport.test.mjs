import test from "node:test";
import assert from "node:assert/strict";
import {
  buildCsvText,
  buildExcelHtml,
  escapeCsvCell,
  evaluateFormula,
  evaluateReport,
} from "../src/customReport.ts";

test("evaluateFormula handles precedence, functions, and safe division by zero", () => {
  const row = { total_calls: 100, success_calls: 80, failed_calls: 20, latency: 150 };
  assert.equal(evaluateFormula("AVG(success_calls, failed_calls)", row), 50);
  assert.equal(evaluateFormula("SUM(success_calls, failed_calls)", row), 100);
  assert.equal(evaluateFormula("MIN(success_calls, failed_calls, latency)", row), 20);
  assert.equal(evaluateFormula("MAX(success_calls, failed_calls, latency)", row), 150);
  assert.equal(evaluateFormula("DIFF(success_calls, failed_calls)", row), 60);
  assert.equal(evaluateFormula("PCT(success_calls, total_calls)", row), 80);
  assert.equal(evaluateFormula("ROUND((success_calls + 1) / 3, 2)", row), 27);
  assert.equal(evaluateFormula("2 + 3 * 4", row), 14);
  assert.equal(evaluateFormula("(2 + 3) * 4", row), 20);
  assert.equal(evaluateFormula("success_calls / 0", row), null);
  assert.equal(evaluateFormula("PCT(10, 0)", row), null);
  assert.equal(evaluateFormula("alert(1)", row), null);
  assert.equal(evaluateFormula("constructor.constructor('return 1')()", row), null);
});

test("evaluateReport computes formula columns and totals row accurately", () => {
  const spec = {
    format: "excel",
    title: "App Comparison <script>alert(1)</script>",
    subtitle: "Today",
    theme: { primary: "#4f46e5", accent: "#0ea5e9", headerText: "#ffffff", stripe: "#f1f5f9" },
    summary: ["IP Report leads volume & reliability"],
    columns: [
      { key: "name", label: "Application", type: "string" },
      { key: "total_calls", label: "Total", type: "number" },
      { key: "success_calls", label: "Succeeded", type: "number" },
      { key: "failed_calls", label: "Failed", type: "number" },
      { key: "avg_sf", label: "Avg (S+F)", formula: "AVG(success_calls, failed_calls)", type: "number" },
      { key: "rate", label: "Success %", formula: "PCT(success_calls, total_calls)", type: "percent" },
    ],
    rows: [
      { name: "ip-report", total_calls: 100, success_calls: 90, failed_calls: 10 },
      { name: "op-report", total_calls: 50, success_calls: 30, failed_calls: 20 },
    ],
    include_totals_row: true,
  };

  const evaluated = evaluateReport(spec);
  assert.equal(evaluated.rows[0].avg_sf, 50);
  assert.equal(evaluated.rows[0].rate, 90);
  assert.equal(evaluated.rows[1].avg_sf, 25);
  assert.equal(evaluated.rows[1].rate, 60);
  assert.equal(evaluated.totals?.total_calls, 150);
  assert.equal(evaluated.totals?.success_calls, 120);
  assert.equal(evaluated.totals?.failed_calls, 30);
  assert.equal(evaluated.totals?.avg_sf, 75);
  assert.equal(evaluated.totals?.rate, 80);

  const html = buildExcelHtml(evaluated);
  assert.ok(html.includes("#4f46e5"));
  assert.ok(html.includes("#0ea5e9"));
  assert.ok(!html.includes("<script>alert(1)</script>"));
  assert.ok(html.includes("&lt;script&gt;alert(1)&lt;/script&gt;"));
  assert.ok(html.includes("AVG(success_calls, failed_calls)"));

  const csv = buildCsvText(evaluated);
  assert.ok(csv.includes("ip-report,100,90,10,50,90"));
  assert.equal(escapeCsvCell("=CMD|' /C calc'!A0"), "'=CMD|' /C calc'!A0");
  assert.equal(escapeCsvCell(-5), "-5");
});
