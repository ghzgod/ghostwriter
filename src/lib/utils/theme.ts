import { listen } from "@tauri-apps/api/event";
import { commands, type Theme } from "@/bindings";
import { syncLanguageFromSettings } from "@/i18n";

/**
 * Appearance theme handling.
 *
 * Ghostwriter already ships a full light palette and a full dark palette (see
 * `App.css`). This module lets the user pick which one is used instead of
 * always following the OS:
 *  - `system` removes the override so the `prefers-color-scheme` media query
 *    governs (the historical behaviour).
 *  - `light` / `dark` set `data-theme` on the document root, whose
 *    higher-specificity CSS selectors win over the media query.
 *
 * The choice is persisted in `AppSettings` (source of truth) and mirrored to
 * localStorage so it can be applied synchronously on boot, before React mounts,
 * avoiding a flash of the wrong palette.
 */

export const THEME_STORAGE_KEY = "ghostwriter.theme";

export const THEME_OPTIONS: Theme[] = ["system", "light", "dark"];

const isTheme = (value: unknown): value is Theme =>
  value === "system" || value === "light" || value === "dark";

/** Apply a theme to the document root and remember it for the next launch. */
export const applyTheme = (theme: Theme): void => {
  const root = document.documentElement;
  if (theme === "system") {
    delete root.dataset.theme;
  } else {
    root.dataset.theme = theme;
  }
  try {
    localStorage.setItem(THEME_STORAGE_KEY, theme);
  } catch {
    // localStorage may be unavailable (e.g. private mode); the setting still
    // persists in AppSettings, so this only costs a one-frame flash on boot.
  }
};

/** Read the last-applied theme for synchronous boot-time application. */
export const getStoredTheme = (): Theme => {
  try {
    const stored = localStorage.getItem(THEME_STORAGE_KEY);
    if (isTheme(stored)) return stored;
  } catch {
    // ignore
  }
  return "system";
};

/** Apply the persisted theme from AppSettings (the source of truth). */
export const syncThemeFromSettings = async (): Promise<void> => {
  try {
    const result = await commands.getAppSettings();
    if (result.status === "ok") {
      applyTheme(result.data.theme ?? "system");
    }
  } catch (e) {
    console.warn("Failed to sync theme from settings:", e);
  }
};

/**
 * Boot work for a child webview (the recording overlay, the unsure question).
 * It is a separate webview from the settings window, so it sets `data-theme`
 * on its own document: last-known theme before render (shared localStorage) to
 * avoid a flash, reconcile with the persisted setting in case it booted first,
 * then follow live changes. A hidden webview is reused, so each show takes up
 * the interface language again. It floats over other apps, so a stray right-click
 * must not open the webview's default menu (Reload, Save as, Print, ...); the
 * menu stays in dev for Inspect.
 */
export const bootChildWebview = (): void => {
  applyTheme(getStoredTheme());
  void syncThemeFromSettings();
  void listen<Theme>("theme-changed", (event) => applyTheme(event.payload));
  // The events that show the tray popover and the unsure question.
  for (const shown of ["tray-popover-shown", "unsure-question"])
    void listen(shown, () => void syncLanguageFromSettings());
  if (import.meta.env.PROD) {
    window.addEventListener("contextmenu", (e) => e.preventDefault());
  }
};
