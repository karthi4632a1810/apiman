import { useEffect, useRef, useState } from "react";
import {
  relevant,
  recollect,
  safeTurn,
  type Turn,
  type Recall,
} from "./assistantMemory";

type Message = { user: boolean; text: string; at: number };
type Page = { items: Turn[]; more: boolean };
export function useAssistantMemory(
  org: string,
  user: string,
  csrf: string,
  open: boolean,
) {
  const key = "apiman-memory:" + org + ":" + user;
  const [enabled, setEnabled] = useState(
    () => localStorage.getItem(key) !== "off",
  );
  const [warning, warn] = useState("");
  const [messages, setMessages] = useState<Message[]>([]);
  const queue = useRef(Promise.resolve());
  const loaded = useRef(false);
  const generation = useRef(0);
  const turns = useRef<Turn[]>([]);
  async function request(payload: object) {
    const response = await fetch(
      "/api/v1/organizations/" + org + "/assistant/memory",
      {
        method: "POST",
        credentials: "same-origin",
        cache: "no-store",
        redirect: "error",
        signal: AbortSignal.timeout(8000),
        headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf },
        body: JSON.stringify(payload),
      },
    );
    if (!response.ok) throw Error("Memory unavailable");
    return await response.json();
  }
  function add(text: string, user = false) {
    setMessages((log) => [...log.slice(-59), { text, user, at: Date.now() }]);
  }
  function save(question: string, answer: string) {
    if (!enabled) return;
    if (!safeTurn(question, answer)) {
      warn(
        "This exchange wasn’t saved because it may contain credentials or is too long.",
      );
      return;
    }
    const at = Date.now();
    turns.current = [
      { id: String(at), at, question, answer },
      ...turns.current,
    ].slice(0, 30);
    queue.current = queue.current
      .then(async () => {
        const reply = await request({ action: "save", question, answer });
        if (!reply.saved) throw Error();
      })
      .catch(() =>
        warn("Couldn’t save this exchange. It’s still in this tab."),
      );
  }
  useEffect(() => {
    if (!open || !enabled || loaded.current) return;
    const version = generation.current;
    let current = true;
    request({ action: "read" })
      .then((page: Page) => {
        if (!current || generation.current !== version) return;
        loaded.current = true;
        const recent = page.items ?? [];
        const past = recent
          .slice()
          .reverse()
          .flatMap((t) => [
            { text: t.question, user: true, at: t.at },
            { text: t.answer, user: false, at: t.at },
          ]);
        setMessages((log) => [...past, ...log].slice(-60));
        turns.current = [...turns.current, ...recent].slice(0, 30);
      })
      .catch(() => {
        if (current)
          warn("Saved chats couldn’t be loaded. You can still chat here.");
      });
    return () => {
      current = false;
    };
  }, [open, enabled, csrf]);
  async function recall(query: Recall, check: () => void) {
    if (!enabled)
      return "Memory is paused. Turn it on to search saved conversations.";
    await queue.current;
    check();
    const found: Turn[] = [];
    let before: string | undefined;
    try {
      do {
        const page: Page = await request({
          action: "read",
          before,
          since: query.since,
          until: query.until,
        });
        check();
        found.push(...page.items.filter((t) => relevant(t, query)));
        before = page.more ? page.items.at(-1)?.id : undefined;
      } while (before && found.length < (query.phone ? 1 : 6));
    } catch {
      check();
      return (
        "I couldn’t reach saved history. " +
        recollect(
          turns.current.filter((t) => relevant(t, query)),
          query,
          false,
        )
      );
    }
    return recollect(found, query, found.length > 5);
  }
  async function clear() {
    generation.current++;
    loaded.current = true;
    setMessages([]);
    turns.current = [];
    warn("");
    queue.current = queue.current
      .then(async () => {
        const result = await request({ action: "clear" });
        if (!result.cleared) throw Error();
      })
      .catch(() =>
        warn(
          "Saved conversations could not be deleted. Please try clearing again.",
        ),
      );
    await queue.current;
  }
  function toggle() {
    localStorage.setItem(key, enabled ? "off" : "on");
    setEnabled(!enabled);
    warn("");
  }
  return { messages, enabled, warning, add, save, recall, clear, toggle };
}
