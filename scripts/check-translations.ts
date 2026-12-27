import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";
import { checkCopy } from "./copy-check";
import { parseSameAsEnglish, untranslatedKeys } from "./untranslated-check";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

// Configuration
const LOCALES_DIR = path.join(__dirname, "..", "src", "i18n", "locales");
const REFERENCE_LANG = "en";

type TranslationData = Record<string, unknown>;

interface ValidationResult {
  valid: boolean;
  missing: string[][];
  extra: string[][];
  /** Keys still shown in English. */
  untranslated: string[];
}

function getLanguages(): string[] {
  const entries = fs.readdirSync(LOCALES_DIR, { withFileTypes: true });
  return entries
    .filter((entry) => entry.isDirectory() && entry.name !== REFERENCE_LANG)
    .map((entry) => entry.name)
    .sort();
}

const LANGUAGES = getLanguages();

// Colors for terminal output
const colors: Record<string, string> = {
  reset: "\x1b[0m",
  red: "\x1b[31m",
  green: "\x1b[32m",
  yellow: "\x1b[33m",
  blue: "\x1b[34m",
};

function colorize(text: string, color: string): string {
  return `${colors[color]}${text}${colors.reset}`;
}

function getAllKeyPaths(
  obj: TranslationData,
  prefix: string[] = [],
): string[][] {
  let paths: string[][] = [];
  for (const key in obj) {
    if (!Object.hasOwn(obj, key)) continue;

    const currentPath = prefix.concat([key]);
    const value = obj[key];

    if (typeof value === "object" && value !== null && !Array.isArray(value)) {
      paths = paths.concat(
        getAllKeyPaths(value as TranslationData, currentPath),
      );
    } else {
      paths.push(currentPath);
    }
  }
  return paths;
}

/** Every text by its dotted key. */
function flatten(obj: TranslationData, prefix = ""): Record<string, string> {
  const texts: Record<string, string> = {};
  for (const [key, value] of Object.entries(obj)) {
    if (typeof value === "string") texts[prefix + key] = value;
    else
      Object.assign(
        texts,
        flatten(value as TranslationData, `${prefix}${key}.`),
      );
  }
  return texts;
}

function hasKeyPath(obj: TranslationData, keyPath: string[]): boolean {
  let current: unknown = obj;
  for (const key of keyPath) {
    if (
      typeof current !== "object" ||
      current === null ||
      (current as Record<string, unknown>)[key] === undefined
    ) {
      return false;
    }
    current = (current as Record<string, unknown>)[key];
  }
  return true;
}

function loadTranslationFile(lang: string): TranslationData | null {
  const filePath = path.join(LOCALES_DIR, lang, "translation.json");

  try {
    const content = fs.readFileSync(filePath, "utf8");
    return JSON.parse(content) as TranslationData;
  } catch (error) {
    console.error(colorize(`✗ Error loading ${lang}/translation.json:`, "red"));
    console.error(`  ${(error as Error).message}`);
    return null;
  }
}

function validateTranslations(): void {
  console.log(colorize("\n🌍 Translation Consistency Check\n", "blue"));

  // Load reference file
  console.log(`Loading reference language: ${REFERENCE_LANG}`);
  const referenceData = loadTranslationFile(REFERENCE_LANG);

  if (!referenceData) {
    console.error(
      colorize(`\n✗ Failed to load reference file (${REFERENCE_LANG})`, "red"),
    );
    process.exit(1);
  }

  // Get all key paths from reference
  const referenceKeyPaths = getAllKeyPaths(referenceData);
  console.log(`Reference has ${referenceKeyPaths.length} keys\n`);

  // Track validation results
  let hasErrors = false;

  // English copy rules: Title Case control text, sentence case prose.
  const proseKeys = new Set(
    fs
      .readFileSync(path.join(__dirname, "copy-prose-keys.txt"), "utf8")
      .split("\n")
      .map((line) => line.trim())
      .filter((line) => line !== "" && !line.startsWith("#")),
  );
  const copyFailures = checkCopy(referenceData, proseKeys);
  if (copyFailures.length > 0) {
    hasErrors = true;
    console.log(colorize(`✗ EN copy: ${copyFailures.length} problems`, "red"));
    for (const f of copyFailures) {
      console.log(`    - ${f.key}: "${f.text}"`);
      console.log(`      ${f.problem}; fix: ${f.fix}`);
    }
    console.log("");
  } else {
    console.log(
      colorize("✓ EN copy: Title Case and sentence case rules pass\n", "green"),
    );
  }
  // Strings that may match the English one: names, units, cognates.
  const sameAsEnglish = parseSameAsEnglish(
    fs.readFileSync(path.join(__dirname, "same-as-english.txt"), "utf8"),
  );
  const englishTexts = flatten(referenceData);
  const unknown = [...sameAsEnglish.keys()].filter((k) => !(k in englishTexts));
  if (unknown.length > 0) {
    hasErrors = true;
    console.log(
      colorize("✗ same-as-english.txt lists keys that don't exist:", "red"),
    );
    unknown.forEach((key) => console.log(`    - ${key}`));
    console.log("");
  }

  const results: Record<string, ValidationResult> = {};

  // Validate each language
  for (const lang of LANGUAGES) {
    const langData = loadTranslationFile(lang);

    if (!langData) {
      hasErrors = true;
      results[lang] = {
        valid: false,
        missing: [],
        extra: [],
        untranslated: [],
      };
      continue;
    }

    // Find missing keys
    const pluralForms = new Intl.PluralRules(lang).resolvedOptions()
      .pluralCategories as string[];
    const missing = referenceKeyPaths.filter(
      (keyPath) => !hasKeyPath(langData, keyPath),
    );
    // Every plural form the language uses must be there: a count that needs a
    // missing one is shown in English.
    for (const keyPath of referenceKeyPaths) {
      const last = keyPath[keyPath.length - 1];
      if (!last.endsWith("_other")) continue;
      const base = last.slice(0, -"_other".length);
      const siblings = keyPath.slice(0, -1);
      if (!hasKeyPath(referenceData, [...siblings, `${base}_one`])) continue;
      for (const form of pluralForms) {
        const own = [...siblings, `${base}_${form}`];
        if (!hasKeyPath(referenceData, own) && !hasKeyPath(langData, own))
          missing.push(own);
      }
    }

    // Find extra keys (keys in language but not in reference)
    const langKeyPaths = getAllKeyPaths(langData);
    // A plural form English lacks ("_few" in Russian) belongs when the
    // language uses that form and English has the same key's "_other".
    const isOwnPluralForm = (keyPath: string[]): boolean => {
      const last = keyPath[keyPath.length - 1];
      const match = /^(.*)_(zero|one|two|few|many|other)$/.exec(last);
      if (!match || !pluralForms.includes(match[2])) return false;
      return hasKeyPath(referenceData, [
        ...keyPath.slice(0, -1),
        `${match[1]}_other`,
      ]);
    };
    const extra = langKeyPaths.filter(
      (keyPath) =>
        !hasKeyPath(referenceData, keyPath) && !isOwnPluralForm(keyPath),
    );

    const untranslated = untranslatedKeys(
      lang,
      englishTexts,
      flatten(langData),
      sameAsEnglish,
    );
    const valid =
      missing.length === 0 && extra.length === 0 && untranslated.length === 0;

    results[lang] = { valid, missing, extra, untranslated };

    if (!valid) {
      hasErrors = true;
    }
  }

  // Print results
  console.log(colorize("Results:", "blue"));
  console.log("─".repeat(60));

  for (const lang of LANGUAGES) {
    const result = results[lang];

    if (result.valid) {
      console.log(
        colorize(
          `✓ ${lang.toUpperCase()}: All keys present and translated`,
          "green",
        ),
      );
    } else {
      console.log(colorize(`✗ ${lang.toUpperCase()}: Issues found`, "red"));

      if (result.missing.length > 0) {
        console.log(
          colorize(`  Missing ${result.missing.length} keys:`, "yellow"),
        );
        result.missing.slice(0, 10).forEach((keyPath) => {
          console.log(`    - ${keyPath.join(".")}`);
        });
        if (result.missing.length > 10) {
          console.log(
            colorize(
              `    ... and ${result.missing.length - 10} more`,
              "yellow",
            ),
          );
        }
      }

      if (result.extra.length > 0) {
        console.log(
          colorize(
            `  Extra ${result.extra.length} keys (not in reference):`,
            "yellow",
          ),
        );
        result.extra.slice(0, 10).forEach((keyPath) => {
          console.log(`    - ${keyPath.join(".")}`);
        });
        if (result.extra.length > 10) {
          console.log(
            colorize(`    ... and ${result.extra.length - 10} more`, "yellow"),
          );
        }
      }

      if (result.untranslated.length > 0) {
        console.log(
          colorize(
            `  ${result.untranslated.length} still in English (translate, or list in scripts/same-as-english.txt):`,
            "yellow",
          ),
        );
        result.untranslated.forEach((key) => console.log(`    - ${key}`));
      }

      console.log("");
    }
  }

  console.log("─".repeat(60));

  // Summary
  const validCount = Object.values(results).filter((r) => r.valid).length;
  const totalCount = LANGUAGES.length;

  if (hasErrors) {
    console.log(
      colorize(
        `\n✗ Validation failed: ${validCount}/${totalCount} languages passed`,
        "red",
      ),
    );
    process.exit(1);
  } else {
    console.log(
      colorize(
        `\n✓ All ${totalCount} languages have complete translations!`,
        "green",
      ),
    );
    process.exit(0);
  }
}

// Run validation
validateTranslations();
