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
