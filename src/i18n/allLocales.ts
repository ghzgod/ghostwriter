import i18n from "./index";

/**
 * Every translation at once, for the main window: dictionary examples follow
 * the spoken languages, and the language menus switch without a wait.
 */
const localeModules = import.meta.glob<{ default: Record<string, string> }>(
  "./locales/*/translation.json",
  { eager: true },
);

for (const [path, module] of Object.entries(localeModules)) {
  const langCode = path.match(/\.\/locales\/(.+)\/translation\.json/)?.[1];
  if (langCode) i18n.store.data[langCode] = { translation: module.default };
}
