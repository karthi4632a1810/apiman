import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { remember, type Visit, type ReportState } from "./assistantContext";

// Read only the names of navigation choices. Never inspect free text, credentials or call bodies.
export const visiblePane = ".view-pane:not([hidden])";
export const options = {
  selection: "aside button.cp-list-item",
  tab: ".wa-tabs button",
  filters: ".audit-filter-grid select",
};
function readVisit(screen: string): Visit {
  const pane = document.querySelector(visiblePane);
  const text = (selector: string) =>
    pane?.querySelector(selector)?.textContent?.trim();
  const visit: Visit = { screen };
  const selection = text(options.selection + ".selected strong");
  if (selection) visit.selection = selection;
  const workspace = text(".service-workspace-title");
  if (workspace) visit.workspace = workspace;
  const tab = text(options.tab + '[aria-pressed="true"]');
  if (tab) visit.tab = tab;
  for (const el of pane?.querySelectorAll<HTMLSelectElement>(options.filters) ??
    []) {
    (visit.filters ??= {})[el.getAttribute("aria-label") ?? ""] = el.value
      ? (el.selectedOptions[0]?.text ?? "")
      : "";
  }
  return visit;
}

export function useGuideHistory(screen: string) {
  const history = useRef<Visit[]>([]);
  const [current, setCurrent] = useState<Visit>({ screen });
  const navigating = useRef(false);
  const lastAction = useRef("");
  const live = useRef<Visit>({ screen });
  const record = (v: Visit) => {
    live.current = v;
    setCurrent(v);
    if (!navigating.current) remember(history.current, v);
  };
  useLayoutEffect(() => {
    const view = (e: Event) =>
      record({
        ...readVisit(screen),
        report: (e as CustomEvent<ReportState>).detail,
      });
    const overview = (e: Event) =>
      record({ screen, overviewPeriod: (e as CustomEvent).detail });
    window.addEventListener("apiman-view", view);
    window.addEventListener("apiman-overview", overview);
    let observer: MutationObserver | undefined;
    const pane = document.querySelector(visiblePane);
    const sync = () => {
      const visit = readVisit(screen);
      if (
        live.current.screen === screen &&
        live.current.report &&
        visit.workspace &&
        visit.tab === live.current.tab &&
        visit.workspace === live.current.workspace
      )
        visit.report = live.current.report;
      if (JSON.stringify(visit) !== JSON.stringify(live.current)) record(visit);
    };
    if (screen !== "analytics" && screen !== "overview") {
      record(readVisit(screen));
      if (pane) {
        observer = new MutationObserver(sync);
        observer.observe(pane, {
          childList: true,
          subtree: true,
          attributes: true,
          attributeFilter: ["aria-pressed", "class"],
        });
        pane.addEventListener("change", sync);
      }
    } else if (!pane?.querySelector(".traffic")) record({ screen });
    window.dispatchEvent(
      new CustomEvent("apiman-inspect", {
        detail: {
          read: (report: ReportState) =>
            record({ ...readVisit(screen), report }),
        },
      }),
    );
    return () => {
      observer?.disconnect();
      pane?.removeEventListener("change", sync);
      window.removeEventListener("apiman-view", view);
      window.removeEventListener("apiman-overview", overview);
    };
  }, [screen]);
  useEffect(() => {
    function track(e: Event) {
      const el = (e.target as Element)?.closest<HTMLElement>(
        "button,select,[role=slider],input[type=checkbox]",
      );
      if (!el || el.closest(".apiman-guide") || !e.isTrusted) return;
      const label =
        el.getAttribute("aria-label") || el.title || el.dataset.period;
      if (label && label.length < 70) lastAction.current = label;
    }
    document.addEventListener("click", track, true);
    document.addEventListener("change", track, true);
    return () => {
      document.removeEventListener("click", track, true);
      document.removeEventListener("change", track, true);
    };
  }, []);
  return { history, current, navigating, lastAction, live };
}
