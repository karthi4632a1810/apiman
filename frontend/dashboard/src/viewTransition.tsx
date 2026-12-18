import { addTransitionType, startTransition, ViewTransition, type ReactElement } from "react";

type SharedChange = "drill" | "traffic" | "tab" | "pick" | `pick-${string}`;
type ViewChange = "theme" | SharedChange;

/** Keep the state change synchronous when the user or browser opts out of motion. */
export function changeView(type: ViewChange, update: () => void, trigger?: HTMLElement) {
  if (
    typeof document.startViewTransition !== "function" ||
    document.hidden ||
    window.matchMedia?.("(prefers-reduced-motion: reduce)").matches
  ) {
    update();
    return;
  }

  if (trigger) {
    // Keyboard and pointer activation share the same origin. Cover the farthest corner.
    const rect = trigger.getBoundingClientRect();
    const x = rect.left + rect.width / 2;
    const y = rect.top + rect.height / 2;
    const radius = Math.hypot(Math.max(x, window.innerWidth - x), Math.max(y, window.innerHeight - y));
    const style = document.documentElement.style;
    style.setProperty("--reveal-origin", `${x}px ${y}px`);
    style.setProperty("--reveal-radius", `${Math.ceil(radius)}px`);
  }

  startTransition(() => {
    addTransitionType(type);
    update();
  });
}

// Only matching names that change owners in the same update can move.
// No enter, exit or update animations for unrelated elements.
export function SharedElement({
  name,
  when,
  children,
  disabled,
  motion = "shared-label",
}: {
  name: string;
  when: SharedChange | SharedChange[];
  children: ReactElement;
  disabled?: boolean;
  motion?: "shared-label" | "shared-label app-title" | "shared-line" | "shared-identity" | "shared-count" | "shared-graph" | "shared-box";
}) {
  if (disabled) return children;
  const types = Array.isArray(when) ? when : [when];
  const share = { default: "none", ...Object.fromEntries(types.map((type) => [type, motion])) };
  return (
    <ViewTransition key={name} name={name} default="none" share={share}>
      {children}
    </ViewTransition>
  );
}

export function TabIndicator({ name }: { name: string }) {
  return (
    <SharedElement name={name} when="tab" motion="shared-line">
      <span className="tab-indicator" aria-hidden />
    </SharedElement>
  );
}
