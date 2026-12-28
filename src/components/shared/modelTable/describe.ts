import type { TFunction } from "i18next";
import {
  languageList,
  languageName,
  languagesOf,
} from "@/lib/constants/languages";
import { catalog } from "@/lib/models/core";
import { isWeakLanguage } from "@/lib/models/catalog";
import type { Grading } from "@/lib/models/grading";
import { strengthsOf } from "@/lib/models/strengths";
import { formatModelSize } from "@/lib/utils/format";
import type { TableModel } from "./context";

/**
 * Errors in percent, as the reader's language writes it ("5.5%", "5,5 %"),
 * whole from 10 up. Invented words can push the count past the words spoken:
 * that reads as more than 100%.
 */
export const errorText = (percent: number, ui: string): string => {
  const digits = percent < 10 ? 1 : 0;
  const over = percent > 100 ? ">" : "";
  const text = (Math.min(percent, 100) / 100).toLocaleString(ui, {
    style: "percent",
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  });
  return over + text;
};

/** Seconds with one decimal, whole from 10 up. */
export const secondsText = (seconds: number, ui: string): string => {
  const digits = seconds < 10 ? 1 : 0;
  return seconds.toLocaleString(ui, {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  });
};

/** Some languages write their own name in lower case, also where a line starts. */
const startCase = (text: string, ui: string): string =>
  text.charAt(0).toLocaleUpperCase(ui) + text.slice(1);

const key = (k: string) => `modelTable.descriptor.${k}`;

/** "28 languages"; two spellings of one ("pt-BR", "pt-PT") count once. */
const languageCount = (codes: string[], t: TFunction): string =>
  t("settings.models.descriptor.languages", { n: languagesOf(codes).length });

type Described = Pick<TableModel, "kind" | "model" | "languages">;

/**
 * What a model is good for, in a phrase or two. `role` names a pick as one
 * ("Best for English"); off where a tag beside it already does.
 */
export const aboutModel = (
  entry: Described,
  grading: Grading,
  t: TFunction,
  ui: string,
  { role: withRole = false } = {},
): string => {
  if (entry.kind === "custom") return t("modelTable.customLine");
  if (entry.kind === "legacy") return t("modelTable.legacyLine");
  const { model } = entry;
  if (!model) return "";
  const s = strengthsOf(model, grading.langs);
  const picked = grading.roleOf(model);
  // Named like on its card in setup, up to two: more are cut off in a row.
  const missing = picked ? grading.missing(model) : [];
  if (missing.length && missing.length <= 2)
    return t(key("lacks"), { languages: languageList(missing, ui) });
  const weak = picked ? grading.weak(model) : [];
  const named = weak.length <= 2 && !weak.every(isWeakLanguage);
  // The best there is for a language no model hears well is no good model.
  if (
    picked === "pick" &&
    !missing.length &&
    !named &&
    grading.langs.some(isWeakLanguage)
  )
    return t(key("weakBest"));
  // Another model hears it well, but none does best with all of them.
  if (weak.length && (weak.length <= 2 || !missing.length))
    return t(key("weakIn"), { languages: languageList(weak, ui) });
  const role = withRole ? picked : null;
  const what = role
    ? t(`settings.models.descriptor.${role}`, {
        // The first one it hears, when no model hears them all.
        language: languageName(
          grading.langs.find((l) => !grading.missing(model).includes(l)) ??
            "en",
          ui,
        ),
      })
    : s.purpose
      ? t(key(s.purpose))
      : s.only
        ? startCase(t(key("only"), { language: languageName(s.only, ui) }), ui)
        : s.goodFor.length
          ? t(key("goodFor"), {
              languages: languageList(
                s.goodFor.slice(0, s.nonCommercial ? 1 : undefined),
                ui,
              ),
            })
          : "";
  // "Small and fast" has said it already.
  const how =
    s.withoutGpu && role !== "faster" && !s.purpose
      ? t(key(`${s.withoutGpu}WithoutGpu`))
      : "";
  // First, so a narrow window never cuts it; one language, so both fit.
  if (s.nonCommercial)
    return what
      ? t(key("both"), { first: t(key("nonCommercial")), second: what })
      : t(key("nonCommercial"));
  if (what && how) return t(key("both"), { first: what, second: how });
  return what || how || languageCount(entry.languages, t);
};

/** Its measurements in one line: errors, wait, languages and size. */
export const modelFacts = (
  entry: Described & Pick<TableModel, "sizeMb">,
  grading: Grading,
  t: TFunction,
  ui: string,
): string => {
  const { model } = entry;
  const error = grading.error(model);
  const wait = grading.wait(model);
  return [
    error != null && !grading.missing(model).length
      ? t(key("errors"), { percent: errorText(error, ui) })
      : "",
    wait != null
      ? t(key("wait"), {
          seconds: secondsText(wait, ui),
          clip: catalog.methodology.dictationSeconds,
        })
      : "",
    entry.languages.length > 1 ? languageCount(entry.languages, t) : "",
    entry.sizeMb > 0 ? formatModelSize(entry.sizeMb) : "",
  ]
    .filter(Boolean)
    .join(" \u00b7 ");
};

/** The same measurements in full, one per line, for the tooltip. */
export const factsHint = (
  entry: Described & Pick<TableModel, "sizeMb">,
  grading: Grading,
  t: TFunction,
  ui: string,
): string => {
  const { model } = entry;
  const error = grading.missing(model).length ? null : grading.error(model);
  const wait = grading.wait(model);
  return [
    error != null
      ? t("modelTable.rubric.errors", { percent: errorText(error, ui) })
      : "",
    wait != null
      ? t("modelTable.rubric.wait", {
          seconds: secondsText(wait, ui),
          clip: catalog.methodology.dictationSeconds,
        })
      : "",
    entry.languages.length > 1 ? languageCount(entry.languages, t) : "",
    entry.sizeMb > 0 ? formatModelSize(entry.sizeMb) : "",
  ]
    .filter(Boolean)
    .join("\n");
};
