import { ArchiveResults } from "./ArchiveResults";
import { archiveQuery, searchArchive, type ArchiveReport } from "./archiveSearch";
import { asksForTopModel, rankModels } from "./modelRanking";
import { Captions } from "./Captions";
import { CallButton } from "./CallButton";
import { useEffect, useRef, useState } from "react";
import {
  ArrowLeft,
  Brain,
  CheckCheck,
  CircleHelp,
  Gauge,
  History,
  Lightbulb,
  Paperclip,
  Shield,
  Sparkles,
  Subtitles,
  Trash2,
  Bot,
  Send,
  Volume2,
  VolumeX,
  X,
  MousePointer2,
} from "lucide-react";
import type { OrganizationMembership } from "./auth";
import { preset, type Period } from "./analyticsTime";
import {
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
  downloadSummary,
  matches,
  searchTerms,
} from "./assistantReport";
import {
  scope,
  previousIndex,
  title,
  explainReport,
  remember,
  type Visit,
  type ReportState,
} from "./assistantContext";
import { useGuideHistory, visiblePane, options } from "./useGuideHistory";
import { useAssistantMemory } from "./useAssistantMemory";
import { recallQuery } from "./assistantMemory";
import { useGuideSuggestions } from "./useGuideSuggestions";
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
  user,
  org,
  csrf,
  screen,
}: {
  org: OrganizationMembership;
  user: string;
  csrf: string;
  screen: string;
}) {
  const [open, toggle] = useState(false),
    [captions, showCaptions] = useState(() => {
      try {
        return localStorage.getItem("apiman-guide-captions") !== "off";
      } catch {
        return true;
      }
    }),
    [replyId, nextReply] = useState(0),
    [voice, speak] = useState(() => {
      try {
        return localStorage.getItem("apiman-guide-voice") === "on";
      } catch {
        return false;
      }
    }),
    [cloud, useCloud] = useState(false);
  useEffect(() => {
    try {
      localStorage.setItem("apiman-guide-captions", captions ? "on" : "off");
    } catch {
      // Ignore storage errors.
    }
  }, [captions]);
  useEffect(() => {
    try {
      localStorage.setItem("apiman-guide-voice", voice ? "on" : "off");
    } catch {
      // Ignore storage errors.
    }
  }, [voice]);
  const [question, ask] = useState(""),
    [answer, setAnswer] = useState(""),
    [busy, setBusy] = useState(false);
  const guide = useGuideHistory(screen);
  const memory = useAssistantMemory(org.organizationId, user, csrf, open);
  const { messages, add } = memory;
  const [engaged, setEngaged] = useState(false);
  const tips = useGuideSuggestions(
    open,
    engaged,
    guide.current,
    "apiman-help:" + org.organizationId + ":" + user,
  );
  const [confirmClear, setConfirmClear] = useState(false);
  const pendingQuestion = useRef("");
  const inputRef = useRef<HTMLInputElement>(null);
  const [step, setStep] = useState("");
  const thread = useRef<HTMLDivElement>(null);
  const [pace, setPace] = useState(1);
  const visibleScope = scope(guide.current);
  function say(text: string) {
    nextReply(i => i + 1);
    setAnswer(text);
    add(text);
    if (pendingQuestion.current) {
      memory.save(pendingQuestion.current, text);
      pendingQuestion.current = "";
    }
  }
  useEffect(() => {
    if (thread.current) thread.current.scrollTop = thread.current.scrollHeight;
  }, [messages, step, open, busy]);
  const [files, setFiles] = useState<LocalPdf[]>([]);
  async function loadPDFs(list: File[]) {
    const id = ++run.current;
    setAnswer("");
    setBusy(true);
    setFiles([]);
    setRows([]);
    setArchive(undefined);
    setStep("Reading PDFs locally…");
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
      if (id === run.current) {
        setBusy(false);
        setStep("");
      }
    }
  }
  const [archive, setArchive] = useState<ArchiveReport>();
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
      if (busy) {
        run.current++;
        guide.navigating.current = false;
        remember(guide.history.current, guide.live.current);
        move(undefined);
        setBusy(false);
        setStep("");
        pendingQuestion.current = "";
        setStep("Paused");
        setAnswer("");
      }
    }
    document.addEventListener("pointerdown", interrupt);
    return () => document.removeEventListener("pointerdown", interrupt);
  }, [open, busy]);
  async function submit(input = question) {
    if (!input.trim() || busy) return;
    const id = ++run.current;
    const check = () => {
      if (id !== run.current) throw Error("Stopped");
    };
    const q = input.trim(),
      lower = q.toLowerCase(),
      terms = searchTerms(q);
    const documentQuery = files.length && /["“]/.test(q) && !/archive/i.test(q)
      ? undefined
      : archiveQuery(q, archive?.query);
    const modelQuestion = asksForTopModel(q);
    const localSearch = !modelQuestion && !!(
      terms.number ||
      terms.text ||
      terms.pdf ||
      terms.video
    );
    const root = ".view-pane:not([hidden]) .traffic-page";
    const delay = async (ms: number) => {
      await wait(
        matchMedia("(prefers-reduced-motion: reduce)").matches ? 10 : ms * pace,
      );
      check();
    };
    const menu = (tab: string) =>
      '.workspace-nav[aria-label="Control plane sections"] button[aria-label="' +
      title(tab) +
      '"]';
    async function restore(visit: Visit) {
      guide.navigating.current = true;
      if (visit.screen !== screen) await point(menu(visit.screen), true);
      if (
        ["applications", "services", "docs", "audit"].includes(visit.screen)
      ) {
        const pane = document.querySelector(visiblePane);
        if (pane?.querySelector(".service-workspace-title") && !visit.workspace)
          await point(visiblePane + " .cp-intro-back button.cp-back-btn", true);
        async function pick(selector: string, name?: string) {
          if (!name) return;
          const nodes = Array.from(
            pane?.querySelectorAll<HTMLButtonElement>(selector) ?? [],
          );
          const item = nodes.find(
            (el) =>
              (el.querySelector("strong") ?? el).textContent?.trim() === name,
          );
          if (!item) throw Error("View unavailable");
          if (!item.matches(".selected,[aria-pressed=true]")) {
            await delay(320);
            item.click();
            await delay(550);
          }
        }
        await pick(options.selection, visit.selection);
        if (
          visit.workspace &&
          !pane?.querySelector(".service-workspace-title")
        ) {
          const parts = visit.workspace.split("·").map((v) => v.trim());
          await pick(
            "button.cp-app-open-btn",
            parts[visit.screen === "applications" ? 1 : 0],
          );
        }
        await pick(options.tab, visit.tab);
        for (const el of pane?.querySelectorAll<HTMLSelectElement>(
          options.filters,
        ) ?? []) {
          const name = visit.filters?.[el.getAttribute("aria-label") ?? ""];
          const option = Array.from(el.options).find((item) =>
            name ? item.text === name : !item.value,
          );
          if (option && el.value !== option.value) {
            el.value = option.value;
            el.dispatchEvent(new Event("change", { bubbles: true }));
            await delay(240);
          }
        }
      }
      if (visit.screen === "overview") {
        window.dispatchEvent(
          new CustomEvent("apiman-restore-overview", { detail: visit }),
        );
        await delay(280);
      }
      if (visit.report) {
        await point(root + " .traffic-toolbar");
        window.dispatchEvent(
          new CustomEvent("apiman-filter", { detail: visit.report }),
        );
        await delay(160);
        if (visit.report.watiChannel === "webhook")
          await point(root + ' [aria-label="Webhook activity"]');
      }
    }
    async function point(
      selector: string,
      click = false,
      action?: (el: HTMLElement) => void,
    ) {
      check();
      const el = document.querySelector<HTMLElement>(selector);
      if (!el) return;
      setStep(
        el.getAttribute("aria-label") ||
          (el.dataset.period && title(el.dataset.period)) ||
          "Checking the chart",
      );
      el.scrollIntoView({ block: "center", behavior: "instant" });
      const rect = el.getBoundingClientRect();
      move({
        left: rect.left + (Number(el.dataset.peakX) || rect.width / 2),
        top: rect.top + rect.height / 2,
      });
      await delay(660);
      check();
      if (el.dataset.peakX)
        el.dispatchEvent(
          new PointerEvent("pointermove", {
            bubbles: true,
            clientX: rect.left + Number(el.dataset.peakX),
          }),
        );
      if (action) action(el);
      if (click) el.click();
      if (!matchMedia("(prefers-reduced-motion: reduce)").matches)
        document
          .querySelector(".guide-pointer")
          ?.animate(
            [
              { transform: "scale(1)" },
              { transform: "scale(.65)" },
              { transform: "scale(1)" },
            ],
            240,
          );
      if (!click && !el.dataset.endpoint)
        el.animate?.(
          [
            { outline: "3px solid var(--teal)" },
            { outline: "3px solid transparent" },
          ],
          550,
        );
      await delay(310);
      check();
    }
    setAnswer("");
    setBusy(true);
    setRows([]);
    setArchive(undefined);
    ask("");
    setEngaged(true);
    setConfirmClear(false);
    add(documentQuery ? "Search archived WATI documents" : q, true);
    setStep("Thinking…");
    const history = guide.history.current;
    const here = guide.live.current;
    const last = here.report;
    try {
      if (documentQuery) {
        // Keep document searches out of cloud planning, voice and saved turns.
        pendingQuestion.current = "";
        if (!permitted) {
          say("Only an organization owner or admin can search archived attachments.");
          return;
        }
        if (documentQuery.op === "clarify") {
          say('Which text or result should I find? Try “patients with packed cell volume above 30 last month” or “find "example" in WATI attachments”.');
          return;
        }
        try {
          const report = await searchArchive(org.organizationId, csrf, documentQuery, check, setStep);
          check();
          if (!report.checked) {
            say("There are no archived WATI files for that period. Check archive settings and whether older files were imported. This doesn’t rule out a send.");
            return;
          }
          setArchive(report);
          const count = report.items.length;
          say(
            "I found " + count + (count === 1 ? " matching attachment" : " matching attachments") +
            " in " + report.checked + " archived files " + documentQuery.period + "." +
            (report.incomplete ? " " + report.incomplete + " could only be checked in part or not at all." : "") +
            (documentQuery.op === "group" ? " I compared results with distinct IP numbers." : "") +
            (count ? " See the evidence and download a report below." : "")
          );
        } catch {
          if (id === run.current) say("I couldn’t finish the archive search. Check your session and document service.");
        }
        return;
      }
      const recall = recallQuery(q);
      if (recall) {
        const result = await memory.recall(recall, check);
        check();
        say(result);
        return;
      }
      if (
        /help with this connection|explain this screen error|what.*(?:error|went wrong)|why.*(?:slow|loading)/i.test(
          q,
        )
      ) {
        const pane = document.querySelector(visiblePane);
        if (!navigator.onLine)
          say(
            "The browser says you’re offline. Reconnect first, then refresh this view. Check whether any changes were saved before trying again.",
          );
        else if (pane?.querySelector('[role="alert"],.cp-error,.auth-alert')) {
          const alert = pane.querySelector(
            '[role="alert"],.cp-error,.auth-alert',
          );
          const message = alert?.textContent ?? "";
          say(
            /permission|forbidden|denied/i.test(message)
              ? "This looks like a permissions issue. Check which organization you’re in and whether your role can open this view."
              : /range|invalid|date/i.test(message)
                ? "A filter or date range looks invalid. Try Today first, then adjust the range."
                : /timeout|unavailable|network/i.test(message)
                  ? "The page couldn’t load its data. The service or connection may be delayed. Try Refresh, and keep the request ID if it happens again."
                  : "I can see an error on " +
                    title(screen) +
                    ". I can’t confirm the cause from that alone. Check the message beside the affected control before retrying.",
          );
        } else
          say(
            pane?.querySelector('[aria-busy="true"]')
              ? "This page is still loading. A slow server or connection could cause that. I can’t tell which from the delay alone."
              : "I don’t see an active loading or connection error now.",
          );
        return;
      }
      if (
        last &&
        /pdf.*(?:this|current)|(?:this|current).*pdf/i.test(q) &&
        !/search|find|inside/i.test(q)
      ) {
        setStep("Preparing your report…");
        const result = await fetchAnalyticsSummary(org.organizationId, last);
        check();
        if (!result.ok) throw Error("Summary unavailable");
        await downloadSummary(
          visibleScope +
            " · " +
            new Date(last.range.from).toLocaleString() +
            " to " +
            new Date(last.range.to).toLocaleString(),
          result.data,
          last.statusFilter,
        );
        check();
        say(
          "Your PDF summary is ready. I used the current chart range and filters.",
        );
        return;
      }
      pendingQuestion.current = q;
      if (
        /\b(back|undo|return|restore|reopen)\b/i.test(q) &&
        !/what did|where did/i.test(q)
      ) {
        const index = previousIndex(history, q);
        if (index < 0 || !history[index]) {
          say(
            /webhook/i.test(q)
              ? "I haven’t seen a webhook-only filter yet. Try “Show WATI webhooks”."
              : "This is where our history starts.",
          );
          return;
        }
        const target = history[index];
        await restore(target);
        if (/web\s*hook/i.test(q)) remember(history, target);
        else history.splice(index + 1);
        say("You're back at " + scope(target) + ".");
        return;
      }
      if (
        /history|steps|what (did|have) (i|we|you)|what changed|where (did|have)|previous (menu|screen)|which menu|last click/i.test(
          q,
        )
      ) {
        const recent = history.slice(-7);
        say(
          (guide.lastAction.current
            ? "The last control you used was " +
              guide.lastAction.current +
              ".\n"
            : "") +
            "Here's how you got here.\n" +
            recent.map((visit, i) => i + 1 + ". " + scope(visit)).join("\n"),
        );
        return;
      }
      if (
        !modelQuestion && !localSearch &&
        /what('s| is) (this|that)|this (screen|graph|chart|view|page)|why|spike|explain|where am i|what.*filter|current (screen|filters)|what am i|what does this/i.test(
          q,
        )
      ) {
        const prev = history
          .slice(0, -1)
          .reverse()
          .find((v) => v.screen !== screen);
        const intro = prev ? "You came from " + title(prev.screen) + ". " : "";
        if (last) {
          const result = await fetchAnalyticsSummary(org.organizationId, last);
          check();
          if (result.ok) {
            await point(root + " .traffic-plot");
            say(intro + explainReport(last, result.data));
            return;
          }
        }
        say(intro + "You're on " + scope(here) + ". " + screens[screen]);
        return;
      }
      if (/^(hi|hello|hey|yo|hii+|good morning|good afternoon|good evening)[!. ]*$/i.test(q)) {
        const hour = new Date().getHours();
        const greet = hour < 12 ? "Good morning!" : hour < 17 ? "Hey there!" : "Good evening!";
        say(
          `${greet} Happy to help — what would you like me to pull up or check for you?`,
        );
        return;
      }
      if (/^(how are you|how's it going|what's up|wassup)[?!. ]*$/i.test(q)) {
        say(
          "Doing great, thanks for asking! Everything's live on my end — what should we look into?",
        );
        return;
      }
      if (/^(who are you|what are you|what can you do)[?!. ]*$/i.test(q)) {
        say(
          "I'm your APIMAN teammate. Ask me about today's traffic, failed calls, WATI delivery status, or any service — I can jump right to the screen, pull up calls, or export a quick report.",
        );
        return;
      }
      if (/^(thanks|thank you|thx|awesome|nice|great|cool)[!. ]*$/i.test(q)) {
        say("Anytime! Just give me a shout whenever you need anything else.");
        return;
      }
      if (/^(bye|goodbye|see you|good night)[!. ]*$/i.test(q)) {
        say("Take care! I'll be right here when you get back.");
        return;
      }
      let plan: Record<string, string> = {};
      if (cloud && !modelQuestion && !localSearch && !files.length) {
        const resp = await fetch(
          "/api/v1/organizations/" + org.organizationId + "/assistant",
          {
            method: "POST",
            headers: {
              "Content-Type": "application/json",
              "X-CSRF-Token": csrf,
            },
            body: JSON.stringify({
              question: q,
              screen,
              context: history
                .slice(-5)
                .map((v) =>
                  [
                    v.screen,
                    v.report?.period || v.overviewPeriod,
                    v.report?.providerSlug,
                    v.report?.watiChannel,
                    v.report?.outcome,
                    v.report?.statusFilter,
                  ]
                    .filter(Boolean)
                    .join(" / "),
                )
                .join(" → "),
            }),
            signal: AbortSignal.timeout(40000),
          },
        ).catch(() => null);
        check();
        if (resp?.ok) plan = await resp.json();
      }
      check();
      const prefix =
        cloud && !localSearch && !files.length && !plan.answer
          ? "I couldn't reach the cloud model just now, so I checked your dashboard directly. "
          : "";
      const takeThere =
        /take me there|go there|show me those events/i.test(q) &&
        last?.watiChannel === "webhook";
      const webhook = /web\s*hooks?/i.test(q) || takeThere;
      const followUp =
        !!last &&
        /^(and |now |how about|what about|same |only |yesterday|today|last month|show me those|instead)/i.test(
          q,
        );
      const providerSlug = webhook
        ? "wati"
        : (providerSlugs.find((p) => lower.includes(p)) ??
          providerSlugs.find((p) => p === plan.provider) ??
          (followUp || modelQuestion ? last?.providerSlug : undefined));
      const analytics =
        modelQuestion || followUp ||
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

      const nav = menu(target);
      if (!document.querySelector(nav)) {
        say("This menu isn't available for your account.");
        return;
      }
      guide.navigating.current = true;
      if (screen !== target) await point(nav, true);
      if (target !== "analytics") {
        say(prefix + (plan.answer || screens[target]));
        return;
      }
      const period = /today/i.test(q)
        ? "today"
        : /last month/i.test(q)
          ? "lastMonth"
          : /yesterday/i.test(q)
            ? "yesterday"
            : /7 days|week/i.test(q)
              ? "week"
              : /30 days/i.test(q)
                ? "day"
                : Object.hasOwn(periods, plan.period)
                  ? periods[plan.period]
                  : (takeThere || followUp) && last && last.period !== "custom"
                    ? last.period
                    : "today";
      const outcome =
        /fail|error/i.test(q) || plan.outcome === "failed"
          ? "failed"
          : /succeed|success/i.test(q) || plan.outcome === "success"
            ? "success"
            : "all";
      const watiChannel =
        providerSlug === "wati"
          ? webhook
            ? "webhook"
            : localSearch || /sent|message/i.test(q)
              ? "sent"
              : followUp && last?.watiChannel
                ? last.watiChannel
                : "sent_webhook"
          : undefined;
      const app = document.querySelector<HTMLSelectElement>(
        root + ' [aria-label="Filter application"]',
      );
      const applicationId =
        Array.from(app?.options ?? [])
          .filter(
            (o) =>
              o.value &&
              o.text.length > 2 &&
              (lower.includes(o.text.toLowerCase()) ||
                (webhook &&
                  o.text.toLowerCase() === "apiman" &&
                  !/all app/i.test(q))),
          )
          .sort(
            (a, b) =>
              Number(lower.includes(b.text.toLowerCase())) -
                Number(lower.includes(a.text.toLowerCase())) ||
              b.text.length - a.text.length,
          )[0]?.value ??
        (followUp && !/all app/i.test(q) && !webhook
          ? last?.applicationId
          : undefined);
      await point(root + ' [data-period="' + period + '"]', true);
      async function choose(label: string, value: string) {
        const selector = root + ' [aria-label="' + label + '"]';
        const el = document.querySelector<HTMLSelectElement>(selector);
        if (!el || el.value === value) return;
        await point(selector, false, (node) => {
          (node as HTMLSelectElement).value = value;
          node.dispatchEvent(new Event("change", { bubbles: true }));
        });
      }
      await choose("Filter application", applicationId ?? "");
      await choose("Filter provider", providerSlug ?? "");
      if (providerSlug === "wati") {
        for (const [name, enabled] of [
          ["Message sends", watiChannel !== "webhook" && watiChannel !== "all"],
          ["Webhook activity", watiChannel !== "sent" && watiChannel !== "all"],
        ] as const) {
          const selector = root + ' [aria-label="' + name + '"]';
          if (
            document.querySelector<HTMLInputElement>(selector)?.checked !==
            enabled
          )
            await point(selector, true);
        }
      }
      const filters = {
        providerSlug,
        applicationId,
        range: preset(period),
        outcome: watiChannel === "webhook" ? "all" : outcome,
        statusFilter:
          watiChannel === "webhook"
            ? (lower.match(
                /\b(queued|sent|delivered|read|replied|failed)\b/,
              )?.[1] ??
              (followUp && !lower.includes("all") ? last?.statusFilter : ""))
            : "",
        watiChannel,
      } as const;
      window.dispatchEvent(
        new CustomEvent("apiman-filter", { detail: { ...filters, period } }),
      );
      const summary =
        localSearch && watiChannel !== "webhook"
          ? undefined
          : await fetchAnalyticsSummary(org.organizationId, filters);
      check();
      if (modelQuestion && !webhook) {
        if (!summary?.ok) throw Error("Summary unavailable");
        const result = rankModels(summary.data, outcome);
        if (result.keys.length) {
          const tab = root + ' [data-breakdown-tab="APIs"]';
          const selector = (key: string) => root + ' tr[data-endpoint="' + CSS.escape(key) + '"]';
          // The summary and table mount asynchronously, including during tab transitions.
          async function waitForTarget(query: string) {
            for (let attempt = 0; attempt < 40; attempt++) {
              check();
              if (document.querySelector(query)) return true;
              await wait(50);
            }
            return false;
          }
          if (await waitForTarget(tab)) {
            await point(tab, true);
            const first = selector(result.keys[0]);
            if (await waitForTarget(first)) {
              await point(first);
              const rows = result.keys.map(key => document.querySelector(selector(key)));
              rows.forEach(row => row?.classList.add("model-winner"));
              const timer = window.setTimeout(clear, 5000);
              function clear() {
                clearTimeout(timer);
                rows.forEach(row => row?.classList.remove("model-winner"));
                document.removeEventListener("click", clear, true);
              }
              document.addEventListener("click", clear, true);
            }
          }
        }
        say(result.answer);
        return;
      }
      if (watiChannel === "webhook" && summary?.ok) {
        await point(root + " .traffic-plot");
        say(
          explainReport(
            { ...filters, period, appName: app?.selectedOptions[0]?.text },
            summary.data,
          ),
        );
        return;
      }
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
                ? " That only covers the latest 1,000 calls."
                : "")
            : describe(found, partial)) +
          (localSearch
            ? permitted
              ? found.length
                ? " I searched your recorded requests" +
                  (files.length ? " and the PDFs you shared." : ".")
                : " I checked the recorded requests here — try widening the date range or switching the service filter" +
                  (files.length ? ", or double-check the text in your PDFs." : ", or attach a PDF if it's inside a document.")
              : " With your role, I can only search template names here."
            : "") +
          (found.length ? " Want to download it? Pick a format below." : ""),
      );
    } catch {
      if (id === run.current)
        say("I couldn't complete that lookup. Check your session and filters.");
    } finally {
      if (id === run.current) {
        pendingQuestion.current = "";
        if (guide.navigating.current) {
          guide.navigating.current = false;
          remember(history, guide.live.current);
        }
        setStep("");
        move(undefined);
        setBusy(false);
      }
    }
  }
  return (
    <aside
      className={"apiman-guide" + (spot ? " is-guiding" : "")}
      aria-label="APIMAN assistant"
    >
      {spot && (
        <MousePointer2
          className="guide-pointer"
          style={{ ...spot, transitionDuration: pace * 0.59 + "s" }}
          fill="var(--teal)"
        />
      )}
      {answer && (
        <Captions
          key={replyId}
          answer={answer}
          visible={captions}
          voice={voice}
          onToggleVoice={() => speak((v) => !v)}
          onDismiss={() => setAnswer("")}
        />
      )}
      {!open && tips.bubble && (
        <div className="guide-bubble" role="status">
          <button
            className="tip-close"
            aria-label="Dismiss suggestion"
            onClick={tips.dismiss}
          >
            <X size={14} />
          </button>
          <p>{tips.bubble.text}</p>
          <div>
            <button
              onClick={() => {
                const prompt = tips.bubble?.prompt;
                tips.dismiss();
                toggle(true);
                if (prompt) void submit(prompt);
                else requestAnimationFrame(() => inputRef.current?.focus());
              }}
            >
              {tips.bubble.action}
            </button>
            <button onClick={tips.toggle}>Mute tips</button>
          </div>
        </div>
      )}
      {!open ? (
        <button
          className="guide-launch"
          aria-label="Open assistant"
          onClick={() => {
            tips.dismiss();
            toggle(true);
            requestAnimationFrame(() => inputRef.current?.focus());
          }}
        >
          <Bot />
        </button>
      ) : (
        <div className="guide-panel">
          <div className="guide-body">
            <div className="guide-main">
              <header className="guide-head">
                <span className="guide-avatar" aria-hidden>
                  <Bot size={20} />
                </span>
                <div className="guide-title">
                  <strong>APIMAN Assistant</strong>
                  <span className="guide-scope" title={visibleScope}>
                    <i aria-hidden />
                    <span>Online · {visibleScope}</span>
                  </span>
                </div>
              </header>
              {confirmClear && (
                <div className="memory-confirm">
                  <span>Delete all saved chats in this organization?</span>
                  <div className="memory-confirm-actions">
                    <button
                      disabled={busy}
                      onClick={() => {
                        setConfirmClear(false);
                        guide.history.current = [guide.live.current];
                        guide.lastAction.current = "";
                        setRows([]);
                        setArchive(undefined);
                        setAnswer("");
                        setFiles([]);
                        ask("");
                        setEngaged(false);
                        void memory.clear();
                      }}
                    >
                      Delete my chats
                    </button>
                    <button onClick={() => setConfirmClear(false)}>Cancel</button>
                  </div>
                </div>
              )}
              {memory.warning && (
                <small className="guide-notice" role="status">
                  {memory.warning}
                </small>
              )}
              {cloud && !files.length && (
                <small className="guide-notice">
                  Questions and recent filter types may go to Groq or Gemini.
                  Use local mode for private data.
                </small>
              )}
              <div
                className="guide-thread"
                role="log"
                aria-label="Conversation"
                ref={thread}
              >
                {!messages.length && !busy && (
                  <div className="guide-empty">
                    <Bot size={28} />
                    <strong>What would you like to check?</strong>
                    <small>
                      {memory.enabled
                        ? "Chats are saved privately to your account."
                        : "Memory is paused."}{" "}
                      Try “What did I ask this morning?”
                      {permitted && (
                        <button onClick={() => void submit("Show archived WATI files")}>
                          Browse WATI archive
                        </button>
                      )}
                    </small>
                  </div>
                )}
                {messages.map((m, i) => {
                  const date = new Date(m.at);
                  const now = new Date();
                  const sameDay = (a: Date, b: Date) =>
                    a.getFullYear() === b.getFullYear() &&
                    a.getMonth() === b.getMonth() &&
                    a.getDate() === b.getDate();
                  const yesterday = new Date(
                    now.getFullYear(),
                    now.getMonth(),
                    now.getDate() - 1,
                  );
                  const dayLabel = sameDay(date, now)
                    ? "Today"
                    : sameDay(date, yesterday)
                      ? "Yesterday"
                      : date.toLocaleDateString(undefined, {
                          month: "short",
                          day: "numeric",
                        });
                  const prevDate = i > 0 ? new Date(messages[i - 1].at) : null;
                  const showDay = !prevDate || !sameDay(prevDate, date);
                  return (
                    <div key={i} className="guide-msg-group">
                      {showDay && (
                        <div className="guide-day">
                          <span>{dayLabel}</span>
                        </div>
                      )}
                      <div className={m.user ? "from-user" : "from-guide"}>
                        {!m.user && (
                          <span className="guide-bot-icon" aria-label="Assistant">
                            <Bot size={16} />
                          </span>
                        )}
                        <p>
                          <span>{m.text}</span>
                          <time dateTime={date.toISOString()}>
                            {date.toLocaleString(undefined, {
                              month: "short",
                              day: "numeric",
                              hour: "numeric",
                              minute: "2-digit",
                            })}
                            {m.user && <CheckCheck size={12} aria-hidden />}
                          </time>
                        </p>
                      </div>
                    </div>
                  );
                })}
                {busy && (
                  <div className="guide-step" role="status">
                    {step || "Working…"}
                  </div>
                )}
                {permitted && archive && archive.items.length > 0 && (
                  <ArchiveResults report={archive} org={org.organizationId} csrf={csrf} />
                )}
                {rows.length > 0 && (
                  <>
                    <div className="guide-results">
                      {rows.map((r) => (
                        <CallButton key={r.id} row={r} full />
                      ))}
                    </div>
                    <div className="guide-exports">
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
              </div>
            </div>
            <nav className="guide-rail" aria-label="Assistant controls">
              <button
                type="button"
                className="guide-rail-close"
                aria-label="Close assistant"
                title="Close assistant"
                onClick={() => {
                  run.current++;
                  guide.navigating.current = false;
                  setStep("");
                  pendingQuestion.current = "";
                  setConfirmClear(false);
                  toggle(false);
                  setFiles([]);
                  ask("");
                  useCloud(false);
                  setBusy(false);
                  move(undefined);
                  setRows([]);
                  setArchive(undefined);
                }}
              >
                <X size={16} />
              </button>
              <button
                type="button"
                aria-label="Clear conversation"
                title="Clear conversation and navigation history"
                disabled={busy}
                onClick={() => setConfirmClear(!confirmClear)}
              >
                <Trash2 size={15} />
              </button>
              <button
                type="button"
                aria-label="Speak replies"
                aria-pressed={voice}
                title={voice ? "Voice replies on" : "Voice replies off"}
                onClick={() => speak(!voice)}
              >
                {voice ? <Volume2 size={15} /> : <VolumeX size={15} />}
              </button>
              {org.role === "owner" && (
                <button
                  type="button"
                  aria-label={cloud && !files.length ? "Cloud AI: Groq / Gemini" : "Local only mode"}
                  aria-pressed={cloud && !files.length}
                  title={
                    cloud && !files.length
                      ? "Groq / Gemini enabled (click for Local only)"
                      : "Local only — AI sends non-search questions to Groq or Gemini when enabled"
                  }
                  disabled={!!files.length || busy}
                  onClick={() => useCloud(!cloud)}
                >
                  {cloud && !files.length ? <Sparkles size={15} /> : <Shield size={15} />}
                </button>
              )}
              <button
                type="button"
                disabled={busy}
                aria-label={`Memory ${memory.enabled ? "on" : "paused"}`}
                aria-pressed={memory.enabled}
                title={
                  memory.enabled
                    ? "Memory on — saving encrypted conversations (click to pause)"
                    : "Memory paused (click to enable)"
                }
                onClick={memory.toggle}
              >
                <Brain size={15} />
              </button>
              <button
                type="button"
                aria-label={`Tips ${tips.muted ? "off" : "on"}`}
                aria-pressed={!tips.muted}
                title={tips.muted ? "Tips off (click to turn on)" : "Tips on (click to mute)"}
                onClick={tips.toggle}
              >
                <Lightbulb size={15} />
              </button>
              <button
                type="button"
                aria-label={`Captions ${captions ? "on" : "off"}`}
                aria-pressed={captions}
                title={captions ? "Captions on (click to hide)" : "Captions off (click to show)"}
                onClick={() => showCaptions(!captions)}
              >
                <Subtitles size={15} />
              </button>
              <span className="guide-rail-sep" aria-hidden />
              <button
                type="button"
                disabled={busy}
                aria-label="Go back"
                title="Go back"
                onClick={() => void submit("Go back")}
              >
                <ArrowLeft size={15} />
              </button>
              <button
                type="button"
                disabled={busy}
                aria-label="Explain this screen"
                title="Explain this screen"
                onClick={() => void submit("What is this screen?")}
              >
                <CircleHelp size={15} />
              </button>
              <button
                type="button"
                disabled={busy}
                aria-label="Show my steps"
                title="Show my steps"
                onClick={() => void submit("Show my steps")}
              >
                <History size={15} />
              </button>
              <button
                type="button"
                className="guide-rail-pace"
                aria-label={`Pointer speed: ${pace === 1.6 ? "Slow" : pace === 0.35 ? "Fast" : "Natural"}`}
                title={`Pointer speed: ${pace === 1.6 ? "Slow" : pace === 0.35 ? "Fast" : "Natural"} (click to cycle)`}
                onClick={() =>
                  setPace((p) => (p === 1 ? 0.35 : p === 0.35 ? 1.6 : 1))
                }
              >
                <Gauge size={14} />
                <span className="guide-pace-tag">
                  {pace === 1.6 ? "S" : pace === 0.35 ? "F" : "N"}
                </span>
              </button>
            </nav>
          </div>
          <form
            className="guide-composer"
            onSubmit={(e) => {
              e.preventDefault();
              void submit();
            }}
          >
            {permitted && (
              <label className="guide-files" title="Search local PDFs">
                <Paperclip size={18} />
                <input
                  aria-label="Search local PDFs"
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
                {files.length > 0 && <small>{files.length}</small>}
              </label>
            )}
            <input
              ref={inputRef}
              aria-label="Ask APIMAN"
              placeholder="Ask about this screen…"
              value={question}
              onChange={(e) => ask(e.target.value)}
              maxLength={1000}
            />
            <button disabled={busy} aria-label="Send question" className="guide-send">
              <Send size={17} />
            </button>
          </form>
        </div>
      )}
    </aside>
  );
}
