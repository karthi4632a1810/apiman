import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  DEFAULT_APP_NAME,
  DEFAULT_APP_PASSWORD,
  SERVICE_DOCS,
  buildCodeExample,
  buildGatewayEndpointUrl,
} from "../src/apiDocs.ts";
import { generateAllServicesPdfDoc, generateServicePdfDoc } from "../src/docsPdf.ts";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "../../..");

test("SERVICE_DOCS covers every APIMAN service and all 124 WATI operations", () => {
  const slugs = SERVICE_DOCS.map((s) => s.slug);
  assert.deepEqual(slugs, ["wati", "sarvam", "openrouter", "gemini", "groq", "unified"]);

  const watiRs = fs.readFileSync(path.join(repoRoot, "crates/shared/src/wati.rs"), "utf8");
  const rustOpIds = Array.from(watiRs.matchAll(/operation!\("([^"]+)"/g), (m) => m[1]);
  const watiDoc = SERVICE_DOCS.find((s) => s.slug === "wati");
  assert.ok(watiDoc);
  assert.equal(watiDoc.endpoints.length, rustOpIds.length);
  assert.deepEqual(
    watiDoc.endpoints.map((e) => e.id),
    rustOpIds,
  );
});

test("app-scoped service routes use <APPNAME> in URL and <APP-PASSWORD> in Authorization header", () => {
  const origin = "https://apiman.mapims.edu.in";
  for (const service of SERVICE_DOCS.filter((s) => s.authMode === "app_password")) {
    const endpoint = service.endpoints[0];
    const url = buildGatewayEndpointUrl(origin, service, endpoint);
    assert.ok(url.includes(`/${service.slug}/${DEFAULT_APP_NAME}/api/`), url);

    for (const lang of ["curl", "javascript", "python"]) {
      const code = buildCodeExample(origin, service, endpoint, lang);
      assert.ok(code.includes(DEFAULT_APP_NAME), `${service.slug} ${lang} missing <APPNAME>`);
      assert.ok(
        code.includes(`Bearer ${DEFAULT_APP_PASSWORD}`),
        `${service.slug} ${lang} missing Bearer <APP-PASSWORD>`,
      );
    }
  }
});

test("Python literal conversion renders True/False/None cleanly", () => {
  const openrouter = SERVICE_DOCS.find((s) => s.slug === "openrouter");
  assert.ok(openrouter);
  const streamEp = openrouter.endpoints.find((e) => e.id === "openrouter-stream");
  assert.ok(streamEp);
  const py = buildCodeExample("https://apiman.mapims.edu.in", openrouter, streamEp, "python");
  assert.match(py, /"stream": True/);
  assert.match(py, /stream=True/);
});

test("per-service and combined PDF generators output valid multi-page PDF documents", async () => {
  for (const service of SERVICE_DOCS) {
    const doc = await generateServicePdfDoc(service, {
      origin: "https://apiman.mapims.edu.in",
    });
    const out = doc.output("arraybuffer");
    const header = new TextDecoder().decode(out.slice(0, 5));
    assert.equal(header, "%PDF-", `${service.slug} PDF header mismatch`);
    assert.ok(doc.getNumberOfPages() >= 1);
  }

  const allDoc = await generateAllServicesPdfDoc(SERVICE_DOCS, {
    origin: "https://apiman.mapims.edu.in",
  });
  const allHeader = new TextDecoder().decode(allDoc.output("arraybuffer").slice(0, 5));
  assert.equal(allHeader, "%PDF-");
  assert.ok(allDoc.getNumberOfPages() >= SERVICE_DOCS.length);
});
