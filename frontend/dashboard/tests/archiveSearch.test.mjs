import test from "node:test";
import assert from "node:assert/strict";
import {
  archiveQuery,
  repeatedValues,
  searchArchive,
} from "../src/archiveSearch.ts";

const now = new Date(2026, 11, 19, 12);
const query = (text, previous) => archiveQuery(text, previous, now);

test("search exact IP number across retained WATI files", () => {
  const ip = query("When was IP999001 sent? Check the PDF");
  assert.equal(ip.op, "ip");
  assert.equal(ip.term, "IP999001");
  assert.equal(ip.since, undefined);
  assert.equal(query("show Gemini for IP Report today"), undefined);
  assert.equal(query("who used WATI for 919876543210"), undefined);
});
test("PCV comparison, equality, grouping and previous calendar week", () => {
  const pcv = query(
    "patient list who has the Packed Cell Volume value above 30%",
  );
  assert.equal(pcv.term, "packed cell volume");
  assert.equal(pcv.value, 30);
  assert.equal(pcv.op, "gt");
  assert.equal(query("PCV value 31.5 L").value, 31.5);
  const same = query("who had the same value last month", pcv);
  assert.equal(same.op, "group");
  assert.equal(same.since, +new Date(2026, 10, 1));
  const urine = query(
    "patient and patient phone of who has the Patients with urine glucose negative last week",
  );
  assert.equal(urine.op, "negative");
  assert.equal(urine.term, "urine glucose");
  assert.equal(urine.since, +new Date(2026, 11, 7));
  assert.equal(urine.until, +new Date(2026, 11, 14));
  assert.equal(query('find "Lab result" in videos').term, "lab result");
  assert.equal(query('patients with "bilirubin" below 1').op, "lt");
});
test("repeated lab values require distinct IP numbers", () => {
  const items = [
    { ip: "IP1111", value: "31.5" },
    { ip: "IP1111", value: "31.5" },
    { ip: "", value: "31.5" },
  ];
  assert.deepEqual(repeatedValues(items), []);
  assert.equal(
    repeatedValues([...items, { ip: "IP2222", value: "31.5" }]).length,
    3,
  );
});
test("archive follows every page and counts incomplete documents", async () => {
  const orig = global.fetch;
  const calls = [];
  global.fetch = async (url, init) => {
    assert.equal(url, "/api/v1/organizations/org/wati/documents");
    calls.push(JSON.parse(init.body));
    return Response.json({
      checked: 32,
      incomplete: 1,
      items: [{ id: String(calls.length) }],
      next: calls.length === 1 ? "next" : null,
    });
  };
  try {
    const result = await searchArchive(
      "org",
      "csrf",
      query("show archived WATI files"),
      () => {},
      () => {},
    );
    assert.equal(result.items.length, 2);
    assert.equal(result.incomplete, 2);
    assert.equal(calls[1].before, "next");
  } finally {
    global.fetch = orig;
  }
});

test("patient identifiers and full names take precedence over browsing", () => {
  for (const [question, op, term] of [
    ["Search archived WATI documents", "all", "*"],
    ["Show all archived WATI files for today", "all", "*"],
    ["List patients today", "patients", "*"],
    ["Show patient data last week", "patients", "*"],
    ["Patient data for Sam Example", "name", "sam example"],
    ["List archived reports for patient name Sam Example", "name", "sam example"],
    ['Patient named "Sam Example" for last month', "name", "sam example"],
    ["Find patient name Sam Example archive", "name", "sam example"],
    ["Check patient IP No. 999001", "ip", "IP999001"],
    ["Check UHID number AB-01234", "uhid", "AB-01234"],
    ["Patient mobile +91 90000 12345", "phone", "919000012345"],
    ["Patient data check", "clarify", ""],
    ["Patient name", "clarify", ""],
    ["IP no 123", "clarify", ""],
    ["List archived files for patient IP12345 and IP12346", "clarify", ""],
  ]) {
    const result = query(question);
    assert.deepEqual([result?.op, result?.term], [op,term], question);
  }
});

test("lab aliases, thresholds and follow-ups retain the right scope", () => {
  const first = query("Patients with haemoglobin below 10.5 last month");
  assert.deepEqual([first.op, first.term, first.value], ["lt","hemoglobin",10.5]);
  const changed = query("what about above 12?", first);
  assert.deepEqual(changed, {...first, op: "gt", value: 12});
  const yesterday = query("and yesterday?", changed);
  assert.deepEqual(yesterday, query("HB above 12 yesterday"));
  assert.deepEqual(query("all dates", yesterday), query("Hgb above 12"));
  const grouped = query("Which patients have the same PCV value last month?");
  assert.deepEqual(query("same value?", grouped), grouped);
  assert.equal(grouped.op, "group");
  assert.equal(grouped.since, first.since);
  assert.equal(query("HbA1c ≥ 7").term, "hba1c");
  assert.equal(query("HbA1c ≥ 7").op, "gte");
  assert.equal(query("patient list with creatinine above 1.5")?.op, "gt");
  assert.equal(query("patients with creatinine above 1.5").term, "creatinine");
});

test("patient-specific lab questions keep the identity and date without treating phone numbers as identity", () => {
  const ip = query("IP999001 last week");
  const pcv = query("What was their PCV?", ip);
  assert.deepEqual(pcv.patient, {op:"ip", term:"IP999001"});
  assert.deepEqual(pcv, query("What was the PCV for IP999001 last week?"));
  assert.deepEqual(query("above 30?",pcv),query("IP999001 PCV above 30 last week"));
  assert.deepEqual(query("patients with PCV above 30",pcv),query("patients with PCV above 30"));
  assert.deepEqual(query("patient name Sam Example Hb below 11").patient, {op:"name",term:"sam example"});
  assert.deepEqual(query("HbA1c for UHID AB-12345").patient,{op:"uhid",term:"AB-12345"});
  assert.equal(query("patient phone 9000012345 PCV above 30").op,"clarify");
  assert.equal(query("IP999001 PCV above 30 and below 40").op,"clarify");
  assert.equal(query("patients with Hb and PCV above 30").op,"clarify");
});

test("unresolved patient references do not broaden to a lab search across all reports", () => {
  const number = query("Patient phone 9000012345");
  for (const q of ["PCV for Sam Example", "What is her Hb?", "PCV for this patient"])
    assert.equal(query(q).op, "clarify");
  assert.equal(query("What was their Hb?",number).op,"clarify");
  assert.equal(query("UHID is ID-12345").term, "ID-12345");
  assert.equal(query("IP number is 999001").term, "IP999001");
});
