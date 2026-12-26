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
  // The hovered card is the hardest place these words appear.
  const background = resolveColor(
    "color-mix(in srgb, var(--text) var(--hover-mix), var(--group))",
  );
  if (!accent || !text || !background) return;
  const { fill, on } = accentFill(accent);
  const style = document.documentElement.style;
  style.setProperty("--live-accent-fill", toCss(fill));
  style.setProperty("--live-on-accent", toCss(on));
  style.setProperty(
    "--live-accent-text",
    toCss(accentText(accent, text, background)),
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
