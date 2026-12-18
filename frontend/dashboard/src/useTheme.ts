import { useEffect, useLayoutEffect, useState } from "react";

type Theme = "light" | "dark";
const STORAGE_KEY = "apiman-theme";
const THEME_COLORS = { dark: "#06080f", light: "#eef1f8" };
const SERVICE_THEME_VALUES = new Set(["wati", "sarvam", "openrouter", "gemini", "groq"]);

export function applyServiceTheme(slug?: string | null) {
  if (typeof document === "undefined") return;
  const clean = slug?.trim().toLowerCase();
  if (clean && SERVICE_THEME_VALUES.has(clean)) {
    document.documentElement.dataset.service = clean;
  } else {
    delete document.documentElement.dataset.service;
  }
}

function readStoredTheme(): Theme | null {
  try {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    return stored === "light" || stored === "dark" ? stored : null;
  } catch {
    return null;
  }
}

export function useTheme() {
  const [preference, setPreference] = useState(readStoredTheme);
  const [system, setSystem] = useState<Theme>(() =>
    document.documentElement.dataset.theme === "light" ? "light" : "dark",
  );
  const theme = preference ?? system;

  useEffect(() => {
    const media = window.matchMedia?.("(prefers-color-scheme: light)");
    const syncSystem = () => setSystem(media?.matches ? "light" : "dark");
    const syncStorage = (event: StorageEvent) => {
      if (event.key === STORAGE_KEY || event.key === null) setPreference(readStoredTheme());
    };
    syncSystem();
    media?.addEventListener("change", syncSystem);
    window.addEventListener("storage", syncStorage);
    return () => {
      media?.removeEventListener("change", syncSystem);
      window.removeEventListener("storage", syncStorage);
    };
  }, []);

  // Apply the document palette before React captures the incoming view.
  useLayoutEffect(() => {
    document.documentElement.dataset.theme = theme;
    document.querySelector('meta[name="theme-color"]')?.setAttribute("content", THEME_COLORS[theme]);
    if (preference === null) return;
    try {
      window.localStorage.setItem(STORAGE_KEY, preference);
    } catch {
      // Keep the in-memory preference in private browsing contexts.
    }
  }, [theme, preference]);

  function toggle() {
    setPreference((current) => ((current ?? system) === "dark" ? "light" : "dark"));
  }

  return { theme, toggle };
}
