import React from "react";
import ReactDOM from "react-dom/client";
import { platform } from "@tauri-apps/plugin-os";
import App from "./App";
import { loadAppVersion } from "./lib/appVersion";
import { installCompatShims } from "./lib/compat";
import {
  applyTheme,
  getStoredTheme,
  syncThemeFromSettings,
} from "./lib/utils/theme";

installCompatShims();

// Set platform before render so CSS can scope per-platform (e.g. scrollbar styles)
document.documentElement.dataset.platform = platform();

// Apply the last-known theme synchronously before render to avoid a flash of
// the wrong palette, then reconcile with the persisted setting once it loads.
applyTheme(getStoredTheme());
syncThemeFromSettings();

// Initialize i18n
import i18n, { getSupportedLanguage } from "./i18n";
import "./i18n/allLocales";

// Initialize model store (loads models and sets up event listeners)
import { useModelStore } from "./stores/modelStore";
import { useSettingsStore } from "./stores/settingsStore";
import { useNoticeStore } from "./stores/noticeStore";
import { useTranscriptionJobsStore } from "./stores/transcriptionJobsStore";
useModelStore.getState().initialize();
useTranscriptionJobsStore.getState().initialize();
useNoticeStore.getState().initialize();

// The window follows the saved theme and language however they change: picked
// on their rows, put back by a reset, or restored after a failed save.
useSettingsStore.subscribe(({ settings }, { settings: before }) => {
  if (!settings || !before) return;
  if (settings.theme !== before.theme) applyTheme(settings.theme ?? "system");
  if (settings.app_language !== before.app_language) {
    // An unsupported system locale reads in English, as at startup.
    void i18n.changeLanguage(
      getSupportedLanguage(settings.app_language) ?? "en",
    );
  }
});

loadAppVersion().catch((error) =>
  console.error("Failed to get app version:", error),
);

// Windows and Linux draw Ghostwriter's own CJK strings in a bundled font
// (App.css). It loads on first use, so text first laid out in a fallback font
// would reflow and push its neighbors when it lands; start it now and draw
// once it's in. It's a local file, so the wait is a cap, not a cost.
const CJK_FONT_WAIT_MS = 1000;
const cjkFontReady =
  document.documentElement.dataset.platform === "macos"
    ? Promise.resolve()
    : Promise.race([
        document.fonts
          .load('600 1em "Ghostwriter CJK Subset"', "中")
          .catch(() => undefined),
        new Promise((done) => setTimeout(done, CJK_FONT_WAIT_MS)),
      ]);

cjkFontReady.then(() =>
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  ),
);
