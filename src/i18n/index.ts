import i18n, { type BackendModule } from "i18next";
import { initReactI18next } from "react-i18next";
import { locale } from "@tauri-apps/plugin-os";
import { LANGUAGE_METADATA } from "./languages";
import { commands } from "@/bindings";
import {
  getLanguageDirection,
  updateDocumentDirection,
  updateDocumentLanguage,
} from "@/lib/utils/rtl";

import english from "./locales/en/translation.json";

type Texts = { default: Record<string, unknown> };

// Every translation, read only when its language is wanted: together they are
// most of what a page would have to start with, and the small windows show one.
// The main window adds them all up front (see ./allLocales).
const localeModules = import.meta.glob<Texts>([
  "./locales/*/translation.json",
  "!./locales/en/translation.json",
]);

const loaders: Record<string, () => Promise<Texts>> = {};
for (const [path, load] of Object.entries(localeModules)) {
  const langCode = path.match(/\.\/locales\/(.+)\/translation\.json/)?.[1];
  if (langCode) loaders[langCode] = load;
}

const localeFiles: BackendModule = {
  type: "backend",
  init: () => {},
  read: (language, _namespace, done) => {
    const load = loaders[language];
    // A regional language also asks for its base one, which may not exist.
    if (!load) return done(null, {});
    load().then(
      (module) => done(null, module.default),
      (error) => done(error as Error, false),
    );
  },
};

// Build supported languages list from discovered locales + metadata
export const SUPPORTED_LANGUAGES = ["en", ...Object.keys(loaders)]
  .map((code) => {
    const meta = LANGUAGE_METADATA[code];
    if (!meta) {
      console.warn(`Missing metadata for locale "${code}" in languages.ts`);
      return { code, name: code, nativeName: code, priority: undefined };
    }
    return {
      code,
      name: meta.name,
      nativeName: meta.nativeName,
      priority: meta.priority,
    };
  })
  .sort((a, b) => {
    // Sort by priority first (lower = higher), then alphabetically
    if (a.priority !== undefined && b.priority !== undefined) {
      return a.priority - b.priority;
    }
    if (a.priority !== undefined) return -1;
    if (b.priority !== undefined) return 1;
    return a.name.localeCompare(b.name);
  });

export type SupportedLanguageCode = string;

// Check if a language code is supported
export const getSupportedLanguage = (
  langCode: string | null | undefined,
): SupportedLanguageCode | null => {
  if (!langCode) return null;

  const normalized = langCode.toLowerCase().replace(/_/g, "-");
  const subtags = normalized.split("-");
  const language = subtags[0];
  const isHant = subtags.includes("hant");
  const isHans = subtags.includes("hans");
  const isTraditionalRegion = ["tw", "hk", "mo"].some((region) =>
    subtags.includes(region),
  );

  // Try exact match first
  let supported = SUPPORTED_LANGUAGES.find(
    (lang) => lang.code.toLowerCase() === normalized,
  );
  if (!supported) {
    let fallback = language;
    if (language === "zh" && (isHant || (!isHans && isTraditionalRegion))) {
      fallback = "zh-tw";
    } else if (language === "yue") {
      // Cantonese uses Traditional Chinese unless explicitly tagged as Hans.
      fallback = isHans ? "zh" : "zh-tw";
    }
    supported = SUPPORTED_LANGUAGES.find(
      (lang) => lang.code.toLowerCase() === fallback,
    );
  }
  return supported ? supported.code : null;
};

// Initialize i18n with English as default
// Language will be synced from settings after init
i18n
  .use(localeFiles)
  .use(initReactI18next)
  .init({
    resources: { en: { translation: english } },
    partialBundledLanguages: true,
    lng: "en",
    fallbackLng: "en",
    interpolation: {
      escapeValue: false, // React already escapes values
    },
    react: {
      useSuspense: false, // Disable suspense for SSR compatibility
    },
  });

// The language being loaded, until it shows.
let switchingTo: string | null = null;

// Sync language from app settings
export const syncLanguageFromSettings = async () => {
  try {
    const result = await commands.getAppSettings();
    // With no saved preference the system's language counts. One the app
    // doesn't have reads in English, as in the main window.
    const wanted =
      result.status === "ok" && result.data.app_language
        ? result.data.app_language
        : await locale();
    const supported = getSupportedLanguage(wanted) ?? "en";
    // While another is still loading, the newest wish has to win over it.
    if (supported !== i18n.language || switchingTo) {
      switchingTo = supported;
      await i18n.changeLanguage(supported);
      if (switchingTo === supported) switchingTo = null;
    }
  } catch (e) {
    console.warn("Failed to sync language from settings:", e);
  }
};

// Run language sync on init
syncLanguageFromSettings();

// Listen for language changes to update HTML dir and lang attributes
i18n.on("languageChanged", (lng) => {
  const dir = getLanguageDirection(lng);
  updateDocumentDirection(dir);
  updateDocumentLanguage(lng);
});

// Re-export RTL utilities for convenience
export { getLanguageDirection, isRTLLanguage } from "@/lib/utils/rtl";

export default i18n;
