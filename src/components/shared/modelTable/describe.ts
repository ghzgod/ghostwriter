import type { TFunction } from "i18next";
import { languageList, languageName } from "@/lib/constants/languages";
import { catalog } from "@/lib/models/core";
import type { Grading } from "@/lib/models/grading";
import { strengthsOf } from "@/lib/models/strengths";
import { formatModelSize } from "@/lib/utils/format";
import type { TableModel } from "./context";

/**
 * Errors in percent, as the reader's language writes it ("5.5%", "5,5 %"),
 * whole from 10 up. Invented words can push the count past the words spoken,
 * so it stops at 100.
 */
export const errorText = (percent: number, ui: string): string => {
  const digits = percent < 10 ? 1 : 0;
  return (Math.min(percent, 100) / 100).toLocaleString(ui, {
    style: "percent",
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  });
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
  const role = withRole ? grading.roleOf(model) : null;
  const what = role
    ? t(`settings.models.descriptor.${role}`, {
        language: languageName(grading.langs[0] ?? "en", ui),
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
  return (
    what ||
    how ||
    t("settings.models.descriptor.languages", { n: entry.languages.length })
  );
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
    entry.languages.length > 1
      ? t("settings.models.descriptor.languages", { n: entry.languages.length })
      : "",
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
    entry.languages.length > 1
      ? t("settings.models.descriptor.languages", { n: entry.languages.length })
      : "",
    entry.sizeMb > 0 ? formatModelSize(entry.sizeMb) : "",
  ]
    .filter(Boolean)
    .join("\n");
};
