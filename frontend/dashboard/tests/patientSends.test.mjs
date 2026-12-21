import assert from "node:assert/strict";
import test from "node:test";
import { hasPatientId, patientIds, patientMatcher, searchPatientSends } from "../src/patientSends.ts";

const until = Date.parse("2026-12-21T00:00:00Z");
const ip = { op: "ip", term: "IP999001", until };
const call = (id, request, extra = {}) => ({
  id, providerSlug: "wati", success: true,
  createdAt: new Date(until - 1).toISOString(),
  exchange: request && { request },
  ...extra,
});
const search = (query, data) =>
  searchPatientSends("org", query, () => {}, async () => ({ ok: true, data }));

test("collect every distinct marked patient ID on one line without truncating suffixes", () => {
  const line = "ip No. 0001,IP0002 IP ID: 0001 UHID ab-12345-X|UHID Number: a/007 UHID AB-12345-x";
  assert.deepEqual(patientIds(line), { ip: ["IP0001", "IP0002"], uhid: ["AB-12345-X", "A/007"] });
  assert.deepEqual(patientIds("UHID ID-12345, UHID NO12345").uhid, ["ID-12345", "NO12345"]);
  assert.deepEqual(patientIds("IP1234X IP1234-5 VIP9876 UHID: AA-123- 01987"), { ip: [], uhid: [] });
  assert.ok(patientMatcher({ op: "ip", term: "IP0002" })(line));
  assert.ok(!patientMatcher({ op: "uhid", term: "AB-12345" })(line));
});

test("IP and UHID searches need a marker or a matching field and reject longer IDs", () => {
  const match = patientMatcher(ip);
  assert.ok(match("reports/IP999001.pdf"));
  assert.ok(match("IP no. 999001"));
  assert.ok(match("999001", "IP_Number"));
  assert.ok(!match("999001", "invoice"));
  assert.ok(!match("IP9990015"));
  assert.ok(!match("SHIP999001"));
  const uhid = patientMatcher({ op: "uhid", term: "AB-01234" });
  assert.ok(uhid("UHID Number: ab-01234"));
  assert.ok(uhid("AB-01234", "patientUHID"));
  assert.ok(!uhid("UHID: AB-01234-X"));
  assert.ok(!patientMatcher({ op: "uhid", term: "01234" })("01234"));
  assert.ok(hasPatientId("IP ID: 999001"));
  assert.ok(hasPatientId("UHID AB-01234"));
  assert.ok(!hasPatientId("IP report, UHID pending"));
});

test("match nested WATI parameters and filenames, ignoring templates, keys and responses", async () => {
  const { rows, checked, captured } = await search(ip, [
    call("a", { body: { receivers: [{ parameters: [{ name: "ip_no", value: 999001 }] }] } },
      { deliveryStatus: "failed" }),
    call("b", { attachment: { filename: "demo_IP999001.pdf" } }, { success: false }),
    call("c", { templateBody: "IP999001", body: { template_name: "IP999001", IP999001: "other" } }),
    call("d", { body: { invoice: "999001" } }),
    call("e", null, { exchange: { response: { ip: "999001" } } }),
    call("f", { body: { ip: "999001" } }, { canViewExchange: false }),
    call("g", null),
  ]);
  assert.equal(checked, 7);
  assert.equal(captured, 4);
  assert.deepEqual(rows.map(row => row.id), ["a", "b"]);
  assert.match(rows[0].documentMatch, /failed/);
  assert.match(rows[1].documentMatch, /request failed/);
  assert.ok(!rows[0].documentMatch.includes(ip.term));
});

test("name matching keeps whole words together and supports Unicode", async () => {
  const result = await search({ op: "name", term: "Demo Person", until }, [
    call("a", { body: { parameters: [{ name: "name", value: "DEMO   Person" }] } }),
    call("b", { body: { name: "Demo Personal" } }),
    call("c", { body: { first: "Demo", last: "Person" } }),
  ]);
  assert.deepEqual(result.rows.map(row => row.id), ["a"]);
  assert.ok(patientMatcher({ op: "name", term: "மாதிரி பெயர்" })("Patient: மாதிரி பெயர்"));
});

test("phone lookup accepts Indian country code formatting without suffix matches", async () => {
  const result = await search({ op: "phone", term: "9000012345", until }, [
    call("a", { query: { whatsappNumber: "+91 90000-12345" } }),
    call("b", { target: "9000012345" }),
    call("c", { body: { phone: 449000012345 } }),
    call("d", { target: "90000123450" }),
    call("e", { body: { invoice: 9000012345 } }),
    call("f", { target: "90000,12345" }),
    call("g", { body: { recipients: [{ whatsapp_number: 919000012345 }] } }),
  ]);
  assert.deepEqual(result.rows.map(row => row.id), ["a", "b", "g"]);
  assert.ok(patientMatcher({ op: "phone", term: "919000012345" })("90000 12345", "Mobile"));
});

test("only organization WATI send filters and date bounds reach analytics", async () => {
  const since = until - 86_400_000;
  const report = await searchPatientSends("org", { ...ip, since }, () => {}, async (org, filters) => {
    assert.equal(org, "org");
    assert.equal(filters.providerSlug, "wati");
    assert.equal(filters.watiChannel, "sent");
    assert.equal(filters.applicationId, undefined);
    assert.equal(filters.range.from, new Date(since).toISOString());
    assert.equal(filters.range.to, new Date(until).toISOString());
    assert.ok(!JSON.stringify(filters).includes(ip.term));
    return { ok: true, data: [since - 1, since, until].map(t =>
      call(String(t), { body: { ip: "999001" } }, { createdAt: new Date(t).toISOString() })) };
  });
  assert.equal(report.checked, 1);
  assert.equal(report.limited, false);
});

test("undated lookup pages through the latest 1,000 sends and respects its exclusive end", async () => {
  let fetched = 0;
  const report = await searchPatientSends("org", ip, () => {}, async (_, filters) => {
    assert.equal(filters.range, undefined);
    assert.equal(filters.limit, 200);
    assert.equal(filters.beforeId, fetched ? String(fetched) : undefined);
    return { ok: true, data: Array.from({ length: 200 }, () => call(String(++fetched), null)) };
  });
  assert.equal(fetched, 1000);
  assert.equal(report.checked, 1000);
  assert.equal(report.limited, true);
  const newer = call("new", null, { createdAt: new Date(until).toISOString() });
  assert.equal((await search(ip, [newer])).checked, 0);
});

test("no request for lab comparisons, no result on cancellation or API failure", async () => {
  const result = await searchPatientSends("org", { ...ip, op: "gt" }, () => {}, assert.fail);
  assert.equal(result.checked, 0);
  let stopped = false;
  await assert.rejects(searchPatientSends("org", ip, () => {
    if (stopped) throw Error("Stopped");
  }, async () => {
    stopped = true;
    return { ok: true, data: [] };
  }), /Stopped/);
  await assert.rejects(searchPatientSends("org", ip, () => {}, async () => ({ ok: false })));
});
