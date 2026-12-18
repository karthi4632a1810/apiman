import {
  DEFAULT_APP_NAME,
  DEFAULT_APP_PASSWORD,
  buildCodeExample,
  buildGatewayEndpointUrl,
  type DocEndpoint,
  type ServiceDocSpec,
} from "./apiDocs.ts";

export type PdfExportOptions = {
  origin: string;
  appName?: string;
  appPassword?: string;
};

type JsPdfInstance = import("jspdf").jsPDF;

const PAGE_W = 210;
const PAGE_H = 297;
const MARGIN = 14;
const CONTENT_W = PAGE_W - MARGIN * 2;
const BOTTOM_LIMIT = PAGE_H - 16;

const CRIMSON: [number, number, number] = [220, 20, 60];
const TEAL: [number, number, number] = [13, 122, 110];
const DARK_SLATE: [number, number, number] = [16, 21, 34];
const MUTED_SLATE: [number, number, number] = [92, 102, 126];
const CODE_BG: [number, number, number] = [17, 22, 34];
const CODE_FG: [number, number, number] = [159, 233, 214];
const PANEL_BG: [number, number, number] = [245, 247, 251];
const BORDER_COLOR: [number, number, number] = [218, 224, 235];

function toPdfSafeText(input: string): string {
  const normalized = input
    .replaceAll("—", "--")
    .replaceAll("–", "-")
    .replaceAll("→", "->")
    .replaceAll("·", "|")
    .replaceAll("“", '"')
    .replaceAll("”", '"')
    .replaceAll("’", "'");
  let out = "";
  for (const ch of normalized) {
    const code = ch.codePointAt(0) ?? 0;
    if (code <= 0xff) {
      out += ch;
    } else if (code <= 0xffff) {
      out += `\\u${code.toString(16).padStart(4, "0")}`;
    } else {
      out += "?";
    }
  }
  return out;
}

function methodColor(method: DocEndpoint["method"]): [number, number, number] {
  switch (method) {
    case "GET":
      return [13, 122, 110];
    case "POST":
      return [220, 20, 60];
    case "PUT":
    case "PATCH":
      return [180, 83, 9];
    case "DELETE":
      return [185, 28, 28];
  }
}

class PdfCursor {
  doc: JsPdfInstance;
  y = MARGIN;

  constructor(doc: JsPdfInstance) {
    this.doc = doc;
  }

  ensureSpace(neededMm: number) {
    if (this.y + neededMm > BOTTOM_LIMIT) {
      this.doc.addPage();
      this.y = MARGIN;
    }
  }

  drawBanner(title: string, subtitle: string, meta: string) {
    this.doc.setFillColor(...DARK_SLATE);
    this.doc.roundedRect(MARGIN, this.y, CONTENT_W, 28, 3, 3, "F");
    this.doc.setFillColor(...CRIMSON);
    this.doc.rect(MARGIN, this.y, 4, 28, "F");
    this.doc.setFillColor(...TEAL);
    this.doc.rect(MARGIN + 4, this.y + 26.5, CONTENT_W - 4, 1.5, "F");

    this.doc.setTextColor(255, 255, 255);
    this.doc.setFont("helvetica", "bold");
    this.doc.setFontSize(15);
    this.doc.text(toPdfSafeText(title), MARGIN + 9, this.y + 10);

    this.doc.setFont("helvetica", "normal");
    this.doc.setFontSize(9.5);
    this.doc.setTextColor(200, 210, 228);
    this.doc.text(toPdfSafeText(subtitle), MARGIN + 9, this.y + 17);

    this.doc.setFontSize(8.5);
    this.doc.setTextColor(94, 234, 212);
    this.doc.text(toPdfSafeText(meta), MARGIN + 9, this.y + 23);

    this.y += 34;
  }

  drawSectionTitle(title: string) {
    this.ensureSpace(12);
    this.doc.setFont("helvetica", "bold");
    this.doc.setFontSize(11.5);
    this.doc.setTextColor(...DARK_SLATE);
    this.doc.text(toPdfSafeText(title), MARGIN, this.y);
    this.doc.setDrawColor(...TEAL);
    this.doc.setLineWidth(0.5);
    this.doc.line(MARGIN, this.y + 2, MARGIN + 34, this.y + 2);
    this.y += 7;
  }

  drawParagraph(text: string, fontSize = 9, color = DARK_SLATE) {
    this.doc.setFont("helvetica", "normal");
    this.doc.setFontSize(fontSize);
    this.doc.setTextColor(...color);
    const lines = this.doc.splitTextToSize(toPdfSafeText(text), CONTENT_W) as string[];
    const lineH = fontSize * 0.45;
    for (const line of lines) {
      this.ensureSpace(lineH + 2);
      this.doc.text(line, MARGIN, this.y);
      this.y += lineH;
    }
    this.y += 2;
  }

  drawCalloutBox(title: string, rows: Array<{ label: string; value: string }>) {
    const wrappedRows = rows.map((r) => ({
      label: toPdfSafeText(r.label),
      lines: this.doc.splitTextToSize(toPdfSafeText(r.value), CONTENT_W - 10) as string[],
    }));
    const height =
      10 +
      wrappedRows.reduce((acc, row) => acc + 4.5 + row.lines.length * 4.2 + 2, 0);
    this.ensureSpace(Math.min(height, 75));

    this.doc.setFillColor(...PANEL_BG);
    this.doc.setDrawColor(...BORDER_COLOR);
    this.doc.roundedRect(MARGIN, this.y, CONTENT_W, height, 2, 2, "FD");

    let cy = this.y + 6;
    this.doc.setFont("helvetica", "bold");
    this.doc.setFontSize(9.5);
    this.doc.setTextColor(...CRIMSON);
    this.doc.text(toPdfSafeText(title), MARGIN + 4, cy);
    cy += 5.5;

    for (const row of wrappedRows) {
      this.doc.setFont("helvetica", "bold");
      this.doc.setFontSize(8.5);
      this.doc.setTextColor(...DARK_SLATE);
      this.doc.text(row.label, MARGIN + 4, cy);
      cy += 4;
      this.doc.setFont("courier", "normal");
      this.doc.setFontSize(8);
      this.doc.setTextColor(...TEAL);
      for (const line of row.lines) {
        this.doc.text(line, MARGIN + 4, cy);
        cy += 4.2;
      }
      cy += 1.5;
    }

    this.y += height + 4;
  }

  drawCodeBlock(label: string, code: string) {
    this.doc.setFont("courier", "normal");
    this.doc.setFontSize(7.6);
    const rawLines = toPdfSafeText(code).split("\n");
    const wrapped: string[] = [];
    for (const rawLine of rawLines) {
      const chunks = this.doc.splitTextToSize(rawLine || " ", CONTENT_W - 8) as string[];
      wrapped.push(...chunks);
    }

    const lineH = 3.7;
    const headerH = 6.5;
    let index = 0;
    while (index < wrapped.length) {
      const avail = BOTTOM_LIMIT - this.y - 6;
      const maxLines = Math.max(4, Math.floor((avail - headerH) / lineH));
      if (avail < headerH + lineH * 3) {
        this.doc.addPage();
        this.y = MARGIN;
        continue;
      }
      const slice = wrapped.slice(index, index + maxLines);
      const boxH = headerH + slice.length * lineH + 3;

      this.doc.setFillColor(...CODE_BG);
      this.doc.roundedRect(MARGIN, this.y, CONTENT_W, boxH, 2, 2, "F");

      this.doc.setFont("helvetica", "bold");
      this.doc.setFontSize(7.5);
      this.doc.setTextColor(148, 163, 184);
      const suffix = index > 0 ? " (cont.)" : "";
      this.doc.text(toPdfSafeText(`${label}${suffix}`), MARGIN + 4, this.y + 4.5);

      this.doc.setFont("courier", "normal");
      this.doc.setFontSize(7.6);
      this.doc.setTextColor(...CODE_FG);
      let cy = this.y + headerH + 2;
      for (const line of slice) {
        this.doc.text(line, MARGIN + 4, cy);
        cy += lineH;
      }
      this.y += boxH + 3;
      index += slice.length;
    }
  }

  drawEndpointEntry(
    endpoint: DocEndpoint,
    url: string,
    includeExamples: boolean,
    origin: string,
    service: ServiceDocSpec,
    appName: string,
    appPassword: string,
  ) {
    const urlLines = this.doc.splitTextToSize(toPdfSafeText(url), CONTENT_W - 22) as string[];
    const descLines = this.doc.splitTextToSize(
      toPdfSafeText(endpoint.description),
      CONTENT_W - 6,
    ) as string[];
    const minNeeded = 12 + urlLines.length * 4 + descLines.length * 4;
    this.ensureSpace(Math.min(minNeeded + 6, 48));

    // Method badge
    const [r, g, b] = methodColor(endpoint.method);
    this.doc.setFillColor(r, g, b);
    this.doc.roundedRect(MARGIN, this.y - 3.3, 16, 4.8, 1, 1, "F");
    this.doc.setFont("helvetica", "bold");
    this.doc.setFontSize(7.5);
    this.doc.setTextColor(255, 255, 255);
    this.doc.text(endpoint.method, MARGIN + 8, this.y, { align: "center" });

    // Title + group
    this.doc.setFont("helvetica", "bold");
    this.doc.setFontSize(9.5);
    this.doc.setTextColor(...DARK_SLATE);
    this.doc.text(toPdfSafeText(`${endpoint.name}  [${endpoint.group}]`), MARGIN + 19, this.y);
    this.y += 4.8;

    // URL
    this.doc.setFont("courier", "bold");
    this.doc.setFontSize(8);
    this.doc.setTextColor(...TEAL);
    for (const line of urlLines) {
      this.ensureSpace(5);
      this.doc.text(line, MARGIN + 2, this.y);
      this.y += 3.9;
    }

    // Description
    this.doc.setFont("helvetica", "normal");
    this.doc.setFontSize(8.3);
    this.doc.setTextColor(...MUTED_SLATE);
    for (const line of descLines) {
      this.ensureSpace(4.5);
      this.doc.text(line, MARGIN + 2, this.y);
      this.y += 3.8;
    }

    if (endpoint.multipartHint) {
      this.drawParagraph(`Multipart form fields: ${endpoint.multipartHint}`, 8, DARK_SLATE);
    }

    if (includeExamples) {
      this.y += 1.5;
      this.drawCodeBlock(
        "cURL",
        buildCodeExample(origin, service, endpoint, "curl", appName, appPassword),
      );
      this.drawCodeBlock(
        "JavaScript (fetch)",
        buildCodeExample(origin, service, endpoint, "javascript", appName, appPassword),
      );
      this.drawCodeBlock(
        "Python (requests)",
        buildCodeExample(origin, service, endpoint, "python", appName, appPassword),
      );
    } else if (endpoint.body !== undefined) {
      this.y += 1;
      this.drawCodeBlock("Request JSON Body", JSON.stringify(endpoint.body, null, 2));
    }

    this.doc.setDrawColor(...BORDER_COLOR);
    this.doc.setLineWidth(0.25);
    this.doc.line(MARGIN, this.y, PAGE_W - MARGIN, this.y);
    this.y += 5;
  }
}

function renderServiceSection(
  cursor: PdfCursor,
  service: ServiceDocSpec,
  options: PdfExportOptions,
) {
  const origin = options.origin;
  const appName = options.appName ?? DEFAULT_APP_NAME;
  const appPassword = options.appPassword ?? DEFAULT_APP_PASSWORD;

  cursor.drawBanner(
    `APIMAN | ${service.name} API Reference`,
    service.tagline,
    `${service.category} | Gateway Origin: ${origin}`,
  );

  cursor.drawSectionTitle("Authentication & Gateway Route");
  cursor.drawParagraph(service.authSummary, 9);

  cursor.drawCalloutBox(
    service.authMode === "app_password"
      ? "Application Credentials (<APPNAME> & <APP-PASSWORD>)"
      : "Scoped Organization API Key (apm_...)",
    [
      {
        label: "Gateway Base URL Pattern",
        value:
          service.authMode === "app_password"
            ? `${origin.replace(/\/+$/, "")}${service.gatewayBaseTemplate.replace("<APPNAME>", appName)}`
            : `${origin.replace(/\/+$/, "")}${service.gatewayBaseTemplate}`,
      },
      {
        label: "Authorization Header",
        value:
          service.authMode === "app_password"
            ? `Authorization: Bearer ${appPassword}`
            : "Authorization: Bearer <APIMAN_API_KEY>",
      },
      {
        label: "Upstream Base URL",
        value: service.upstreamBaseUrl,
      },
    ],
  );

  cursor.drawSectionTitle("Headers & Gateway Behavior");
  for (const h of service.headers) {
    cursor.drawParagraph(
      `${h.name}: ${h.value} (${h.required ? "Required" : "Optional"}) -- ${h.note}`,
      8.5,
    );
  }
  for (const note of service.rateLimitNotes) {
    cursor.drawParagraph(`* ${note}`, 8.5, MUTED_SLATE);
  }

  // For WATI (124 endpoints), include quickstart multi-language examples up front,
  // then list all 124 endpoints cleanly with URL + sample payload.
  const isLargeCatalog = service.endpoints.length > 12;
  if (isLargeCatalog) {
    cursor.drawSectionTitle("Quickstart Code Examples (<APPNAME> & <APP-PASSWORD>)");
    for (const featured of service.endpoints.slice(0, 2)) {
      cursor.drawParagraph(`${featured.name} (${featured.method} ${featured.path})`, 9.2);
      cursor.drawCodeBlock(
        "cURL",
        buildCodeExample(origin, service, featured, "curl", appName, appPassword),
      );
      cursor.drawCodeBlock(
        "JavaScript (fetch)",
        buildCodeExample(origin, service, featured, "javascript", appName, appPassword),
      );
      cursor.drawCodeBlock(
        "Python (requests)",
        buildCodeExample(origin, service, featured, "python", appName, appPassword),
      );
    }
  }

  cursor.drawSectionTitle(`Endpoints (${service.endpoints.length} total)`);
  for (const endpoint of service.endpoints) {
    const url = buildGatewayEndpointUrl(origin, service, endpoint, appName);
    cursor.drawEndpointEntry(
      endpoint,
      url,
      !isLargeCatalog,
      origin,
      service,
      appName,
      appPassword,
    );
  }
}

function finalizeFooters(doc: JsPdfInstance, label: string) {
  const pageCount = doc.getNumberOfPages();
  const stamp = new Date().toISOString().slice(0, 10);
  for (let i = 1; i <= pageCount; i += 1) {
    doc.setPage(i);
    doc.setFont("helvetica", "normal");
    doc.setFontSize(8);
    doc.setTextColor(...MUTED_SLATE);
    doc.text(toPdfSafeText(`APIMAN Docs | ${label} | ${stamp}`), MARGIN, PAGE_H - 8);
    doc.text(`Page ${i} of ${pageCount}`, PAGE_W - MARGIN, PAGE_H - 8, { align: "right" });
  }
}

export async function generateServicePdfDoc(
  service: ServiceDocSpec,
  options: PdfExportOptions,
): Promise<JsPdfInstance> {
  const { jsPDF } = await import("jspdf");
  const doc = new jsPDF({ unit: "mm", format: "a4", orientation: "portrait" });
  const cursor = new PdfCursor(doc);
  renderServiceSection(cursor, service, options);
  finalizeFooters(doc, service.name);
  return doc;
}

export async function downloadServiceDocPdf(
  service: ServiceDocSpec,
  options: PdfExportOptions,
): Promise<void> {
  const doc = await generateServicePdfDoc(service, options);
  doc.save(`apiman-${service.slug}-api-docs.pdf`);
}

export async function generateAllServicesPdfDoc(
  services: ServiceDocSpec[],
  options: PdfExportOptions,
): Promise<JsPdfInstance> {
  const { jsPDF } = await import("jspdf");
  const doc = new jsPDF({ unit: "mm", format: "a4", orientation: "portrait" });
  const cursor = new PdfCursor(doc);
  services.forEach((service, idx) => {
    if (idx > 0) {
      doc.addPage();
      cursor.y = MARGIN;
    }
    renderServiceSection(cursor, service, options);
  });
  finalizeFooters(doc, "Complete API Reference");
  return doc;
}

export async function downloadAllServicesPdf(
  services: ServiceDocSpec[],
  options: PdfExportOptions,
): Promise<void> {
  const doc = await generateAllServicesPdfDoc(services, options);
  doc.save("apiman-all-services-api-docs.pdf");
}
