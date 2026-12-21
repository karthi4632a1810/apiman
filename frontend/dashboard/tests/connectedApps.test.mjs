import test from "node:test";
import assert from "node:assert/strict";
import { detectConnectedAppLocalQuery, isSafeHttpsUrl } from "../src/connectedApps.ts";

test("detectConnectedAppLocalQuery routes discharge and portal health queries without catching gateway metrics", () => {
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
  assert.deepEqual(detectConnectedAppLocalQuery("is ip report online?"), {
    app: "ip-report",
    mode: "health",
    question: "is ip report online?",
  });
  assert.equal(detectConnectedAppLocalQuery("yesterday 10am to 5pm ip report wati status"), undefined);
  assert.equal(detectConnectedAppLocalQuery("compare ip-report and op-report gemini calls"), undefined);
});

test("isSafeHttpsUrl validates HTTPS and pinned origin", () => {
  assert.equal(
    isSafeHttpsUrl(
      "https://ipreport.mapims.edu.in/api/reports/download?type=lab&ipnumber=IP07034897",
      "https://ipreport.mapims.edu.in",
    ),
    true,
  );
  assert.equal(
    isSafeHttpsUrl("http://ipreport.mapims.edu.in/api/reports/download", "https://ipreport.mapims.edu.in"),
    false,
  );
  assert.equal(
    isSafeHttpsUrl("https://evil.example/api/reports/download", "https://ipreport.mapims.edu.in"),
    false,
  );
});
