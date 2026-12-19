export type Turn = { id: string; at: number; question: string; answer: string };
export type Recall = {
  since?: number;
  until?: number;
  number?: string;
  phone: boolean;
  topic?: string;
};

export function recallQuery(
  question: string,
  now = new Date(),
): Recall | undefined {
  const q = question.trim().toLowerCase();
  const phone = /\b(number|phone|mobile|contact)\b/.test(q);
  const number = q.match(/\+?\d[\d -]{5,}\d/)?.[0].replace(/\D/g, "");
  if (
    !/\b(remember|recall|discussed|discuss|conversation|conversations|chatted|spoke|talked|talk about|chat history|asked|i ask|we talk|we discussed|my questions|previous chat|last chat)\b/.test(
      q,
    ) &&
    !(
      phone &&
      /that number|which number was|last number|whose number was/.test(q)
    )
  )
    return;
  const result: Recall = { phone: phone || !!number, number };
  const y = now.getFullYear(),
    m = now.getMonth(),
    d = now.getDate();
  const span = (a: Date, b: Date) => {
    result.since = +a;
    result.until = +b;
  };
  if (/last last month|two months ago|2 months ago|month before last/.test(q))
    span(new Date(y, m - 2, 1), new Date(y, m - 1, 1));
  else if (/last month|previous month/.test(q))
    span(new Date(y, m - 1, 1), new Date(y, m, 1));
  else if (/this month/.test(q)) span(new Date(y, m, 1), new Date(y, m + 1, 1));
  else if (/last week/.test(q)) {
    const monday = d - ((now.getDay() + 6) % 7);
    span(new Date(y, m, monday - 7), new Date(y, m, monday));
  } else if (/today|yesterday|morning|afternoon|evening|last night/.test(q)) {
    const date = d - Number(/yesterday|last night/.test(q));
    const hours = q.includes("morning")
      ? [0, 12]
      : q.includes("afternoon")
        ? [12, 17]
        : /evening|last night/.test(q)
          ? [17, 24]
          : [0, 24];
    span(new Date(y, m, date, hours[0]), new Date(y, m, date, hours[1]));
  }
  const quoted = q.match(/["“]([^"”]+)["”]/)?.[1];
  result.topic =
    quoted ?? q.match(/\b(wati|gemini|groq|sarvam|webhook|analytics)\b/)?.[1];
  return result;
}
export function relevant(turn: Turn, query: Recall) {
  const text = turn.question;
  const phones = text.match(/\+?\d[\d -]{5,}\d/g) ?? [];
  return (
    (!query.since || turn.at >= query.since) &&
    (!query.until || turn.at < query.until) &&
    (!query.phone ||
      phones.some(
        (n) => !query.number || n.replace(/\D/g, "").includes(query.number),
      )) &&
    (!query.topic || text.toLowerCase().includes(query.topic))
  );
}
export function recollect(turns: Turn[], query: Recall, more: boolean) {
  if (!turns.length)
    return "I couldn’t find a matching saved conversation. I can only recall chats saved after memory was enabled.";
  const when = (t: Turn) =>
    new Date(t.at).toLocaleString(undefined, {
      dateStyle: "medium",
      timeStyle: "short",
    });
  const first = turns[0];
  if (query.phone) {
    return (
      "Here’s the most recent matching conversation I found. On " +
      when(first) +
      ", you asked “" +
      first.question +
      "”\n\nI replied, “" +
      first.answer +
      "”\n\nThat history alone can’t confirm who owns a number."
    );
  }
  return (
    (turns.length === 1
      ? "Here’s what we discussed."
      : more
        ? "Here are the five most recent matches."
        : "Here’s what you asked me.") +
    "\n\n" +
    turns
      .slice(0, 5)
      .map(
        (t) =>
          when(t) +
          "\n“" +
          t.question +
          "”" +
          (turns.length === 1 ? "\n" + t.answer : ""),
      )
      .join("\n\n")
  );
}
export function safeTurn(q: string, answer: string) {
  const text = q + " " + answer;
  return (
    !/\bbearer\s+\S+|\bapm_\w+|(?:password|api[_ -]?key|secret|access[_ -]?token)\s*(?:is|:|=)\s*\S+/i.test(
      text,
    ) &&
    new TextEncoder().encode(JSON.stringify({ question: q, answer })).length <
      9000
  );
}
