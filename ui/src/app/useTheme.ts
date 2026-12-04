/**
 * Display theme (V3 handoff): Ceramic Light or Obsidian Dark. The choice lives in React memory only; it is
 * never persisted (no Web Storage, no cookies). Until the user picks one, the theme follows
 * `prefers-color-scheme`. The value is applied as `data-theme` on the app root (rendered) and mirrored on
 * `<html>` so the page background and native controls match.
 */
import { useEffect, useState } from "react";

export type Theme = "ceramic" | "obsidian";

const DARK_QUERY = "(prefers-color-scheme: dark)";

function systemTheme(): Theme {
  return typeof window.matchMedia === "function" && window.matchMedia(DARK_QUERY).matches ? "obsidian" : "ceramic";
}

export function useTheme(): readonly [Theme, (t: Theme) => void] {
  const [choice, setChoice] = useState<Theme | null>(null);
  const [system, setSystem] = useState<Theme>(systemTheme);

  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const mq = window.matchMedia(DARK_QUERY);
    const onChange = () => {
      setSystem(mq.matches ? "obsidian" : "ceramic");
    };
    mq.addEventListener("change", onChange);
    return () => {
      mq.removeEventListener("change", onChange);
    };
  }, []);

  const theme = choice ?? system;

  useEffect(() => {
    const root = document.documentElement;
    root.dataset.theme = theme;
    return () => {
      delete root.dataset.theme;
    };
  }, [theme]);

  return [theme, setChoice] as const;
}
