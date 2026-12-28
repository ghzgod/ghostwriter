import React from "react";
import { useTranslation } from "react-i18next";
import { Tooltip } from "@/components/ui/Tooltip";
import { Score } from "@/components/shared/Score";
import { languageName } from "@/lib/constants/languages";
import { formatModelSize } from "@/lib/utils/format";
import { catalog, type CatalogModel } from "@/lib/models/core";
import { errorText, secondsText } from "./describe";
import { averageError, type Grading } from "@/lib/models/grading";
import { letterFor, speedLevelFor, speedScore } from "@/lib/models/score";

/**
 * One score column per language up to 3, and past 3 a single overall score:
 * a compact score is 68px wide, and a fourth column crowds out the name.
 */
const MAX_COLUMNS = 3;

export const scoreMode = (langs: string[]) =>
  langs.length > MAX_COLUMNS ? "overall" : "each";

/** The score, speed and size columns: the same grid in heads and rows. */
export const columnsClass = (langs: string[]) =>
  scoreMode(langs) === "overall"
    ? "grid-cols-[68px_68px_52px] gap-x-[6px]"
    : "grid-cols-[repeat(var(--n),68px)_68px_52px] gap-x-[6px]";

export const columnsStyle = (langs: string[]) =>
  ({ "--n": langs.length }) as React.CSSProperties;

/** A row's grid: mark, name, columns, and the delete/stop slot if any. */
export const rowGrid = (actions: boolean) =>
  `grid ${actions ? "grid-cols-[18px_minmax(0,1fr)_auto_24px]" : "grid-cols-[18px_minmax(0,1fr)_auto]"} items-center gap-x-[10px]`;

export const CODE_CLASS =
  "text-tag font-semibold leading-[14px] tracking-[0.02em] text-ink-3 uppercase";

/** A part's view-transition name (onboarding's moves), or nothing. */
export type VtName = (part?: string) => Record<string, string> | undefined;

/** The column heads (EN ES … SPEED SIZE), right-aligned over their cells. */
export const Codes: React.FC<{ langs: string[] }> = ({ langs }) => {
  const { t, i18n } = useTranslation();
  return (
    <span
      style={columnsStyle(langs)}
      className={`grid items-center ${columnsClass(langs)}`}
    >
      {scoreMode(langs) === "each" ? (
        langs.map((l) => (
          <span
            key={l}
            title={languageName(l, i18n.language)}
            className={`${CODE_CLASS} text-end`}
          >
            {l}
          </span>
        ))
      ) : (
        <span
          className={`${CODE_CLASS} text-end`}
          title={t("modelTable.accuracy")}
        >
          {t("modelTable.allLanguages")}
        </span>
      )}
      <span className={`${CODE_CLASS} text-end`}>{t("modelTable.speed")}</span>
      <span className={`${CODE_CLASS} text-end`}>{t("modelTable.size")}</span>
    </span>
  );
};

/** Tooltip for an accuracy score: what the number means, or why there's none. */
export const GradeTip: React.FC<{
  grading: Grading;
  model: CatalogModel | undefined;
  /** The languages the score covers: one, or all of yours. */
  langs: string[];
  className?: string;
  children: React.ReactElement;
}> = ({ grading, model, langs, className, children }) => {
  const { t, i18n } = useTranslation();
  const ui = i18n.language;
  const nameOf = (l: string) => languageName(l, ui);
  const list = (codes: string[]) =>
    new Intl.ListFormat(ui, { type: "conjunction" }).format(codes.map(nameOf));
  const num = (x: number) =>
    x.toLocaleString(ui, {
      minimumFractionDigits: 0,
      maximumFractionDigits: 1,
    });
  const one = langs.length === 1;
  const score = one
    ? grading.accuracy(model, langs[0])
    : grading.overallAccuracy(model);
  const key = (k: string) => `modelTable.rubric.${k}`;
  const missing = grading.missing(model);
  const miss = langs.filter((l) => missing.includes(l));
  const shown = score != null && !miss.length ? num(score) : null;
  let text: React.ReactNode;
  if (!model) text = t(key("unrated"), { language: list(langs) });
  else if (miss.length) text = t(key("unsupported"), { language: list(miss) });
  else if (score == null) text = t(key("unrated"), { language: list(langs) });
  else text = t(key(`meaning.${letterFor(score)}`));
  const error = shown == null || !model ? null : averageError(model, langs);
  const errors = one && error != null && (
    <span className="mt-[6px] block">
      {t(key("errors"), { percent: errorText(error, ui) })}
    </span>
  );
  // Per-language breakdown as text, scores lined up in a column.
  const breakdown = !one && (
    <span className="mt-[6px] grid grid-cols-[1fr_auto]">
      {langs.map((l) => {
        const s = missing.includes(l) ? null : grading.accuracy(model, l);
        return (
          <React.Fragment key={l}>
            <span className="me-[16px]">{nameOf(l)}</span>
            <b className="text-end font-semibold tabular-nums">
              {missing.includes(l) ? "-" : s == null ? "?" : num(s)}
            </b>
          </React.Fragment>
        );
      })}
    </span>
  );
  return (
    <Tooltip
      className={className}
      title={
        one
          ? t(key(shown ? "gradeTitle" : "accuracyTitle"), {
              language: nameOf(langs[0]),
              grade: shown,
            })
          : t(key(shown ? "overallTitle" : "overall"), { grade: shown })
      }
      text={
        <>
          {text}
          {errors}
          {breakdown}
        </>
      }
    >
      {children}
    </Tooltip>
  );
};

/** Tooltip for a speed score, shaped like the accuracy hint. */
export const SpeedTip: React.FC<{
  grading: Grading;
  model: CatalogModel | undefined;
  /** It previews your words while you talk. */
  streaming: boolean;
  className?: string;
  children: React.ReactElement;
}> = ({ grading, model, streaming, className, children }) => {
  const { t, i18n } = useTranslation();
  const key = (k: string) => `modelTable.rubric.${k}`;
  const wait = grading.wait(model);
  const level = speedLevelFor(wait == null ? 0 : speedScore(wait));
  return (
    <Tooltip
      className={className}
      title={
        wait == null
          ? t("modelTable.speed")
          : t(key("speedTitle"), { speed: t(key(`speedName.${level}`)) })
      }
      text={
        wait == null ? (
          t(key("untimed"))
        ) : (
          <>
            {streaming
              ? t(key("speedPreview"), {
                  meaning: t(key(`speedMeaning.${level}`)),
                })
              : t(key(`speedMeaning.${level}`))}
            <span className="mt-[6px] block">
              {t(key("wait"), {
                seconds: secondsText(wait, i18n.language),
                clip: catalog.methodology.dictationSeconds,
              })}
            </span>
          </>
        )
      }
    >
      {children}
    </Tooltip>
  );
};

/** A row's score, speed and size cells. */
export const Values: React.FC<{
  grading: Grading;
  model: CatalogModel | undefined;
  streaming: boolean;
  sizeMb: number;
  vt?: VtName;
}> = ({ grading, model, streaming, sizeMb, vt }) => {
  const { langs } = grading;
  const missing = grading.missing(model);
  return (
    <span
      {...vt?.("g")}
      style={columnsStyle(langs)}
      className={`grid items-center ${columnsClass(langs)}`}
    >
      {scoreMode(langs) === "each" ? (
        langs.map((l) => (
          <GradeTip key={l} grading={grading} model={model} langs={[l]}>
            <span className="inline-grid justify-end">
              <Score
                compact
                score={grading.accuracy(model, l)}
                unsupported={missing.includes(l)}
              />
            </span>
          </GradeTip>
        ))
      ) : (
        <GradeTip grading={grading} model={model} langs={langs}>
          <span className="inline-grid justify-end">
            <Score
              compact
              score={grading.overallAccuracy(model)}
              unsupported={missing.length > 0}
            />
          </span>
        </GradeTip>
      )}
      <SpeedTip grading={grading} model={model} streaming={streaming}>
        <span className="inline-grid justify-end">
          <Score compact score={grading.speed(model)} />
        </span>
      </SpeedTip>
      <span
        {...vt?.("s")}
        className="whitespace-nowrap text-end text-label tabular-nums text-ink-3"
      >
        {sizeMb > 0 ? formatModelSize(sizeMb) : "-"}
      </span>
    </span>
  );
};
