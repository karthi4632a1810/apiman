import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import "./tooltip.css";

type Placement = "top" | "bottom" | "left";

type TooltipState = {
  text: string;
  anchor: HTMLElement;
  placement: Placement;
  x: number;
  y: number;
  arrowOffset: number;
};

const GAP = 10;
const EDGE = 10;

function readAndStripTitle(el: HTMLElement): string {
  const native = el.getAttribute("title");
  if (native !== null) {
    const trimmed = native.trim();
    if (trimmed) {
      el.dataset.apimanTooltip = trimmed;
      el.removeAttribute("title");
      return trimmed;
    }
    el.removeAttribute("title");
    delete el.dataset.apimanTooltip;
    return "";
  }
  return el.dataset.apimanTooltip?.trim() ?? "";
}

function findTooltipHost(node: EventTarget | null): HTMLElement | null {
  if (!(node instanceof Element)) return null;
  let cur: Element | null = node;
  while (cur) {
    if (cur instanceof HTMLElement) {
      if (cur.hasAttribute("title") || cur.hasAttribute("data-apiman-tooltip")) {
        const text = readAndStripTitle(cur);
        if (text) return cur;
      }
    }
    cur = cur.parentElement;
  }
  return null;
}

function computePlacement(
  anchor: HTMLElement,
  tipW: number,
  tipH: number,
): { placement: Placement; x: number; y: number; arrowOffset: number } {
  const rect = anchor.getBoundingClientRect();
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const inRightRail = !!anchor.closest(
    ".traffic-service-rail, .traffic-rail, .guide-rail",
  );
  const centerY = rect.top + rect.height / 2;
  const centerX = rect.left + rect.width / 2;

  let placement: Placement = "top";
  if (inRightRail) {
    placement = rect.left >= tipW + GAP + EDGE ? "left" : "bottom";
  } else if (rect.top < tipH + GAP + EDGE && vh - rect.bottom >= tipH + GAP + EDGE) {
    placement = "bottom";
  } else if (rect.top < tipH + GAP + EDGE && rect.left >= tipW + GAP + EDGE) {
    placement = "left";
  } else if (rect.right + tipW + GAP + EDGE > vw && rect.left < tipW + GAP + EDGE) {
    placement = rect.top >= tipH + GAP + EDGE ? "top" : "bottom";
  }

  let x = 0;
  let y = 0;
  let arrowOffset = 0;

  if (placement === "left") {
    x = rect.left - tipW - GAP;
    y = Math.max(EDGE, Math.min(vh - tipH - EDGE, centerY - tipH / 2));
    arrowOffset = Math.max(10, Math.min(tipH - 10, centerY - y));
  } else if (placement === "bottom") {
    x = Math.max(EDGE, Math.min(vw - tipW - EDGE, centerX - tipW / 2));
    y = Math.min(vh - tipH - EDGE, rect.bottom + GAP);
    arrowOffset = Math.max(12, Math.min(tipW - 12, centerX - x));
  } else {
    x = Math.max(EDGE, Math.min(vw - tipW - EDGE, centerX - tipW / 2));
    y = Math.max(EDGE, rect.top - tipH - GAP);
    arrowOffset = Math.max(12, Math.min(tipW - 12, centerX - x));
  }

  return { placement, x, y, arrowOffset };
}

function shouldAttachDescribedBy(anchor: HTMLElement, text: string): boolean {
  if (anchor.hasAttribute("aria-describedby")) return false;
  const label = (
    anchor.getAttribute("aria-label") ||
    anchor.textContent ||
    ""
  )
    .replace(/\s+/g, " ")
    .trim()
    .toLowerCase();
  return label !== text.replace(/\s+/g, " ").trim().toLowerCase();
}

export function GlobalTooltip() {
  const tipId = useId();
  const tipRef = useRef<HTMLDivElement>(null);
  const [state, setState] = useState<TooltipState | null>(null);
  const stateRef = useRef<TooltipState | null>(null);
  stateRef.current = state;

  const activeAnchorRef = useRef<HTMLElement | null>(null);
  const describedAnchorRef = useRef<HTMLElement | null>(null);
  const showTimerRef = useRef<number | null>(null);
  const hideTimerRef = useRef<number | null>(null);
  const lastClosedAtRef = useRef(0);
  const hoveringTipRef = useRef(false);
  const hideNowRef = useRef<(markTime?: boolean) => void>(() => {});

  useEffect(() => {
    function clearTimers() {
      if (showTimerRef.current !== null) {
        window.clearTimeout(showTimerRef.current);
        showTimerRef.current = null;
      }
      if (hideTimerRef.current !== null) {
        window.clearTimeout(hideTimerRef.current);
        hideTimerRef.current = null;
      }
    }

    function detachAria() {
      const prev = describedAnchorRef.current;
      if (prev && prev.getAttribute("aria-describedby") === tipId) {
        prev.removeAttribute("aria-describedby");
      }
      describedAnchorRef.current = null;
    }

    function hideNow(markTime = true) {
      clearTimers();
      detachAria();
      activeAnchorRef.current = null;
      if (markTime && stateRef.current) lastClosedAtRef.current = Date.now();
      setState(null);
    }
    hideNowRef.current = hideNow;

    function showFor(anchor: HTMLElement, instant = false) {
      const text = readAndStripTitle(anchor);
      if (!text) {
        hideNow();
        return;
      }
      if (hideTimerRef.current !== null) {
        window.clearTimeout(hideTimerRef.current);
        hideTimerRef.current = null;
      }
      const warm = !!stateRef.current || Date.now() - lastClosedAtRef.current < 350;
      const delay = instant || warm ? 0 : 120;
      if (showTimerRef.current !== null) {
        window.clearTimeout(showTimerRef.current);
        showTimerRef.current = null;
      }
      const commit = () => {
        showTimerRef.current = null;
        if (!anchor.isConnected) return;
        const fresh = readAndStripTitle(anchor);
        if (!fresh) return;
        activeAnchorRef.current = anchor;
        detachAria();
        if (shouldAttachDescribedBy(anchor, fresh)) {
          anchor.setAttribute("aria-describedby", tipId);
          describedAnchorRef.current = anchor;
        }
        const rect = anchor.getBoundingClientRect();
        setState({
          text: fresh,
          anchor,
          placement: "top",
          x: rect.left,
          y: rect.top,
          arrowOffset: 14,
        });
      };
      if (delay === 0) commit();
      else showTimerRef.current = window.setTimeout(commit, delay);
    }

    function scheduleHide() {
      if (showTimerRef.current !== null) {
        window.clearTimeout(showTimerRef.current);
        showTimerRef.current = null;
      }
      if (hideTimerRef.current !== null) window.clearTimeout(hideTimerRef.current);
      hideTimerRef.current = window.setTimeout(() => {
        hideTimerRef.current = null;
        if (!hoveringTipRef.current) hideNow();
      }, 90);
    }

    function onPointerOver(e: PointerEvent) {
      if (tipRef.current?.contains(e.target as Node)) return;
      const host = findTooltipHost(e.target);
      if (!host) {
        scheduleHide();
        return;
      }
      if (activeAnchorRef.current === host && stateRef.current) {
        if (hideTimerRef.current !== null) {
          window.clearTimeout(hideTimerRef.current);
          hideTimerRef.current = null;
        }
        return;
      }
      showFor(host, false);
    }

    function onPointerOut(e: PointerEvent) {
      const next = e.relatedTarget as Node | null;
      if (next && tipRef.current?.contains(next)) return;
      const nextHost = next ? findTooltipHost(next) : null;
      if (nextHost && nextHost === activeAnchorRef.current) return;
      if (nextHost) {
        showFor(nextHost, false);
        return;
      }
      scheduleHide();
    }

    function onFocusIn(e: FocusEvent) {
      const host = findTooltipHost(e.target);
      if (!host) return;
      // Show right away for keyboard focus, skip noisy popup on mouse focus if hidden
      if (host.matches(":focus-visible")) showFor(host, true);
    }

    function onFocusOut() {
      scheduleHide();
    }

    function onKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape" && stateRef.current) {
        hideNow(false);
      }
    }

    function onScroll() {
      if (stateRef.current || showTimerRef.current !== null) hideNow(false);
    }

    function onClick() {
      window.requestAnimationFrame(() => {
        if (activeAnchorRef.current && !activeAnchorRef.current.isConnected) {
          hideNow(false);
        }
      });
    }

    // Keep dynamically updated React `title` attributes synced without flashing native tooltips.
    const observer = new MutationObserver((mutations) => {
      for (const m of mutations) {
        if (m.type === "attributes" && m.attributeName === "title") {
          const el = m.target;
          if (!(el instanceof HTMLElement)) continue;
          const fresh = readAndStripTitle(el);
          if (activeAnchorRef.current === el) {
            if (!fresh) hideNow(false);
            else {
              setState((prev) =>
                prev && prev.anchor === el && prev.text !== fresh
                  ? { ...prev, text: fresh }
                  : prev,
              );
            }
          }
        }
      }
    });
    observer.observe(document.body, {
      subtree: true,
      attributes: true,
      attributeFilter: ["title"],
    });

    // Sweep existing `title` attributes immediately on mount.
    document.body.querySelectorAll<HTMLElement>("[title]").forEach(readAndStripTitle);

    document.addEventListener("pointerover", onPointerOver, true);
    document.addEventListener("pointerout", onPointerOut, true);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("focusout", onFocusOut, true);
    document.addEventListener("keydown", onKeyDown, true);
    document.addEventListener("click", onClick, true);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onScroll);

    return () => {
      clearTimers();
      detachAria();
      observer.disconnect();
      document.removeEventListener("pointerover", onPointerOver, true);
      document.removeEventListener("pointerout", onPointerOut, true);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("focusout", onFocusOut, true);
      document.removeEventListener("keydown", onKeyDown, true);
      document.removeEventListener("click", onClick, true);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onScroll);
    };
  }, [tipId]);

  useLayoutEffect(() => {
    const el = tipRef.current;
    const current = stateRef.current;
    if (!el || !current || !current.anchor.isConnected) return;
    const rect = el.getBoundingClientRect();
    const pos = computePlacement(current.anchor, rect.width, rect.height);
    el.style.transform = `translate3d(${Math.round(pos.x)}px, ${Math.round(pos.y)}px, 0)`;
    el.dataset.placement = pos.placement;
    el.style.setProperty("--tip-arrow", `${Math.round(pos.arrowOffset)}px`);
  }, [state]);

  if (!state) return null;

  return createPortal(
    <div
      ref={tipRef}
      id={tipId}
      role="tooltip"
      className="apiman-tooltip"
      data-placement={state.placement}
      style={{ transform: `translate3d(${Math.round(state.x)}px, ${Math.round(state.y)}px, 0)` }}
      onPointerEnter={() => {
        hoveringTipRef.current = true;
        if (hideTimerRef.current !== null) {
          window.clearTimeout(hideTimerRef.current);
          hideTimerRef.current = null;
        }
      }}
      onPointerLeave={() => {
        hoveringTipRef.current = false;
        hideNowRef.current(true);
      }}
    >
      <span>{state.text}</span>
    </div>,
    document.body,
  );
}
