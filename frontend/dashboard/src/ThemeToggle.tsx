import { ViewTransition } from "react";
import { useTheme } from "./useTheme";
import { changeView } from "./viewTransition";

export function ThemeToggle() {
  const { theme, toggle } = useTheme();
  const label = theme === "dark" ? "Switch to light mode" : "Switch to dark mode";

  return (
    <ViewTransition name="theme-control" default="none" update={{ theme: "auto", default: "none" }}>
      <button
        type="button"
        className="theme-toggle"
        aria-label={label}
        title={label}
        onClick={(event) => changeView("theme", toggle, event.currentTarget)}
      >
        <span className="theme-glyph" aria-hidden />
      </button>
    </ViewTransition>
  );
}
