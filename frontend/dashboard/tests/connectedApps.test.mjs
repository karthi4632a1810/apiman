import test from "node:test";
import assert from "node:assert/strict";
import {
  buildExportQueryString,
  connectedAppFileUrl,
  detectConnectedAppLocalQuery,
  isSafeHttpsUrl,
} from "../src/connectedApps.ts";

test("detectConnectedAppLocalQuery routes discharge, AOSTA HIS/EMR, and portal queries without catching gateway metrics", () => {
  assert.deepEqual(detectConnectedAppLocalQuery("today discharge count"), {
    app: "ip-report",
    mode: "assistant",
    question: "today discharge count",
  });
  assert.deepEqual(detectConnectedAppLocalQuery("discharges today between 10 am and 2 pm"), {
    app: "ip-report",
    mode: "assistant",
    question: "discharges today between 10 am and 2 pm",
  });
  assert.deepEqual(detectConnectedAppLocalQuery("check AOSTA HIS lab results"), {
    app: "ip-report",
    mode: "assistant",
    question: "check AOSTA HIS lab results",
  });
  assert.deepEqual(detectConnectedAppLocalQuery("is ip report online?"), {
    app: "ip-report",
    mode: "health",
    question: "is ip report online?",
  });
  assert.deepEqual(detectConnectedAppLocalQuery("is op report online?"), {
    app: "op-report",
    mode: "health",
    question: "is op report online?",
  });
  assert.deepEqual(detectConnectedAppLocalQuery("how many OP reports are pending approval today?"), {
    app: "op-report",
    mode: "assistant",
    question: "how many OP reports are pending approval today?",
  });
  assert.deepEqual(detectConnectedAppLocalQuery("export #1 as pdf"), {
    app: "ip-report",
    mode: "assistant",
    question: "export #1 as pdf",
  });
  assert.equal(detectConnectedAppLocalQuery("yesterday 10am to 5pm ip report wati status"), undefined);
  assert.equal(detectConnectedAppLocalQuery("compare ip-report and op-report gemini calls"), undefined);
  assert.equal(detectConnectedAppLocalQuery("op-report gateway latency"), undefined);
});

test("connectedAppFileUrl and isSafeHttpsUrl encode proxy paths and enforce origin", () => {
  const url = connectedAppFileUrl(
    "org-1",
    "ip-report",
    "/api/assistant/lookup/2026-12-22/abc123def456.pdf",
    { download: true, name: "Lab-Report.pdf" },
  );
  assert.ok(url.startsWith("/api/v1/organizations/org-1/connected-apps/ip-report/file?"));
  assert.ok(url.includes("download=1"));
  assert.ok(url.includes("Lab-Report.pdf"));

  assert.equal(
    buildExportQueryString({ from: "2026-12-22", to: "2026-12-22", empty: "" }, { format: "xlsx" }),
    "from=2026-12-22&to=2026-12-22&format=xlsx",
  );
  assert.equal(
    isSafeHttpsUrl(
      "https://ipreport.mapims.edu.in/api/reports/download?type=lab&ipnumber=IP07034897",
      "https://ipreport.mapims.edu.in",
    ),
    true,
  );
  assert.equal(
    isSafeHttpsUrl("https://evil.example/api/reports/download", "https://ipreport.mapims.edu.in"),
    false,
  );
});
