import { ArchiveResults } from "./ArchiveResults";
import { IpReportBlocks } from "./IpReportBlocks";
import type { ArchiveQuery } from "./archiveSearch";
import { checkDocuments, documentLookup, type PatientResult } from "./patientSearch";
import { asksForTopModel, rankModels } from "./modelRanking";
import { Captions } from "./Captions";
import { CallButton, CallDialog } from "./CallButton";
import {
  isSafeClickLabel,
  parseCopilotResponse,
  resolveWatiChannel,
  routeToScreen,
  type CopilotToolCall,
  type DialogTab,
  type FocusState,
  type UiAction,
} from "./copilotActions";
import { parseFromToWindow, parseNaturalTimeRange } from "./naturalTime";
import {
  detectConnectedAppLocalQuery,
  fetchConnectedAppReports,
  isSafeHttpsUrl,
  listConnectedApps,
  queryConnectedApp,
  type ConnectedAppChatTurn,
  type ConnectedAppListItem,
  type ExternalPatientReport,
} from "./connectedApps";
import {
  appStatusMeta,
  buildMentionableApps,
  buildNoAppInfoLine,
  filterMentionableApps,
  findActiveMention,
  formatGatewayAppBreakdown,
  formatPerAppMentionReply,
  insertMention,
  isGatewayMetricQuery,
  monogramForApp,
  parseMentions,
  removeMentionFromText,
  type MentionableApp,
  type OrgAppEntry,
} from "./appMentions";
import { listApplications } from "./controlPlane";

const newIpChatId = () =>
  `apiman${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
import {
  downloadCustomReport,
  evaluateReport,
  formatReportValue,
  isNumericColumn,
  type ReportFormat,
  type ReportSpec,
} from "./customReport";
import { createPortal } from "react-dom";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeft,
  Brain,
  ContactRound,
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
  const [captionText, setCaptionText] = useState("");
  const [modalCall, setModalCall] = useState<RequestLogItem | null>(null);
  const [modalCallTab, setModalCallTab] = useState<DialogTab>("overview");
  const focusRef = useRef<FocusState>({});
  const [copilotTrace, setCopilotTrace] = useState<{
    thought: string;
    tools: CopilotToolCall[];
    sources: string[];
  } | null>(null);
  const [customReport, setCustomReport] = useState<ReportSpec | null>(null);
  const visibleScope = scope(guide.current);
  function say(text: string, captionOverride?: string) {
    nextReply((i) => i + 1);
    setAnswer(text);
    setCaptionText(captionOverride?.trim() || text);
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
    setResult(undefined);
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
      if (indexed.length) setPatientQuery(undefined);
      add(indexed.length
        ? indexed.length + " of " + list.length +
          ' PDFs searchable here. Try “IP999001” or “PCV above 30”. Add “archive” to check WATI files instead.'
        : "I couldn’t read the selected PDFs. Try a PDF with selectable text.");
    } catch {
      if (id === run.current) add("Could not load the PDF reader.");
    } finally {
      if (id === run.current) {
        setBusy(false);
        setStep("");
      }
    }
  }
  const [patientQuery, setPatientQuery] = useState<ArchiveQuery>();
  const [result, setResult] = useState<PatientResult>();
  const [externalReports, setExternalReports] = useState<ExternalPatientReport[]>([]);
  const [externalBlocksList, setExternalBlocksList] = useState<
    Array<{ appSlug: string; reply: string; blocks: Record<string, unknown>[] }>
  >([]);
  const [mentionNotes, setMentionNotes] = useState<
    Array<{ slug: string; name: string; status: string; text: string }>
  >([]);
  const [orgApps, setOrgApps] = useState<OrgAppEntry[]>([]);
  const [connectedAppList, setConnectedAppList] = useState<ConnectedAppListItem[]>([]);
  const appsLoadedRef = useRef("");
  const [cursorPos, setCursorPos] = useState(0);
  const [mentionIndex, setMentionIndex] = useState(0);
  const [mentionDismissed, setMentionDismissed] = useState(false);
  const mentionableApps = useMemo(
    () => buildMentionableApps(orgApps, connectedAppList),
    [orgApps, connectedAppList],
  );
  const activeMention = mentionDismissed
    ? null
    : findActiveMention(question, cursorPos);
  const filteredMentions = useMemo(
    () =>
      activeMention
        ? filterMentionableApps(mentionableApps, activeMention.query)
        : [],
    [activeMention, mentionableApps],
  );
  const inputMentions = useMemo(
    () => parseMentions(question, mentionableApps).mentions,
    [question, mentionableApps],
  );
  useEffect(() => {
    setMentionIndex(0);
  }, [activeMention?.query, filteredMentions.length]);
  const permitted = org.role === "owner" || org.role === "admin";
  useEffect(() => {
    if (!open || !permitted) return;
    if (appsLoadedRef.current === org.organizationId) return;
    appsLoadedRef.current = org.organizationId;
    let alive = true;
    void Promise.all([
      listApplications(org.organizationId).catch(() => null),
      listConnectedApps(org.organizationId).catch(() => []),
    ]).then(([appsRes, connList]) => {
      if (!alive) return;
      if (appsRes && appsRes.ok) {
        setOrgApps(
          appsRes.data.map((a) => ({
            slug: a.slug,
            name: a.name,
            status: a.status,
            isBuiltin: a.isBuiltin,
          })),
        );
      }
      if (Array.isArray(connList)) setConnectedAppList(connList);
    });
    return () => {
      alive = false;
    };
  }, [open, permitted, org.organizationId]);
  function pickMention(app: MentionableApp) {
    if (!activeMention) return;
    const next = insertMention(question, activeMention, app.slug);
    ask(next.value);
    setCursorPos(next.cursor);
    setMentionDismissed(false);
    requestAnimationFrame(() => {
      inputRef.current?.focus();
      inputRef.current?.setSelectionRange(next.cursor, next.cursor);
    });
  }
  const appChatsRef = useRef<
    Record<
      string,
      { chatId: string; messages: ConnectedAppChatTurn[]; context: Record<string, unknown> }
    >
  >({});
  function getAppChat(slug: string) {
    if (!appChatsRef.current[slug]) {
      appChatsRef.current[slug] = {
        chatId: newIpChatId(),
        messages: [],
        context: {},
      };
    }
    return appChatsRef.current[slug];
  }
  function resetAppChats() {
    appChatsRef.current = {};
  }
  function updateAppContextFromBlocks(slug: string, blocks: Record<string, unknown>[]) {
    const sess = getAppChat(slug);
    for (const b of blocks) {
      if (b.type === "labResults" && b.query) {
        sess.context.lastLabQuery = b.query;
      }
      if (b.type === "patientDetails" && b.record && typeof b.record === "object") {
        const rec = b.record as Record<string, unknown>;
        if (rec.ipNo || rec.regNo) {
          sess.context.lastPatient = { ipNo: rec.ipNo, regNo: rec.regNo, date: rec.date };
        }
      }
      if (b.type === "labLookup" && b.found) {
        sess.context.lastLookup = {
          day: b.day,
          lookupId: b.lookupId,
          id: b.id,
          name: (b.patient as Record<string, unknown> | undefined)?.name,
        };
      }
    }
  }
  const privateSearch = !!patientQuery || !!files.length;
  function exitPatientSearch() {
    ask("");
    setPatientQuery(undefined);
    setResult(undefined);
    setExternalReports([]);
    setExternalBlocksList([]);
    setMentionNotes([]);
    resetAppChats();
    setRows([]);
    setFiles([]);
    inputRef.current?.focus();
  }
  const [rows, setRows] = useState<RequestLogItem[]>([]);
  const [spot, move] = useState<{ left: number; top: number }>();
  const run = useRef(0);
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
    const rawInput = input.trim();
    const parsedMentions = parseMentions(rawInput, mentionableApps);
    const mentionedApps = parsedMentions.mentions;
    const nonPlatformMentions = mentionedApps.filter((a) => !a.isPlatform);
    const onlyPlatformMention =
      mentionedApps.length === 1 && mentionedApps[0].isPlatform;
    const q = parsedMentions.strippedQuery || rawInput;
    const lower = q.toLowerCase(),
      terms = searchTerms(q);
    const lookup = documentLookup(q, patientQuery, !!files.length);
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
    setCopilotTrace(null);
    setCustomReport(null);
    setExternalReports([]);
    setExternalBlocksList([]);
    setMentionNotes([]);
    setResult(undefined);
    ask("");
    setCursorPos(0);
    setMentionDismissed(false);
    setEngaged(true);
    setConfirmClear(false);
    add(lookup?.label ?? (files.length ? "Search with attached PDFs" : rawInput), true);
    setStep("Thinking…");
    const history = guide.history.current;
    const here = guide.live.current;
    const last = here.report;
    try {
      if (mentionedApps.length > 0 && !parsedMentions.strippedQuery) {
        const items = mentionedApps.map((app) => {
          if (app.isPlatform) {
            return {
              slug: app.slug,
              text: 'Platform selected. Ask about gateway traffic, WATI delivery, AI usage, errors, or webhooks — e.g. "@apiman today status".',
            };
          }
          if (app.connected && app.hasAssistant && app.credentialsConfigured) {
            const sample =
              app.sampleQuestions?.[0] ?? "show today's discharges";
            return {
              slug: app.slug,
              text: `Selected (Live AI). Ask anything directly — e.g. "@${app.slug} ${sample}".`,
            };
          }
          return { slug: app.slug, text: buildNoAppInfoLine(app) };
        });
        const unavailableNotes = mentionedApps
          .filter((a) => !a.isPlatform && !(a.connected && a.hasAssistant && a.credentialsConfigured))
          .map((a) => ({
            slug: a.slug,
            name: a.name,
            status: appStatusMeta(a).label,
            text: buildNoAppInfoLine(a),
          }));
        setMentionNotes(unavailableNotes);
        say(formatPerAppMentionReply(items));
        return;
      }
      if (lookup) {
        // add() displays only the safe summary in this tab. say() can also
        // save a turn and send its text to a browser voice.
        pendingQuestion.current = "";
        if (!permitted) {
          add("Only an organization owner or admin can search patient reports.");
          return;
        }
        const liveTargetedApps = nonPlatformMentions.filter(
          (a) => a.connected && a.hasAssistant && a.credentialsConfigured,
        );
        const offlineTargetedApps = nonPlatformMentions.filter(
          (a) => !(a.connected && a.hasAssistant && a.credentialsConfigured),
        );
        // OP Report exposes public UHID PDF lookup even before Ask AI creds are set.
        const publicPdfOnlyOpTarget =
          nonPlatformMentions.length > 0 &&
          liveTargetedApps.length === 0 &&
          lookup.query.op === "uhid" &&
          nonPlatformMentions.some((a) => a.slug === "op-report");
        if (
          nonPlatformMentions.length > 0 &&
          liveTargetedApps.length === 0 &&
          !publicPdfOnlyOpTarget
        ) {
          const notes = offlineTargetedApps.map((a) => ({
            slug: a.slug,
            name: a.name,
            status: appStatusMeta(a).label,
            text: buildNoAppInfoLine(a),
          }));
          setMentionNotes(notes);
          add(
            formatPerAppMentionReply(
              notes.map((n) => ({ slug: n.slug, text: n.text })),
            ),
          );
          return;
        }
        setPatientQuery(lookup.query);
        try {
          const report = await checkDocuments(
            lookup, org.organizationId, csrf, files, check, setStep, fetchAnalyticsRequests,
          );
          check();
          setResult(report);
          let extSummary = "";
          const allowConnectedLookup = !onlyPlatformMention;
          const lookupApps =
            nonPlatformMentions.length > 0
              ? nonPlatformMentions
              : mentionableApps.filter((a) => !a.isPlatform);
          const foundReports: ExternalPatientReport[] = [];
          const foundBlocks: Array<{
            appSlug: string;
            reply: string;
            blocks: Record<string, unknown>[];
          }> = [];
          const notes: Array<{
            slug: string;
            name: string;
            status: string;
            text: string;
          }> = [];
          if (allowConnectedLookup && !lookup.local && lookup.query.op !== "clarify") {
            if (lookup.query.op === "ip" || lookup.query.op === "uhid") {
              for (const app of lookupApps) {
                if (lookup.query.op === "ip" && app.slug === "op-report") {
                  continue;
                }
                if (!app.connected) continue;
                setStep(`Checking @${app.slug} PDFs…`);
                const ext = await fetchConnectedAppReports(
                  org.organizationId,
                  csrf,
                  app.slug,
                  lookup.query.op === "ip"
                    ? { ipnumber: lookup.query.term }
                    : { uhid: lookup.query.term, lab: true, summary: app.slug !== "op-report" },
                ).catch(() => null);
                check();
                if (ext?.ok && ext.patient) {
                  foundReports.push({ ...ext, app: ext.app || app.slug });
                  extSummary += ` @${app.slug}: Found ${app.slug === "op-report" ? "OP Lab PDF" : "Lab/Discharge Summary PDFs"} for ${ext.patient.ipNo || ext.patient.uhid || lookup.query.term}.`;
                }
              }
              if (foundReports.length) setExternalReports(foundReports);
            }
            if (!report.archive?.items.length) {
              for (const app of lookupApps) {
                if (lookup.query.op === "ip" && app.slug === "op-report") {
                  if (nonPlatformMentions.length === 0) {
                    notes.push({
                      slug: app.slug,
                      name: app.name,
                      status: "OP only",
                      text: "OP Report only tracks outpatient UHID lab orders (no IP numbers or discharge summaries).",
                    });
                  }
                  continue;
                }
                const isLive =
                  app.connected && app.hasAssistant && app.credentialsConfigured;
                if (!isLive) {
                  notes.push({
                    slug: app.slug,
                    name: app.name,
                    status: appStatusMeta(app).label,
                    text: buildNoAppInfoLine(app),
                  });
                  continue;
                }
                setStep(`Querying @${app.slug} AI…`);
                const sess = getAppChat(app.slug);
                const nextTurns: ConnectedAppChatTurn[] = [
                  ...sess.messages,
                  { role: "user" as const, content: q },
                ].slice(-16);
                const appRes = await queryConnectedApp(
                  org.organizationId,
                  csrf,
                  app.slug,
                  "assistant",
                  q,
                  {
                    messages: nextTurns,
                    chatId: sess.chatId,
                    context: sess.context,
                  },
                ).catch(() => null);
                check();
                if (appRes?.ok && (appRes.reply || (appRes.blocks && appRes.blocks.length > 0))) {
                  const blocks = Array.isArray(appRes.blocks) ? appRes.blocks : [];
                  updateAppContextFromBlocks(app.slug, blocks);
                  sess.messages = [
                    ...nextTurns,
                    { role: "assistant" as const, content: (appRes.reply || "").slice(0, 2000) },
                  ].slice(-16);
                  foundBlocks.push({
                    appSlug: app.slug,
                    reply: appRes.reply || "",
                    blocks,
                  });
                  extSummary += ` Loaded results from @${app.slug} below.`;
                }
              }
              if (foundBlocks.length) setExternalBlocksList(foundBlocks);
            }
          }
          if (allowConnectedLookup && notes.length > 0) {
            setMentionNotes(notes);
            extSummary +=
              "\n" + notes.map((n) => `@${n.slug}: ${n.text}`).join("\n");
          }
          add(
            extSummary && report.archive?.checked === 0
              ? `No local WATI archive enabled yet.${extSummary}`
              : report.summary + extSummary,
          );
        } catch {
          if (id === run.current)
            add("I couldn’t finish the search. Check your session and access to the document service.");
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
      pendingQuestion.current = files.length ? "" : q;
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
      const explicitAppTargets =
        nonPlatformMentions.length > 0 &&
        !isGatewayMetricQuery(q) &&
        !modelQuestion &&
        !localSearch &&
        !files.length;
      const commonAppCall =
        !cloud &&
        mentionedApps.length === 0 &&
        !modelQuestion &&
        !localSearch &&
        !files.length
          ? detectConnectedAppLocalQuery(q)
          : undefined;
      if (explicitAppTargets || commonAppCall) {
        if (!permitted) {
          say("Only an organization owner or admin can query connected application data.");
          return;
        }
        const targets = explicitAppTargets
          ? nonPlatformMentions
          : mentionableApps.filter((a) => !a.isPlatform);
        const replyItems: Array<{ slug: string; text: string }> = [];
        const notes: Array<{
          slug: string;
          name: string;
          status: string;
          text: string;
        }> = [];
        const sources: string[] = [];
        const tools: CopilotToolCall[] = [];
        const blockResults: Array<{
          appSlug: string;
          reply: string;
          blocks: Record<string, unknown>[];
        }> = [];
        const isDischargeOnlyCommon =
          !explicitAppTargets &&
          /\bdischarg(?:e|es|ed)\b|\bno summary\b/i.test(q) &&
          !/\b(op[\s_-]*report|opreport|outpatient)\b/i.test(q);
        for (const app of targets) {
          if (isDischargeOnlyCommon && app.slug === "op-report") {
            const text =
              "No discharge summaries in OP Report — it tracks outpatient lab orders and OP Lab Report PDFs only.";
            replyItems.push({ slug: app.slug, text });
            notes.push({
              slug: app.slug,
              name: app.name,
              status: "OP only",
              text,
            });
            continue;
          }
          const isLive =
            app.connected && app.hasAssistant && app.credentialsConfigured;
          const isHealthAsk =
            /\b(health|online|alive|ping|up|working|status)\b/i.test(q) &&
            !/\b(discharge|discharges|lab|aosta|his|emr|whatsapp|patient|export|summary|button|red|blue|help|manual|pending|token|op[\s_-]*visit)\b/i.test(
              q,
            );
          if (!isLive && !(app.connected && app.hasHealth && isHealthAsk)) {
            const text = buildNoAppInfoLine(app);
            replyItems.push({ slug: app.slug, text });
            notes.push({
              slug: app.slug,
              name: app.name,
              status: appStatusMeta(app).label,
              text,
            });
            if (!sources.includes("apiman")) sources.push("apiman");
            continue;
          }
          const mode =
            commonAppCall?.app === app.slug
              ? commonAppCall.mode
              : isHealthAsk
                ? "health"
                : "assistant";
          setStep(
            mode === "health"
              ? `Checking @${app.slug} health…`
              : `Querying @${app.slug} directly…`,
          );
          const sess = getAppChat(app.slug);
          const nextTurns: ConnectedAppChatTurn[] =
            mode === "assistant"
              ? [...sess.messages, { role: "user" as const, content: q }].slice(-16)
              : [];
          const appRes = await queryConnectedApp(
            org.organizationId,
            csrf,
            app.slug,
            mode,
            q,
            mode === "assistant"
              ? {
                  messages: nextTurns,
                  chatId: sess.chatId,
                  context: sess.context,
                }
              : undefined,
          ).catch(() => null);
          check();
          tools.push({
            tool: "query_connected_app",
            args: { app: app.slug, mode },
          });
          if (!sources.includes(`app:${app.slug}`)) {
            sources.push(`app:${app.slug}`);
          }
          if (!appRes) {
            replyItems.push({
              slug: app.slug,
              text: `I couldn't reach @${app.slug} just now.`,
            });
            continue;
          }
          if (mode === "health") {
            replyItems.push({
              slug: app.slug,
              text: appRes.ok
                ? `Online and healthy (HTTP ${appRes.http_status ?? 200}, ${appRes.latency_ms ?? 0} ms).`
                : `Health check returned ${appRes.http_status ? `HTTP ${appRes.http_status}` : appRes.error || "unreachable"}.`,
            });
            continue;
          }
          if (
            appRes.ok &&
            (appRes.reply || (appRes.blocks && appRes.blocks.length > 0))
          ) {
            const blocks = Array.isArray(appRes.blocks) ? appRes.blocks : [];
            updateAppContextFromBlocks(app.slug, blocks);
            sess.messages = [
              ...nextTurns,
              {
                role: "assistant" as const,
                content: (appRes.reply || "").slice(0, 2000),
              },
            ].slice(-16);
            blockResults.push({
              appSlug: app.slug,
              reply: appRes.reply || "",
              blocks,
            });
            replyItems.push({
              slug: app.slug,
              text: appRes.reply || "Done — see cards below.",
            });
          } else {
            replyItems.push({
              slug: app.slug,
              text:
                appRes.message ||
                `No info right now (${appRes.error || "unavailable"}).`,
            });
          }
        }
        if (blockResults.length) setExternalBlocksList(blockResults);
        if (explicitAppTargets && mentionedApps.some((a) => a.isPlatform)) {
          replyItems.push({
            slug: "apiman",
            text: 'For gateway metrics, include a gateway keyword (e.g. "wati calls today", "gemini errors", or switch on Cloud AI).',
          });
          if (!sources.includes("apiman")) sources.push("apiman");
        }
        setMentionNotes(notes);
        setCopilotTrace({
          thought: explicitAppTargets
            ? `Answered specifically for ${mentionedApps.map((a) => `@${a.slug}`).join(", ")}.`
            : `Common question checked across all registered apps (${targets.map((a) => `@${a.slug}`).join(", ")}).`,
          tools,
          sources,
        });
        say(formatPerAppMentionReply(replyItems));
        return;
      }
      let plan: Record<string, string> = {};
      if (cloud && !modelQuestion && !localSearch && !files.length) {
        setStep("Investigating live APIMAN data…");
        const resp = await fetch(
          "/api/v1/organizations/" + org.organizationId + "/assistant",
          {
            method: "POST",
            headers: {
              "Content-Type": "application/json",
              "X-CSRF-Token": csrf,
            },
            body: JSON.stringify({
              question: rawInput,
              screen,
              timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
              tz_offset_minutes: new Date().getTimezoneOffset(),
              target_apps:
                mentionedApps.length > 0
                  ? mentionedApps.map((a) => a.slug)
                  : undefined,
              focus: Object.entries(focusRef.current)
                .filter(([, v]) => !!v)
                .map(([k, v]) => `${k}=${v}`)
                .join(", "),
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
            signal: AbortSignal.timeout(70000),
          },
        ).catch(() => null);
        check();
        if (resp?.ok) {
          const rawJson = await resp.json().catch(() => null);
          check();
          const copilot = parseCopilotResponse(rawJson);
          if (copilot) {
            if (copilot.focusUpdates) {
              focusRef.current = { ...focusRef.current, ...copilot.focusUpdates };
            }
            if (copilot.routeToPatientSearch) {
              setCopilotTrace(null);
              if (permitted) {
                setPatientQuery({ op: "clarify", term: "", until: Date.now(), period: "" });
              }
              say(copilot.reply, copilot.captionsSummary);
              return;
            }
            if (copilot.toolCalls.length > 0 || copilot.uiActions.length > 0) {
              setCopilotTrace(
                copilot.toolCalls.length > 0 ||
                  copilot.thoughtSummary ||
                  copilot.knowledgeSources.length > 0
                  ? {
                      thought: copilot.thoughtSummary,
                      tools: copilot.toolCalls,
                      sources: copilot.knowledgeSources,
                    }
                  : null,
              );
              let activePeriod: Period | "custom" = copilot.period ?? "today";
              let activeRange = preset(copilot.period ?? "today");
              for (const action of copilot.uiActions) {
                await applyUiAction(action);
              }
              say(copilot.reply, copilot.captionsSummary);
              return;
              async function applyUiAction(action: UiAction) {
                if (action.type === "OPEN_PATIENT_SEARCH") {
                  if (permitted) {
                    setPatientQuery({ op: "clarify", term: "", until: Date.now(), period: "" });
                  }
                  return;
                }
                if (action.type === "SET_SERVICE_THEME") {
                  window.dispatchEvent(
                    new CustomEvent("apiman-theme", { detail: { service: action.service } }),
                  );
                  return;
                }
                if (action.type === "NAVIGATE") {
                  const dest = routeToScreen(action.route);
                  if (!dest) return;
                  const navSelector = menu(dest);
                  if (document.querySelector(navSelector) && screen !== dest) {
                    guide.navigating.current = true;
                    await point(navSelector, true);
                  }
                  return;
                }
                if (action.type === "NAV_HISTORY") {
                  const synthetic = action.restore_label
                    ? `back to ${action.restore_label}`
                    : `back ${action.steps_back ?? 1} steps`;
                  const idx = previousIndex(history, synthetic);
                  if (idx >= 0 && history[idx]) {
                    await restore(history[idx]);
                    if (!action.restore_label) history.splice(idx + 1);
                  }
                  return;
                }
                if (action.type === "SCROLL_TO") {
                  await performScroll(action.target, action.direction, check);
                  return;
                }
                if (action.type === "SET_FILTERS") {
                  const customWin =
                    action.from && action.to
                      ? parseFromToWindow(action.from, action.to)
                      : null;
                  const nextPeriod: Period | "custom" = customWin
                    ? "custom"
                    : action.period === "custom"
                      ? activePeriod
                      : (action.period ?? activePeriod);
                  const nextRange = customWin
                    ? customWin.range
                    : nextPeriod === "custom"
                      ? activeRange
                      : preset(nextPeriod);
                  activePeriod = nextPeriod;
                  activeRange = nextRange;
                  const appSelect = document.querySelector<HTMLSelectElement>(
                    root + ' [aria-label="Filter application"]',
                  );
                  const matchedAppId = action.app
                    ? Array.from(appSelect?.options ?? []).find(
                        (opt) =>
                          opt.value &&
                          (opt.text.toLowerCase() === action.app ||
                            opt.text.toLowerCase().replace(/\s+/g, "-") === action.app ||
                            opt.value.toLowerCase() === action.app),
                      )?.value
                    : undefined;
                  const nextProvider = action.provider;
                  const watiChannel =
                    nextProvider === "wati"
                      ? resolveWatiChannel(action.sent, action.webhook)
                      : undefined;
                  const nextOutcome = action.outcome ?? "all";
                  window.dispatchEvent(
                    new CustomEvent("apiman-filter", {
                      detail: {
                        period: nextPeriod,
                        range: nextRange,
                        applicationId: matchedAppId,
                        providerSlug: nextProvider,
                        watiChannel,
                        watiSent: action.sent,
                        watiWebhook: action.webhook,
                        outcome: nextOutcome,
                        statusFilter: action.event_status ?? action.status ?? "",
                        section: action.section,
                      },
                    }),
                  );
                  if (action.app) focusRef.current.app = action.app;
                  if (nextProvider) {
                    focusRef.current.provider = nextProvider;
                    window.dispatchEvent(
                      new CustomEvent("apiman-theme", { detail: { service: nextProvider } }),
                    );
                  }
                  if (action.from && action.to) {
                    focusRef.current.date_range = `${action.from} to ${action.to}`;
                  } else if (action.period) {
                    focusRef.current.date_range = action.period;
                  }
                  return;
                }
                if (action.type === "OPEN_CALL_MODAL") {
                  const range = activeRange;
                  const res = await fetchAnalyticsRequests(org.organizationId, {
                    range,
                    limit: 100,
                  });
                  check();
                  if (res.ok) {
                    const hit = res.data.find((row) => row.requestId === action.trace_id);
                    if (hit) {
                      setModalCallTab(action.tab ?? "overview");
                      setModalCall(hit);
                      focusRef.current.trace_id = action.trace_id;
                    }
                  }
                  return;
                }
                if (action.type === "CLICK_ELEMENT" || action.type === "HIGHLIGHT_ELEMENT") {
                  if (!isSafeClickLabel(action.label)) return;
                  const target = await findSafeElement(action.label, check);
                  if (!target) return;
                  const elLabel = [
                    target.getAttribute("aria-label") ?? "",
                    target.getAttribute("title") ?? "",
                    target.textContent ?? "",
                  ].join(" ");
                  if (!isSafeClickLabel(elLabel)) return;
                  target.scrollIntoView({ block: "center", behavior: "smooth" });
                  const rect = target.getBoundingClientRect();
                  move({
                    left: rect.left + rect.width / 2,
                    top: rect.top + rect.height / 2,
                  });
                  await delay(420);
                  target.animate?.(
                    [
                      { outline: "3px solid var(--teal)" },
                      { outline: "3px solid transparent" },
                    ],
                    700,
                  );
                  if (action.type === "CLICK_ELEMENT" && !(target as HTMLButtonElement).disabled) {
                    target.click();
                  }
                  await delay(260);
                  return;
                }
                if (action.type === "GENERATE_REPORT") {
                  const spec: ReportSpec = {
                    format: action.format,
                    title: action.title,
                    subtitle: action.subtitle,
                    theme: action.theme,
                    summary: action.summary,
                    columns: action.columns,
                    rows: action.rows,
                    include_totals_row: action.include_totals_row,
                  };
                  setCustomReport(spec);
                  try {
                    await downloadCustomReport(spec);
                  } catch {
                    // Preview card remains available for manual retry.
                  }
                }
              }
            }
            plan = {
              answer: copilot.reply,
              screen: copilot.screen ?? "",
              provider: copilot.provider ?? "",
              period: copilot.period ?? "",
              outcome: copilot.outcome ?? "",
            };
          }
        }
      }
      check();

      // Local-mode direct UI actions: scroll, click, highlight
      async function performScroll(
        rawTarget: string | undefined,
        direction: "up" | "down" | "top" | "bottom" | undefined,
        checkFn: () => void,
      ): Promise<boolean> {
        checkFn();
        if (direction === "top" || (!rawTarget && direction === undefined)) {
          window.scrollTo({ top: 0, behavior: "smooth" });
          return true;
        }
        if (direction === "bottom") {
          window.scrollTo({ top: document.documentElement.scrollHeight, behavior: "smooth" });
          return true;
        }
        if (direction === "up" && !rawTarget) {
          window.scrollBy({ top: -Math.round(window.innerHeight * 0.72), behavior: "smooth" });
          return true;
        }
        if (direction === "down" && !rawTarget) {
          window.scrollBy({ top: Math.round(window.innerHeight * 0.72), behavior: "smooth" });
          return true;
        }
        const needle = (rawTarget ?? "").trim().toLowerCase();
        if (!needle) return false;
        const pane = document.querySelector(visiblePane) ?? document.querySelector("main") ?? document.body;
        const candidates = Array.from(
          pane.querySelectorAll<HTMLElement>("h1, h2, h3, h4, section, table, tr, button, label, [aria-label]"),
        ).filter((el) => !el.closest(".apiman-guide") && el.getBoundingClientRect().height > 0);
        const match = candidates
          .map((el) => ({
            el,
            text: `${el.getAttribute("aria-label") ?? ""} ${el.textContent ?? ""}`.replace(/\s+/g, " ").trim().toLowerCase(),
          }))
          .filter((c) => c.text.includes(needle))
          .sort((a, b) => a.text.length - b.text.length)[0]?.el;
        if (!match) return false;
        match.scrollIntoView({ block: "center", behavior: "smooth" });
        await wait(240);
        checkFn();
        const rect = match.getBoundingClientRect();
        move({ left: rect.left + Math.min(rect.width / 2, 180), top: rect.top + rect.height / 2 });
        match.animate?.(
          [
            { outline: "3px solid var(--teal)" },
            { outline: "3px solid transparent" },
          ],
          900,
        );
        await delay(300);
        return true;
      }

      async function findSafeElement(
        rawLabel: string,
        checkFn: () => void,
      ): Promise<HTMLElement | null> {
        const needle = rawLabel.trim().toLowerCase();
        if (!needle || !isSafeClickLabel(needle)) return null;
        const candidateSelector =
          'button, a, [role="tab"], [role="button"], summary, label:has(input[type="checkbox"]), input[type="checkbox"], select';
        for (let attempt = 0; attempt < 10; attempt++) {
          checkFn();
          const scopes = [
            document.querySelector(visiblePane),
            document.querySelector("header"),
            document.querySelector('.workspace-nav[aria-label="Control plane sections"]'),
            document.querySelector("main"),
          ].filter((s): s is Element => !!s);
          let exact: HTMLElement | null = null;
          let partial: HTMLElement | null = null;
          let partialLen = Infinity;
          for (const scopeEl of scopes) {
            for (const el of scopeEl.querySelectorAll<HTMLElement>(candidateSelector)) {
              if (el.closest(".apiman-guide")) continue;
              const rect = el.getBoundingClientRect();
              if (rect.width === 0 || rect.height === 0) continue;
              if ((el as HTMLButtonElement).disabled) continue;
              const aria = (el.getAttribute("aria-label") ?? "").trim().toLowerCase();
              const titleAttr = (el.getAttribute("title") ?? "").trim().toLowerCase();
              const txt = (el.textContent ?? "").replace(/\s+/g, " ").trim().toLowerCase();
              if (!isSafeClickLabel(aria || txt || titleAttr)) continue;
              if (txt === needle || aria === needle || titleAttr === needle) {
                exact = el;
                break;
              }
              const combined = `${txt} ${aria} ${titleAttr}`;
              if (combined.includes(needle) && txt.length < partialLen) {
                partial = el;
                partialLen = txt.length;
              }
            }
            if (exact) break;
          }
          if (exact || partial) return exact ?? partial;
          await wait(70);
        }
        return null;
      }

      if (!cloud && !modelQuestion && !localSearch && !files.length) {
        const scrollMatch = q.match(/^\s*scroll(?:\s+to)?\s+(.+)$/i);
        if (scrollMatch) {
          const arg = scrollMatch[1].trim().toLowerCase();
          const dir =
            arg === "top" || arg === "up" || arg === "bottom" || arg === "down"
              ? arg
              : undefined;
          const ok = await performScroll(dir ? undefined : arg, dir, check);
          say(
            ok
              ? dir
                ? `Scrolled ${dir}.`
                : `Scrolled right to ${scrollMatch[1].trim()}.`
              : `I couldn't find "${scrollMatch[1].trim()}" on this screen.`,
          );
          return;
        }
        const clickMatch = q.match(/^\s*(click|highlight|focus)\s+(?:on\s+|the\s+)?(.+)$/i);
        if (clickMatch) {
          const verb = clickMatch[1].toLowerCase();
          const label = clickMatch[2].trim();
          if (!isSafeClickLabel(label)) {
            say("I won't click destructive or credential-changing actions for safety.");
            return;
          }
          const el = await findSafeElement(label, check);
          if (!el) {
            say(`I couldn't find a visible "${label}" control on this screen.`);
            return;
          }
          el.scrollIntoView({ block: "center", behavior: "smooth" });
          const rect = el.getBoundingClientRect();
          move({ left: rect.left + rect.width / 2, top: rect.top + rect.height / 2 });
          await delay(380);
          el.animate?.(
            [{ outline: "3px solid var(--teal)" }, { outline: "3px solid transparent" }],
            750,
          );
          if (verb === "click") el.click();
          say(verb === "click" ? `Clicked ${label}.` : `Highlighted ${label}.`);
          return;
        }
      }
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
      const naturalWindow = parseNaturalTimeRange(q, new Date());
      const analytics =
        modelQuestion ||
        followUp ||
        providerSlug ||
        localSearch ||
        !!naturalWindow ||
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
      const period: Period | "custom" = naturalWindow
        ? naturalWindow.period
        : Object.hasOwn(periods, plan.period)
          ? periods[plan.period]
          : (takeThere || followUp) && last && last.period !== "custom"
            ? last.period
            : "today";
      const targetRange = naturalWindow
        ? naturalWindow.range
        : preset(period === "custom" ? "today" : period);
      const outcome =
        /fail|error/i.test(q) || plan.outcome === "failed"
          ? "failed"
          : /succeed|success/i.test(q) || plan.outcome === "success"
            ? "success"
            : "all";
      const explicitOnlySent = /\bonly\s+sent\b|\bwithout\s+web\s*hook|\buncheck\s+web\s*hook/i.test(q);
      const explicitOnlyWebhook = /\bonly\s+web\s*hook|\bwithout\s+sent|\buncheck\s+sent/i.test(q);
      const explicitBoth = /\bboth\b|\bsent\s+(?:and|&|\+)\s*web\s*hook/i.test(q);
      const watiChannel =
        providerSlug === "wati"
          ? explicitBoth
            ? "sent_webhook"
            : explicitOnlyWebhook || (webhook && !/\bsent\b/i.test(q))
              ? "webhook"
              : explicitOnlySent || localSearch || (/\bsent|message\b/i.test(q) && !webhook)
                ? "sent"
                : followUp && last?.watiChannel
                  ? last.watiChannel
                  : "sent_webhook"
          : undefined;
      const app = document.querySelector<HTMLSelectElement>(
        root + ' [aria-label="Filter application"]',
      );
      const forcedAppSlug = nonPlatformMentions[0]?.slug;
      const appMatchLower = forcedAppSlug ? forcedAppSlug : lower;
      const applicationId =
        Array.from(app?.options ?? [])
          .filter(
            (o) =>
              o.value &&
              o.text.length > 2 &&
              (appMatchLower.includes(o.text.toLowerCase()) ||
                appMatchLower.includes(o.text.toLowerCase().replace(/\s+/g, "-")) ||
                (webhook &&
                  !forcedAppSlug &&
                  o.text.toLowerCase() === "apiman" &&
                  !/all app/i.test(q))),
          )
          .sort(
            (a, b) =>
              Number(appMatchLower.includes(b.text.toLowerCase())) -
                Number(appMatchLower.includes(a.text.toLowerCase())) ||
              b.text.length - a.text.length,
          )[0]?.value ??
        (!forcedAppSlug && followUp && !/all app/i.test(q) && !webhook
          ? last?.applicationId
          : undefined);
      if (period !== "custom") {
        await point(root + ' [data-period="' + period + '"]', true);
      } else {
        await point(root + " .traffic-toolbar");
      }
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
        range: targetRange,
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
      if (providerSlug) {
        window.dispatchEvent(
          new CustomEvent("apiman-theme", { detail: { service: providerSlug } }),
        );
      }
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
      setCopilotTrace({
        thought: "Read from APIMAN gateway logs and analytics (platform knowledge).",
        tools: [],
        sources: ["apiman"],
      });
      const appBreakdownLine =
        !applicationId && summary?.ok
          ? formatGatewayAppBreakdown(summary.data.byApplication, mentionableApps)
          : "";
      say(
        prefix +
          (naturalWindow && period === "custom" ? `Window: ${naturalWindow.label}. ` : "") +
          (summary?.ok
            ? summaryAnswer(summary.data, outcome) +
              (providerSlug === "wati"
                ? ` WATI delivery: ${summary.data.watiDelivery.delivered} delivered, ${summary.data.watiDelivery.read} read, ${summary.data.watiDelivery.failed} delivery failed, ${summary.data.watiDelivery.webhookEvents} webhook events.`
                : "") +
              (appBreakdownLine ? ` ${appBreakdownLine}` : "") +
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
          answer={captionText || answer}
          visible={captions}
          voice={voice && !privateSearch}
          onToggleVoice={() => speak((v) => !v)}
          onDismiss={() => {
            setAnswer("");
            setCaptionText("");
          }}
        />
      )}
      {modalCall &&
        createPortal(
          <CallDialog
            row={modalCall}
            initialTab={modalCallTab}
            close={() => setModalCall(null)}
          />,
          document.body,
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
                        exitPatientSearch();
                        setAnswer("");
                        setCustomReport(null);
                        setCopilotTrace(null);
                        focusRef.current = {};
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
              {cloud && !privateSearch && (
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
                      Type <strong>@</strong> to pick an app, or ask across all apps.
                    </small>
                    {permitted && (
                      <>
                        <button onClick={() => void submit("Check patient data")}>
                          IP &amp; OP Report AI (Lab, Discharge &amp; AOSTA)
                        </button>
                        <button onClick={() => void submit("Show today's discharges")}>
                          Today&apos;s discharges (ip-report)
                        </button>
                        <button onClick={() => void submit("Show archived WATI files")}>
                          Browse WATI archive
                        </button>
                      </>
                    )}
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
                {permitted &&
                  externalReports.map((rep, rIdx) => {
                    if (!rep.ok || !rep.patient) return null;
                    const slug = rep.app || "ip-report";
                    const origin =
                      slug === "op-report"
                        ? "https://opreport.mapims.edu.in"
                        : "https://ipreport.mapims.edu.in";
                    const label = slug === "op-report" ? "OP Report" : "IP Report";
                    return (
                      <section
                        key={`${slug}-${rIdx}`}
                        className="archive-report"
                        aria-label={`${label} portal files`}
                      >
                        <div className="ip-report-blocks-head">
                          <b>
                            {label} · {rep.patient.name || "Patient"}{" "}
                            {rep.patient.ipNo
                              ? `(${rep.patient.ipNo})`
                              : rep.patient.uhid
                                ? `(UHID ${rep.patient.uhid})`
                                : ""}
                          </b>
                          <span className="copilot-source-badge" data-source="app">
                            {slug} app
                          </span>
                        </div>
                        <small>
                          {[
                            rep.patient.uhid ? `UHID ${rep.patient.uhid}` : "",
                            rep.patient.department || "",
                            rep.patient.dischargeDate
                              ? `Discharged ${rep.patient.dischargeDate}`
                              : rep.patient.date
                                ? `Date ${rep.patient.date}`
                                : "",
                          ]
                            .filter(Boolean)
                            .join(" · ")}
                        </small>
                        <div className="guide-exports">
                          {rep.reports?.lab?.available &&
                            isSafeHttpsUrl(rep.reports.lab.downloadUrl, origin) && (
                              <a
                                className="guide-link-btn"
                                href={rep.reports.lab.downloadUrl!}
                                target="_blank"
                                rel="noopener noreferrer"
                              >
                                Lab PDF
                              </a>
                            )}
                          {slug !== "op-report" &&
                            rep.reports?.summary?.available &&
                            isSafeHttpsUrl(rep.reports.summary.downloadUrl, origin) && (
                              <a
                                className="guide-link-btn"
                                href={rep.reports.summary.downloadUrl!}
                                target="_blank"
                                rel="noopener noreferrer"
                              >
                                Discharge Summary PDF
                              </a>
                            )}
                          {slug !== "op-report" &&
                            rep.reports?.zip?.available &&
                            isSafeHttpsUrl(rep.reports.zip.downloadUrl, origin) && (
                              <a
                                className="guide-link-btn"
                                href={rep.reports.zip.downloadUrl!}
                                target="_blank"
                                rel="noopener noreferrer"
                              >
                                Download ZIP
                              </a>
                            )}
                        </div>
                      </section>
                    );
                  })}
                {permitted &&
                  externalBlocksList.map((entry, idx) => (
                    <IpReportBlocks
                      key={`${entry.appSlug}-${idx}`}
                      appSlug={entry.appSlug}
                      reply={entry.reply}
                      blocks={entry.blocks}
                      orgId={org.organizationId}
                      csrf={csrf}
                    />
                  ))}
                {mentionNotes.length > 0 && (
                  <section className="archive-report guide-mention-notes" aria-label="Other application availability">
                    {mentionNotes.map((note) => (
                      <div key={note.slug} className="guide-mention-note-row">
                        <div className="guide-mention-note-head">
                          <strong>@{note.slug}</strong>
                          <span className="guide-mention-badge" data-kind="gateway_only">
                            {note.status}
                          </span>
                        </div>
                        <small>{note.text}</small>
                      </div>
                    ))}
                  </section>
                )}
                {permitted && result?.archive && result.archive.items.length > 0 && (
                  <ArchiveResults report={result.archive} org={org.organizationId} csrf={csrf} />
                )}
                {permitted && result?.archive?.checked === 0 &&
                  result.archive.query.since === undefined && (
                    <details className="archive-report">
                      <summary>Why are WATI reports missing?</summary>
                      <small>
                        WATI traffic counts API calls. To collect reports, the server operator
                        must enable this organization in APIMAN_WATI_ARCHIVE_ORGS, approve
                        report link hosts in APIMAN_WATI_FILE_HOSTS and run the document reader.
                        Older sends need an import from eligible saved links.
                      </small>
                    </details>
                  )}
                {permitted && result?.local && result.local.length > 0 && (
                  <section className="archive-report">
                    <b>Attached PDFs {patientQuery?.patient && "· " + patientQuery.patient.term}</b>
                    <small>First matching line per file. Check the original report.</small>
                    <div className="guide-results">
                      {result.local.map((hit, i) => (
                        <article key={i}>
                          <strong>{hit.file} · Page {hit.page}</strong>
                          <blockquote>{hit.line}</blockquote>
                        </article>
                      ))}
                    </div>
                  </section>
                )}
                {permitted && result?.calls && result.calls.length > 0 && (
                  <section className="archive-report">
                    <b>Possible WATI send matches</b>
                    <div className="guide-results">
                      {result.calls.map((row) => <CallButton key={row.id} row={row} full />)}
                    </div>
                  </section>
                )}
                {permitted && patientQuery?.op === "clarify" && !busy && (
                  <div className="guide-exports" aria-label="Patient search options">
                    {[
                      "IP number",
                      "UHID",
                      "Patient name",
                      "PCV above",
                      "Show today's discharges",
                      "Is WhatsApp working right now?",
                      ...(files.length ? [] : ["Patient phone"]),
                    ].map((prefix) => (
                      <button
                        key={prefix}
                        onClick={() => {
                          if (prefix.includes("?")) {
                            void submit(prefix);
                          } else if (prefix.startsWith("Show ")) {
                            void submit(prefix);
                          } else {
                            ask(prefix + " ");
                            inputRef.current?.focus();
                          }
                        }}
                      >
                        {prefix}
                      </button>
                    ))}
                  </div>
                )}
                {!busy &&
                  copilotTrace &&
                  (copilotTrace.tools.length > 0 ||
                    copilotTrace.thought ||
                    copilotTrace.sources.length > 0) && (
                    <details className="copilot-trace">
                      <summary>
                        <span>
                          {copilotTrace.tools.length > 0
                            ? `Investigated ${copilotTrace.tools.length} live ${copilotTrace.tools.length === 1 ? "query" : "queries"}`
                            : "Knowledge source"}
                        </span>
                        {copilotTrace.sources.length > 0 && (
                          <span className="copilot-source-badges">
                            {copilotTrace.sources.map((src) => {
                              const kind = src.startsWith("app:")
                                ? "app"
                                : src === "web"
                                  ? "web"
                                  : "apiman";
                              const label = src.startsWith("app:")
                                ? `${src.slice(4)} app`
                                : src === "web"
                                  ? "Web"
                                  : "APIMAN";
                              return (
                                <span
                                  key={src}
                                  className="copilot-source-badge"
                                  data-source={kind}
                                >
                                  {label}
                                </span>
                              );
                            })}
                          </span>
                        )}
                      </summary>
                      {copilotTrace.thought && <p>{copilotTrace.thought}</p>}
                      {copilotTrace.tools.length > 0 && (
                        <ul>
                          {copilotTrace.tools.map((tc, idx) => (
                            <li key={`${tc.tool}-${idx}`}>
                              <code>{tc.tool}</code>
                            </li>
                          ))}
                        </ul>
                      )}
                    </details>
                  )}
                {!busy && customReport && (() => {
                  const evaluated = evaluateReport(customReport);
                  const { theme, rows: evalRows, totals } = evaluated;
                  return (
                    <section
                      className="copilot-report-card"
                      aria-label={customReport.title}
                      style={
                        {
                          "--report-primary": theme.primary,
                          "--report-accent": theme.accent,
                          "--report-header-fg": theme.headerText,
                        } as React.CSSProperties
                      }
                    >
                      <div className="copilot-report-head">
                        <div>
                          <strong>{customReport.title}</strong>
                          {customReport.subtitle && <small>{customReport.subtitle}</small>}
                        </div>
                        <button
                          type="button"
                          aria-label="Close report preview"
                          onClick={() => setCustomReport(null)}
                        >
                          <X size={14} />
                        </button>
                      </div>
                      {customReport.summary.length > 0 && (
                        <ul className="copilot-report-summary">
                          {customReport.summary.map((line, i) => (
                            <li key={i}>{line}</li>
                          ))}
                        </ul>
                      )}
                      <div className="copilot-report-scroll">
                        <table className="copilot-report-table">
                          <thead>
                            <tr>
                              {customReport.columns.map((col) => (
                                <th
                                  key={col.key}
                                  className={isNumericColumn(col) ? "num" : ""}
                                  title={col.formula ? `Formula: =${col.formula}` : undefined}
                                >
                                  {col.label}
                                  {col.formula ? " ƒ" : ""}
                                </th>
                              ))}
                            </tr>
                          </thead>
                          <tbody>
                            {evalRows.map((row, rIdx) => (
                              <tr key={rIdx}>
                                {customReport.columns.map((col) => (
                                  <td key={col.key} className={isNumericColumn(col) ? "num" : ""}>
                                    {formatReportValue(row[col.key], col.type)}
                                  </td>
                                ))}
                              </tr>
                            ))}
                            {totals && (
                              <tr className="copilot-report-total">
                                {customReport.columns.map((col) => (
                                  <td key={col.key} className={isNumericColumn(col) ? "num" : ""}>
                                    {formatReportValue(totals[col.key], col.type)}
                                  </td>
                                ))}
                              </tr>
                            )}
                          </tbody>
                        </table>
                      </div>
                      <div className="guide-exports copilot-report-actions">
                        {(
                          [
                            ["excel", "Excel"],
                            ["pdf", "PDF"],
                            ["csv", "CSV"],
                            ["json", "JSON"],
                          ] as [ReportFormat, string][]
                        ).map(([fmt, label]) => (
                          <button
                            key={fmt}
                            type="button"
                            onClick={() => void downloadCustomReport(customReport, fmt)}
                          >
                            {label}
                          </button>
                        ))}
                      </div>
                    </section>
                  );
                })()}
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
                  exitPatientSearch();
                  useCloud(false);
                  setBusy(false);
                  move(undefined);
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
                disabled={privateSearch}
                aria-pressed={voice && !privateSearch}
                title={privateSearch ? "Voice paused during private search" : voice ? "Voice replies on" : "Voice replies off"}
                onClick={() => speak(!voice)}
              >
                {voice && !privateSearch ? <Volume2 size={15} /> : <VolumeX size={15} />}
              </button>
              {permitted && (
                <button
                  type="button"
                  aria-label="Patient search"
                  title="Search patient reports"
                  aria-pressed={!!patientQuery}
                  disabled={busy}
                  onClick={() => {
                    if (patientQuery) exitPatientSearch();
                    else void submit("Check patient data");
                  }}
                >
                  <ContactRound size={15} />
                </button>
              )}
              {org.role === "owner" && (
                <button
                  type="button"
                  aria-label={cloud && !privateSearch ? "Cloud AI: Groq / Gemini" : "Local only mode"}
                  aria-pressed={cloud && !privateSearch}
                  title={
                    cloud && !privateSearch
                      ? "Groq / Gemini enabled (click for Local only)"
                      : "Local only — AI sends non-search questions to Groq or Gemini when enabled"
                  }
                  disabled={privateSearch || busy}
                  onClick={() => useCloud(!cloud)}
                >
                  {cloud && !privateSearch ? <Sparkles size={15} /> : <Shield size={15} />}
                </button>
              )}
              <button
                type="button"
                disabled={busy || privateSearch}
                aria-label={`Memory ${memory.enabled && !privateSearch ? "on" : "paused"}`}
                aria-pressed={memory.enabled && !privateSearch}
                title={
                  privateSearch ? "Memory paused during private search" : memory.enabled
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
          {permitted && privateSearch && (
            <div className="guide-private">
              <Shield size={14} />
              <span>
                {files.length ? "Attached PDFs" : "IP Report AI · AOSTA HIS / Lab / Discharge"} · No APIMAN cloud/memory
              </span>
              <button type="button" disabled={busy} onClick={exitPatientSearch}>
                Exit
              </button>
            </div>
          )}
          {activeMention && filteredMentions.length > 0 && (
            <div
              className="guide-mentions"
              role="listbox"
              aria-label="Mention an application"
            >
              <div className="guide-mentions-head">
                <span>Applications</span>
                <small>↑↓ to move · Enter to select</small>
              </div>
              {filteredMentions.map((app, idx) => {
                const meta = appStatusMeta(app);
                return (
                  <button
                    key={app.slug}
                    type="button"
                    role="option"
                    aria-selected={idx === mentionIndex}
                    className={
                      "guide-mention-item" +
                      (idx === mentionIndex ? " is-active" : "")
                    }
                    onMouseEnter={() => setMentionIndex(idx)}
                    onMouseDown={(e) => {
                      e.preventDefault();
                      pickMention(app);
                    }}
                  >
                    <span
                      className="guide-mention-avatar"
                      data-kind={meta.kind}
                      aria-hidden
                    >
                      {monogramForApp(app)}
                    </span>
                    <span className="guide-mention-text">
                      <span className="guide-mention-top">
                        <strong>@{app.slug}</strong>
                        <span
                          className="guide-mention-badge"
                          data-kind={meta.kind}
                        >
                          {meta.label}
                        </span>
                      </span>
                      <small>
                        {app.name} · {meta.hint}
                      </small>
                    </span>
                  </button>
                );
              })}
            </div>
          )}
          {inputMentions.length > 0 && (
            <div className="guide-target-chips" aria-label="Target applications">
              {inputMentions.map((app) => {
                const meta = appStatusMeta(app);
                return (
                  <span
                    key={app.slug}
                    className="guide-target-chip"
                    data-kind={meta.kind}
                  >
                    <span>@{app.slug}</span>
                    <small>{meta.label}</small>
                    <button
                      type="button"
                      aria-label={`Remove @${app.slug}`}
                      onClick={() => {
                        const updated = removeMentionFromText(question, app.slug);
                        ask(updated);
                        setCursorPos(updated.length);
                        inputRef.current?.focus();
                      }}
                    >
                      <X size={11} />
                    </button>
                  </span>
                );
              })}
            </div>
          )}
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
              placeholder={
                privateSearch
                  ? "IP, UHID, patient name or lab test…"
                  : "Ask anything, or type @ to pick an app…"
              }
              autoComplete="off"
              spellCheck={false}
              value={question}
              onChange={(e) => {
                ask(e.target.value);
                setCursorPos(e.target.selectionStart ?? e.target.value.length);
                setMentionDismissed(false);
              }}
              onClick={(e) => {
                const el = e.currentTarget;
                setCursorPos(el.selectionStart ?? el.value.length);
              }}
              onKeyUp={(e) => {
                const el = e.currentTarget;
                setCursorPos(el.selectionStart ?? el.value.length);
              }}
              onKeyDown={(e) => {
                if (activeMention && filteredMentions.length > 0) {
                  if (e.key === "ArrowDown") {
                    e.preventDefault();
                    setMentionIndex((i) => (i + 1) % filteredMentions.length);
                  } else if (e.key === "ArrowUp") {
                    e.preventDefault();
                    setMentionIndex(
                      (i) =>
                        (i - 1 + filteredMentions.length) %
                        filteredMentions.length,
                    );
                  } else if (e.key === "Enter" || e.key === "Tab") {
                    e.preventDefault();
                    pickMention(filteredMentions[mentionIndex] ?? filteredMentions[0]);
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    setMentionDismissed(true);
                  }
                }
              }}
              maxLength={3000}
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
