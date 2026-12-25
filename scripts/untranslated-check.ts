/**
 * Finds strings a locale still shows in English, run by `check:translations`.
 *
 * A value counts as English when it matches the English string apart from
 * capitals and punctuation, when a locale with its own alphabet has none of
 * its letters in it, or when it holds a common English word. Names, units and
 * true cognates are listed in `scripts/same-as-english.txt`.
 *
 * Pure functions only: the caller reads the files.
 */

/** Locales written in their own alphabet, and a letter from it. */
const OWN_ALPHABET: Record<string, RegExp> = {
  ar: /\p{Script=Arabic}/u,
  bg: /\p{Script=Cyrillic}/u,
  he: /\p{Script=Hebrew}/u,
  hi: /\p{Script=Devanagari}/u,
  hy: /\p{Script=Armenian}/u,
  ja: /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u,
  ko: /\p{Script=Hangul}/u,
  ne: /\p{Script=Devanagari}/u,
  ru: /\p{Script=Cyrillic}/u,
  th: /\p{Script=Thai}/u,
  uk: /\p{Script=Cyrillic}/u,
  zh: /\p{Script=Han}/u,
  "zh-TW": /\p{Script=Han}/u,
};

/** English words that are not words in any of the app's other languages. */
const ENGLISH_WORDS =
  /(?<![\p{L}\p{N}_-])(the|with|from|this|when|and|files|words|show|choose|which)(?![\p{L}\p{N}_-])/iu;

const plain = (text: string) =>
  text
    .replace(/\{\{\w+\}\}/g, " ")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();

/** "key" allows every locale, "key de nl" only those. Lines with # are notes. */
export function parseSameAsEnglish(file: string): Map<string, Set<string>> {
  const allowed = new Map<string, Set<string>>();
  for (const line of file.split("\n")) {
    const [key, ...langs] = line.trim().split(/\s+/);
    if (key && !key.startsWith("#")) allowed.set(key, new Set(langs));
  }
  return allowed;
}

export function isUntranslated(
  lang: string,
  english: string,
  value: string,
): boolean {
  const letters = plain(value);
  // Only a placeholder, a number or a mark: nothing to translate.
  if (!/\p{L}/u.test(letters)) return false;
  if (letters === plain(english)) return true;
  const own = OWN_ALPHABET[lang];
  if (own) return !own.test(value);
  // Words in quotes are what is said or typed, so they stay English.
  return ENGLISH_WORDS.test(
    value.replace(/\{\{\w+\}\}/g, " ").replace(/[“”„«"][^“”„«»"]*[“”»"]/g, " "),
  );
}

/** Keys of `locale` still in English and not allowed to be. */
export function untranslatedKeys(
  lang: string,
  english: Record<string, string>,
  locale: Record<string, string>,
  allowed: Map<string, Set<string>>,
): string[] {
  return Object.keys(english).filter((key) => {
    const langs = allowed.get(key);
    if (langs && (langs.size === 0 || langs.has(lang))) return false;
    const value = locale[key];
    return value !== undefined && isUntranslated(lang, english[key], value);
  });
}
