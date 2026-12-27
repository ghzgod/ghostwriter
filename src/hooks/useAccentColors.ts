import { useEffect } from "react";
import {
  accentFill,
  accentText,
  parseComputedColor,
  toCss,
  type Rgb,
} from "@/lib/accentColors";

/** What `value` comes to on the page, system colors and mixes included. */
export function resolveColor(value: string): Rgb | null {
  const probe = document.createElement("span");
  probe.style.color = value;
  document.body.appendChild(probe);
  const color = getComputedStyle(probe).color;
  probe.remove();
  return parseComputedColor(color);
}

function apply() {
  const accent = resolveColor("var(--accent)");
  const text = resolveColor("var(--text)");
  // The page, a row under the pointer, and a chip in the accent's tint on it.
  const row = "color-mix(in srgb, var(--text) var(--hover-mix), var(--group))";
  const backgrounds = [
    "var(--canvas)",
    row,
    `color-mix(in srgb, var(--accent) 14%, ${row})`,
  ].map(resolveColor);
  if (!accent || !text || !backgrounds.every((color) => color !== null)) return;
  const { fill, on } = accentFill(accent);
  const style = document.documentElement.style;
  style.setProperty("--live-accent-fill", toCss(fill));
  style.setProperty("--live-on-accent", toCss(on));
  style.setProperty(
    "--live-accent-text",
    toCss(accentText(accent, text, backgrounds)),
  );
}

/**
 * Keeps words on and in the accent color readable, whatever accent the system
 * has. No event reports a new accent, but changing it means leaving the window.
 */
export function useAccentColors(): void {
  useEffect(() => {
    apply();
    const dark = matchMedia("(prefers-color-scheme: dark)");
    dark.addEventListener("change", apply);
    const theme = new MutationObserver(apply);
    theme.observe(document.documentElement, {
      attributeFilter: ["data-theme"],
    });
    window.addEventListener("focus", apply);
    return () => {
      theme.disconnect();
      dark.removeEventListener("change", apply);
      window.removeEventListener("focus", apply);
    };
  }, []);
}
