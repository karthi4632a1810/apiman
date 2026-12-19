export function phrases(text: string) {
  const result: string[] = [];
  let line = "";
  for (const word of text.trim().split(/\s+/u)) {
    const pieces = Array.from(word);
    if (
      line &&
      (line.length + word.length > 83 || /[.!?。！？]$/u.test(line))
    ) {
      result.push(line);
      line = "";
    }
    for (let i = 0; i + 76 < pieces.length; i += 76)
      result.push(pieces.slice(i, i + 76).join(""));
    line +=
      (line ? " " : "") +
      pieces
        .slice(Math.max(0, Math.ceil(pieces.length / 76) - 1) * 76)
        .join("");
  }
  if (line) result.push(line);
  return result;
}

type Obj = Record<string, unknown>;
const obj = (x: unknown): Obj =>
  x && typeof x === "object" && !Array.isArray(x) ? (x as Obj) : {};
const list = (x: unknown): unknown[] => (Array.isArray(x) ? x : []);
const value = (x: unknown) =>
  typeof x === "string" || typeof x === "number" ? String(x) : "";
function content(x: unknown): string {
  if (Array.isArray(x)) return x.map(content).filter(Boolean).join("\n");
  const o = obj(x);
  return o.thought === true
    ? ""
    : value(x) || value(o.text) || contentParts(o.parts);
}
function contentParts(x: unknown) {
  return list(x).map(content).filter(Boolean).join("\n");
}

export function callSections(exchange: Obj, provider: string) {
  const req = obj(exchange.request),
    body = obj(req.body),
    query = obj(req.query),
    response = obj(exchange.response);
  const sections: { label: string; text: string }[] = [];
  function add(label: string, data: unknown) {
    if (data == null || data === "") return;
    sections.push({
      label,
      text: value(data) || JSON.stringify(data, null, 2),
    });
  }
  if (provider === "wati") {
    add("Template body", req.templateBody);
    add(
      "Message",
      query.messageText ??
        query.messagetext ??
        query.message ??
        body.messageText ??
        body.message,
    );
    add("Attachment", req.attachment ?? query.fileUrl);
    const recipients = list(body.receivers ?? body.recipients ?? body.items);
    const batch = recipients.length ? recipients : [body];
    if (batch.length > 20)
      add(
        "Batch",
        "Showing the first 20 recipients. See Request JSON for the complete captured list.",
      );
    for (const item of batch.slice(0, 20)) {
      const rec = obj(item);
      add(
        "Recipient",
        rec.whatsappNumber ??
          rec.whatsapp_number ??
          rec.phone ??
          query.whatsappNumber ??
          query.whatsappnumber ??
          query.phone ??
          req.target,
      );
      const parameters =
        rec.parameters ??
        rec.customParams ??
        rec.custom_params ??
        body.parameters ??
        body.customParams;
      const fields = new Map<string, string>();
      list(parameters).forEach((p, i) => {
        const param = obj(p),
          v = value(param.value ?? param.text ?? p);
        const name = value(param.name ?? param.key);
        if (name && name !== "[hidden]") fields.set(name, v);
        fields.set(String(i + 1), v);
      });
      for (const [key, v] of Object.entries(obj(parameters)))
        fields.set(key, value(v));
      if (typeof req.templateBody === "string" && fields.size) {
        let remaining = 8192;
        add(
          "Message preview",
          req.templateBody.replace(/{{\s*([^{}]+?)\s*}}/g, (token, key) => {
            const replacement = fields.get(key) ?? token;
            remaining -= replacement.length;
            return remaining >= 0 ? replacement : token;
          }),
        );
      }
      add("Parameters", parameters);
    }
    add("WATI reply", exchange.response);
  } else {
    add(
      "System",
      content(body.systemInstruction ?? body.system_instruction ?? body.system),
    );
    for (const item of list(body.contents ?? body.messages)) {
      const m = obj(item);
      add(value(m.role) || "Input", content(m.content ?? m.parts));
    }
    add("Input", content(body.prompt ?? body.input ?? body.text));
    for (const item of list(response.candidates ?? response.choices)) {
      const c = obj(item);
      add("Reply", content(c.content ?? obj(c.message).content ?? c.text));
      add("Finish reason", c.finishReason ?? c.finish_reason);
    }
    add(
      exchange.streamed ? "Streamed reply" : "Reply",
      content(
        response.text ??
          response.output_text ??
          response.translated_text ??
          response.content ??
          response.transcript ??
          obj(response.message).content,
      ),
    );
    add("Usage", response.usageMetadata ?? response.usage);
    add("Provider error", response.error);
  }
  return sections;
}
export function modelName(exchange: Obj | undefined, path: string) {
  return (
    value(obj(obj(exchange?.request).body).model) ||
    path.match(/models\/([^:/?]+)/)?.[1] ||
    value(obj(exchange?.response).model)
  );
}
