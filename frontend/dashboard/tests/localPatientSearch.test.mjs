import assert from "node:assert/strict";
import test from "node:test";
import { searchLocalPatients } from "../src/localPatientSearch.ts";

function pdf(name, ...lines) {
  return {
    name,
    sha256: "synthetic",
    lines,
    pages: lines.map((page) => page.join(" ").toLowerCase()),
  };
}

test("local PDFs return the first matching line per file with page and original case", () => {
  const files = [
    pdf("a.pdf", ["IP9990018"], ["IP No. 999001", "IP999001"]),
    pdf("b.pdf", ["IP ID: 999001"]),
    pdf("c.pdf", ["VIP999001", "ID: 999001", "IP999001A"]),
  ];
  assert.deepEqual(searchLocalPatients(files, { op: "ip", term: "IP999001" }), [
    { file: "a.pdf", page: 2, line: "IP No. 999001", value: "" },
    { file: "b.pdf", page: 1, line: "IP ID: 999001", value: "" },
  ]);
  const ids = [pdf("id.pdf", ["UHID AB-12345-X", "UHID Number: AB-12345"])];
  assert.equal(
    searchLocalPatients(ids, { op: "uhid", term: "ab-12345" })[0].line,
    "UHID Number: AB-12345",
  );
});

test("patient name searches only use labelled full words, generic browse requires a patient marker", () => {
  const files = [
    pdf("one.pdf", ["Patient Name: Janet Example Consultant: Jane Example"]),
    pdf("two.pdf", ["Patient Name", "JANE Example   Age: 20"]),
    pdf("three.pdf", ["Doctor: Jane Example"]),
    pdf("four.pdf", ["IP Number 12345"]),
    pdf("five.pdf", ["UHID: AB/12345"]),
    pdf("table.pdf", ["Patient Name Sample Person"]),
  ];
  assert.deepEqual(
    searchLocalPatients(files, { op: "name", term: "Jane Example" }),
    [
      {
        file: "two.pdf",
        page: 1,
        line: "Patient Name JANE Example",
        value: "",
      },
    ],
  );
  assert.deepEqual(
    searchLocalPatients(files, { op: "patients", term: "*" }).map(
      (hit) => hit.file,
    ),
    ["one.pdf", "two.pdf", "four.pdf", "five.pdf", "table.pdf"],
  );
  assert.equal(
    searchLocalPatients(files, { op: "name", term: "Sample Person" })[0].file,
    "table.pdf",
  );
  assert.equal(
    searchLocalPatients(files, { op: "text", term: "doctor: jane" })[0].file,
    "three.pdf",
  );
});

test("local results compare only the labelled value, never another row or a reference range", () => {
  const files = [
    pdf("split.pdf", ["PCV", "41 %"]),
    pdf("range.pdf", ["PCV 34.5 – 45.0", "PCV 29 L 34.5 - 45.0"]),
    pdf("result.pdf", ["1. Packed Cell Volume (PCV) 31.5 L % 34.5 - 45.0"]),
  ];
  const query = { op: "gt", term: "packed cell volume", value: 30 };
  assert.deepEqual(searchLocalPatients(files, query), [
    { file: "result.pdf", page: 1, line: files[2].lines[0][0], value: "31.5" },
  ]);
});

test("lab aliases, qualitative results and explicit tests work without the archive", () => {
  const files = [
    pdf("report.pdf", [
      "HbA1c 5.5%",
      "Haemoglobin (Hb) 12.1 g/dL",
      "Glucose (Urine) Neg Positive",
      "Bilirubin: 0.4",
    ]),
  ];
  const value = (term, op, value) =>
    searchLocalPatients(files, { term, op, value })[0]?.value;
  assert.equal(value("hemoglobin", "lte", 12.1), "12.1");
  assert.equal(value("hemoglobin", "lt", 12.1), undefined);
  assert.equal(value("hba1c", "eq", 5.5), "5.5");
  assert.equal(value("bilirubin", "gte", 0.4), "0.4");
  assert.equal(value("urine glucose", "negative"), "negative");
  assert.equal(value("urine glucose", "positive"), undefined);
  assert.equal(
    searchLocalPatients(files, { op: "text", term: "hemoglobin" })[0].line,
    "Haemoglobin (Hb) 12.1 g/dL",
  );
});

test("a patient filter requires the labelled identifier and the result in the same PDF", () => {
  const files = [
    pdf(
      "report.pdf",
      ["PCV 31.5"],
      ["IP999001 Patient Name: Jane Example", "UHID: AB-123", "IP No. 999001"],
    ),
    pdf("unlabelled.pdf", [
      "Doctor: Jane Example",
      "999001",
      "AB-123",
      "PCV 31.5",
    ]),
    pdf("other.pdf", [
      "IP9990018 UHID: AB-1234",
      "Patient: Janet Example",
      "PCV 31.5",
    ]),
    pdf("header.pdf", ["Patient Name: Jane Example", "IP999001 UHID AB-123"]),
  ];
  for (const patient of [
    { op: "name", term: "jane example" },
    { op: "ip", term: "IP999001" },
    { op: "uhid", term: "ab-123" },
  ]) {
    const query = { term: "packed cell volume", op: "gt", value: 30, patient };
    assert.deepEqual(searchLocalPatients(files, query), [
      { file: "report.pdf", page: 1, line: "PCV 31.5", value: "31.5" },
    ]);
    assert.deepEqual(
      searchLocalPatients(files, { op: "text", term: "pcv", patient }).map(
        (hit) => hit.file,
      ),
      ["report.pdf"],
    );
  }
});

test("patient results exclude conflicting fields on later pages or on the same line", () => {
  const files = [
    pdf(
      "encounters.pdf",
      ["Patient: Jane Example", "PCV 31"],
      ["IP999001 IP999002"],
    ),
    pdf("ids.pdf", [
      "Patient: Jane Example",
      "UHID: AB-123 | UHID: CD-234",
      "PCV 31",
    ]),
    pdf("names.pdf", [
      "IP999001",
      "Patient: Jane Example | Patient: Jamie Example",
      "PCV 31",
    ]),
    pdf(
      "mixed.pdf",
      ["Patient Name", "Jane Example", "IP999001", "PCV 31"],
      ["Patient Name: Jamie Example"],
    ),
  ];
  for (const patient of [
    { op: "name", term: "Jane Example" },
    { op: "ip", term: "IP999001" },
    { op: "uhid", term: "AB-123" },
  ])
    assert.deepEqual(
      searchLocalPatients(files, { op: "text", term: "pcv", patient }),
      [],
    );
});
