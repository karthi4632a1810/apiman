import { useEffect, useRef, useState } from "react";
import { Bot, Send, Volume2, VolumeX, X, MousePointer2 } from "lucide-react";
import type { OrganizationMembership } from "./auth";
import { preset, type Period } from "./analyticsTime";
import {
  type AnalyticsFilters,
  fetchAnalyticsSummary,
  fetchAnalyticsRequests,
  type RequestLogItem,
} from "./watiAnalytics";
import { providerSlugs } from "./providers";
import {
  documentMatch,
  summaryAnswer,
  type LocalPdf,
  describe,
  download,
  matches,
  searchTerms,
} from "./assistantReport";
import "./assistant.css";

const screens: Record<string, string> = {
  overview:
    "Application traffic counts gateway requests. Open an application to see its trends and calls.",
  applications: "Manage applications, service assignments and API keys here.",
  services: "Configure provider connections and inspect service usage here.",
  analytics:
    "Filter gateway calls by time, provider or application. Click a chart point to isolate that interval. WATI acceptance does not guarantee delivery.",
  docs: "Browse integration examples and API endpoints here.",
  audit: "Review recorded management actions here.",
  trash: "Review deleted applications here.",
};
const periods: Record<string, Period> = {
  today: "today",
  yesterday: "yesterday",
  lastMonth: "lastMonth",
  week: "week",
  day: "day",
};
const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export function Assistant({
  org,
  csrf,
  screen,
}: {
  org: OrganizationMembership;
  csrf: string;
  screen: string;
}) {
  const [open, toggle] = useState(false),
    [voice, speak] = useState(false),
    [cloud, useCloud] = useState(false);
  const [question, ask] = useState(""),
    [answer, say] = useState(screens[screen]),
    [busy, setBusy] = useState(false);
  const [files, setFiles] = useState<LocalPdf[]>([]);
  async function loadPDFs(list: File[]) {
    const id = ++run.current;
    setBusy(true);
    setFiles([]);
    setRows([]);
    say("Reading PDFs locally…");
    const indexed: LocalPdf[] = [];
    try {
      const { indexDocument } = await import("./localDocuments");
      for (const file of list.slice(0, 20)) {
        if (id !== run.current) return;
        try {
          indexed.push(await indexDocument(file));
        } catch {
          continue;
        }
      }
      if (id !== run.current) return;
      setFiles(indexed);
      say(
        indexed.length +
          " of " +
          list.length +
          ' PDFs searchable. Ask for a quoted name, for example WATI "Karthi" last month.',
      );
    } catch {
      if (id === run.current) say("Could not load the PDF reader.");
    } finally {
      if (id === run.current) setBusy(false);
    }
  }
  const [rows, setRows] = useState<RequestLogItem[]>([]);
  const [spot, move] = useState<{ left: number; top: number }>();
  const run = useRef(0);
  const permitted = org.role === "owner" || org.role === "admin";
  useEffect(
    () => () => {
      run.current++;
    },
    [],
  );
  useEffect(() => {
    if (!open) return;
    function interrupt(e: Event) {
      if ((e.target as Element)?.closest(".apiman-guide")) return;
      run.current++;
      move(undefined);
      setBusy(false);
      const control = (e.target as Element)?.closest(
        "button,select,[role=slider]",
      );
      if (control) {
        const name =
          control.getAttribute("aria-valuetext") ||
          control.getAttribute("aria-label") ||
          control.getAttribute("title");
        if (name) say(name + ". " + screens[screen]);
      }
    }
    document.addEventListener("pointerdown", interrupt);
    return () => document.removeEventListener("pointerdown", interrupt);
  }, [open, screen]);
  useEffect(() => {
    if (open && !busy) say(screens[screen]);
  }, [screen, open]);
  useEffect(() => {
    if (voice && open && answer && window.speechSynthesis) {
      speechSynthesis.speak(new SpeechSynthesisUtterance(answer));
      return () => speechSynthesis.cancel();
    }
  }, [voice, open, answer]);
  async function submit() {
    if (!question.trim() || busy) return;
    const id = ++run.current;
    const check = () => {
      if (id !== run.current) throw Error("Stopped");
    };
    const q = question.trim(),
      lower = q.toLowerCase(),
      terms = searchTerms(q);
    const localSearch = !!(
      terms.number ||
      terms.text ||
      terms.pdf ||
      terms.video
    );
    const root = ".traffic-page";
    async function point(selector: string, click = false) {
      check();
      const el = document.querySelector<HTMLElement>(selector);
      if (!el) return;
      el.scrollIntoView({ block: "center", behavior: "instant" });
      const rect = el.getBoundingClientRect();
      move({
        left: rect.left + (Number(el.dataset.peakX) || rect.width / 2),
        top: rect.top + rect.height / 2,
      });
      await wait(340);
      check();
      if (el.dataset.peakX)
        el.dispatchEvent(
          new PointerEvent("pointermove", {
            bubbles: true,
            clientX: rect.left + Number(el.dataset.peakX),
          }),
        );
      if (click) el.click();
      else
        el.animate?.(
          [
            { outline: "3px solid #19cbb3" },
            { outline: "3px solid transparent" },
          ],
          550,
        );
      await wait(110);
      check();
    }
    setBusy(true);
    setRows([]);
    ask("");
    say("Checking…");
    try {
      if (
        screen === "analytics" &&
        !localSearch &&
        /this (screen|graph|chart|view)|why (is|are|did)|spike|explain (this|these)|current filters/i.test(
          q,
        )
      ) {
        const current: { filters?: AnalyticsFilters } = {};
        window.dispatchEvent(
          new CustomEvent("apiman-inspect", {
            detail: {
              read: (filters: AnalyticsFilters) => {
                current.filters = filters;
              },
            },
          }),
        );
        if (current.filters) {
          const result = await fetchAnalyticsSummary(
            org.organizationId,
            current.filters,
          );
          check();
          if (result.ok) {
            await point(root + " .traffic-plot");
            say(
              summaryAnswer(result.data, "all") +
                " These counts show where traffic concentrated. The logs alone cannot establish the cause.",
            );
            return;
          }
        }
      }
      let plan: Record<string, string> = {};
      if (cloud && !localSearch && !files.length) {
        const resp = await fetch(
          "/api/v1/organizations/" + org.organizationId + "/assistant",
          {
            method: "POST",
            headers: {
              "Content-Type": "application/json",
              "X-CSRF-Token": csrf,
            },
            body: JSON.stringify({ question: q, screen }),
            signal: AbortSignal.timeout(40000),
          },
        ).catch(() => null);
        check();
        if (resp?.ok) plan = await resp.json();
      }
      check();
      const prefix =
        cloud && !localSearch && !files.length && !plan.answer
          ? "AI unavailable. Using local filters. "
          : "";
      const providerSlug =
        providerSlugs.find((p) => lower.includes(p)) ??
        providerSlugs.find((p) => p === plan.provider);
      const analytics =
        providerSlug ||
        localSearch ||
        /report|calls?|status|usage|failed|traffic|today|yesterday|analytics|last month/i.test(
          q,
        );
      const target = analytics
        ? "analytics"
        : Object.keys(screens).find(
            (k) => lower.includes(k) || plan.screen === k,
          );
      if (!target) {
        say(prefix + (plan.answer || screens[screen]));
        return;
      }
      const label = target[0].toUpperCase() + target.slice(1);
      const nav = '.workspace-nav button[aria-label="' + label + '"]';
      if (!document.querySelector(nav)) {
        say("This menu isn't available for your account.");
        return;
      }
      await point(nav, true);
      if (target !== "analytics") {
        say(prefix + (plan.answer || screens[target]));
        return;
      }
      const period = /last month/i.test(q)
        ? "lastMonth"
        : /yesterday/i.test(q)
          ? "yesterday"
          : /7 days|week/i.test(q)
            ? "week"
            : /30 days/i.test(q)
              ? "day"
              : Object.hasOwn(periods, plan.period)
                ? periods[plan.period]
                : "today";
      const outcome =
        /fail|error/i.test(q) || plan.outcome === "failed"
          ? "failed"
          : /succeed|success/i.test(q) || plan.outcome === "success"
            ? "success"
            : "all";
      const watiChannel =
        providerSlug === "wati"
          ? localSearch || /sent|message/i.test(q)
            ? "sent"
            : "sent_webhook"
          : undefined;
      const app = document.querySelector<HTMLSelectElement>(
        root + ' [aria-label="Filter application"]',
      );
      const applicationId = Array.from(app?.options ?? [])
        .filter(
          (o) =>
            o.value &&
            o.text.length > 2 &&
            lower.includes(o.text.toLowerCase()),
        )
        .sort((a, b) => b.text.length - a.text.length)[0]?.value;
      await point(root + ' [data-period="' + period + '"]');
      if (applicationId)
        await point(root + ' [aria-label="Filter application"]');
      if (providerSlug) await point(root + ' [aria-label="Filter provider"]');
      const filters = {
        providerSlug,
        applicationId,
        range: preset(period),
        outcome,
        watiChannel,
      } as const;
      window.dispatchEvent(
        new CustomEvent("apiman-filter", { detail: { ...filters, period } }),
      );
      const summary = localSearch
        ? undefined
        : await fetchAnalyticsSummary(org.organizationId, filters);
      check();
      const found: RequestLogItem[] = [];
      let beforeId: string | undefined,
        partial = false;
      for (let page = 0; page < 5; page++) {
        const result = await fetchAnalyticsRequests(org.organizationId, {
          ...filters,
          beforeId,
          limit: 200,
        });
        check();
        if (!result.ok) throw Error("Unable to load calls.");
        for (const row of result.data) {
          const evidence = documentMatch(row, terms.text, files);
          if (matches(row, terms, evidence))
            found.push(evidence ? { ...row, documentMatch: evidence } : row);
        }
        if (result.data.length < 200) break;
        beforeId = result.data.at(-1)?.id;
        partial = page === 4;
      }
      await point(
        root +
          (outcome === "all"
            ? " .traffic-plot"
            : ' [aria-label="Filter outcome"]'),
      );
      setRows(found);
      say(
        prefix +
          (summary?.ok
            ? summaryAnswer(summary.data, outcome) +
              (partial
                ? " Results and downloads include only the latest 1,000."
                : "")
            : describe(found, partial)) +
          (localSearch
            ? permitted
              ? " Search covers recorded requests" +
                (files.length ? " and selected PDFs." : " only.")
              : " Your role can search template names only."
            : "") +
          (found.length ? " Choose a report format below." : ""),
      );
    } catch {
      if (id === run.current)
        say("I couldn't complete that lookup. Check your session and filters.");
    } finally {
      if (id === run.current) {
        move(undefined);
        setBusy(false);
      }
    }
  }
  return (
    <aside className="apiman-guide" aria-label="APIMAN assistant">
      {spot && (
        <MousePointer2 className="guide-pointer" style={spot} fill="#18c9ab" />
      )}
      {!open ? (
        <button
          className="guide-launch"
          aria-label="Open assistant"
          onClick={() => toggle(true)}
        >
          <Bot />
        </button>
      ) : (
        <div className="guide-panel">
          <header>
            <Bot size={21} />
            <strong>APIMAN</strong>
            {org.role === "owner" && (
              <button
                aria-pressed={cloud}
                title="AI sends non-search questions to Groq or Gemini. Leave off for private questions."
                disabled={!!files.length}
                onClick={() => useCloud(!cloud)}
              >
                {cloud && !files.length ? "Groq / Gemini" : "Local only"}
              </button>
            )}
            <button
              aria-label="Speak replies"
              aria-pressed={voice}
              onClick={() => speak(!voice)}
            >
              {voice ? <Volume2 /> : <VolumeX />}
            </button>
            <button
              aria-label="Close assistant"
              onClick={() => {
                run.current++;
                toggle(false);
                setFiles([]);
                ask("");
                useCloud(false);
                setBusy(false);
                move(undefined);
                setRows([]);
              }}
            >
              <X />
            </button>
          </header>
          {permitted && (
            <label className="guide-files">
              Search local PDFs
              <input
                type="file"
                accept="application/pdf"
                multiple
                disabled={busy}
                onChange={(e) => {
                  const list = Array.from(e.target.files ?? []);
                  e.target.value = "";
                  if (list.length) void loadPDFs(list);
                }}
              />
              {files.length > 0 && (
                <small>{files.length} indexed · local mode</small>
              )}
            </label>
          )}
          {cloud && !files.length && (
            <small>
              Questions may go to Groq or Gemini. Keep private data in local
              mode.
            </small>
          )}
          <p aria-live="polite">{answer}</p>
          {rows.length > 0 && (
            <>
              <div className="guide-results">
                {rows.map((r) => (
                  <details key={r.id}>
                    <summary>
                      {r.applicationSlug} · {r.providerSlug} ·{" "}
                      {new Date(r.createdAt).toLocaleString()} · {r.httpStatus}
                      {r.documentMatch && <div>{r.documentMatch}</div>}
                    </summary>
                    <pre>{JSON.stringify(r, null, 2)}</pre>
                  </details>
                ))}
              </div>
              <div>
                {["PDF", "Excel", "CSV", "JSON"].map((f) => (
                  <button
                    key={f}
                    onClick={() => void download(rows, f, answer)}
                  >
                    {f}
                  </button>
                ))}
              </div>
            </>
          )}
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void submit();
            }}
          >
            <input
              aria-label="Ask APIMAN"
              placeholder="Try “WATI videos last month”"
              value={question}
              onChange={(e) => ask(e.target.value)}
              maxLength={1000}
            />
            <button disabled={busy} aria-label="Send question">
              <Send />
            </button>
          </form>
        </div>
      )}
    </aside>
  );
}
