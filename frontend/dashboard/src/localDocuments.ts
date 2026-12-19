import { getDocument, GlobalWorkerOptions } from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
GlobalWorkerOptions.workerSrc = workerUrl;

// Only text and digests live in the current assistant session. Never follow file URLs.
export async function indexDocument(file: File) {
  if (file.size > 12 * 1024 * 1024) throw Error("File too large");
  const bytes = await file.arrayBuffer();
  const hash = await crypto.subtle.digest("SHA-256", bytes);
  const sha256 = Array.from(new Uint8Array(hash), (b) =>
    b.toString(16).padStart(2, "0"),
  ).join("");
  const job = getDocument({
    data: bytes,
    isEvalSupported: false,
    stopAtErrors: true,
  });
  try {
    const doc = await job.promise;
    if (doc.numPages > 100) throw Error("Too many pages");
    const pages: string[] = [];
    let size = 0;
    for (let i = 1; i <= doc.numPages; i++) {
      const page = await doc.getPage(i);
      const text = (await page.getTextContent()).items
        .map((item) => ("str" in item ? item.str : ""))
        .join(" ")
        .replace(/\s+/g, " ")
        .toLowerCase();
      size += text.length;
      if (size > 1000000) throw Error("Document too long");
      pages.push(text);
      page.cleanup();
    }
    if (!pages.join("").trim()) throw Error("No searchable text");
    return { name: file.name, sha256, pages };
  } finally {
    await job.destroy();
  }
}
