import { Fragment, type FC, type KeyboardEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { languageList } from "@/lib/constants/languages";
import {
  isWeakLanguage,
  type CatalogModel,
  type ModelRow,
  type PickRole,
} from "@/lib/models/catalog";
import { Score } from "../../shared/Score";
import { ProgressLine } from "../../shared/ProgressLine";
import { Tag } from "../../shared/Tag";
import { Tooltip } from "../../ui/Tooltip";
import { GradeTip, SpeedTip } from "../../shared/modelTable/columns";
import { aboutModel } from "../../shared/modelTable/describe";
import {
  CAPABILITIES,
  CAPABILITY_KEYS,
  type Capability,
} from "../../shared/modelTable/capabilities";
import { ROLE_KEYS as PICK_ROLE_KEYS } from "../../shared/modelTable/ModelTableRow";
import { useDownloadWords } from "../DownloadStatus";
import type {
  DownloadState,
  useOnboardingModels,
} from "../useOnboardingModels";

type Models = ReturnType<typeof useOnboardingModels>;
export type CardRole = PickRole | "extra";

/** Words for each role: the title on the card and the short line under it. */
export const ROLE_WORD: Record<CardRole, string> = {
  ...PICK_ROLE_KEYS,
  extra: "fromAll",
};

/** The view-transition name of one part of a model, identical in every layout. */
export const vtName = (id: string, part = "") => ({
  "data-vt": `mf-${id.toLowerCase().replace(/[^a-z0-9]+/g, "-")}${part ? `-${part}` : ""}`,
});

/** True while this card's own download is running or being verified. */
export const isLoadingLine = (
  id: string,
  downloadId: string | null,
  state: DownloadState,
) =>
  id === downloadId &&
  (state.state === "downloading" || state.state === "checking");

const hasCapability = (m: CatalogModel, c: Capability) =>
  m.capabilities[CAPABILITIES[c].flag];

export const streams = (m: CatalogModel) => hasCapability(m, "preview");

const CapabilityTags: FC<{ model: CatalogModel }> = ({ model }) => {
  const { t } = useTranslation();
  return (
    <>
      {CAPABILITY_KEYS.map((key) => {
        if (!hasCapability(model, key)) return <Fragment key={key} />;
        const { Icon } = CAPABILITIES[key];
        return (
          <Tooltip key={key} text={t(`modelTable.tags.${key}Title`)}>
            <Tag className="inline-flex items-center gap-[4px] rounded-[4px]! px-[6px] text-[11px] leading-[16px]">
              <Icon
                aria-hidden="true"
                className="size-[11px]"
                strokeWidth={2.25}
              />
              {t(`modelTable.tags.${key}`)}
            </Tag>
          </Tooltip>
        );
      })}
    </>
  );
};

interface DownloadLineProps {
  state: DownloadState;
  /** The model downloading, for its catalog size. */
  sizeMb: number | undefined;
}

/** In place of a card's size row while it downloads: bar, progress, speed. */
export const DownloadLine: FC<DownloadLineProps> = ({ state, sizeMb }) => {
  const { t } = useTranslation();
  const words = useDownloadWords();
  if (state.state === "failed")
    return (
      <span className="text-[11px] leading-[16px] text-warning">
        {t("onboarding.download.failed")}
      </span>
    );

  let headline: string;
  let pace: string | null = null;
  if (state.state === "downloading") {
    const { done, total } = words.sizes(state, sizeMb);
    const speed = words.speed(state.bytesPerSec);
    const left = words.time(state.etaSeconds);
    headline = t("onboarding.download.cardProgress", {
      percent: words.percent(state),
      done,
      total,
    });
    if (speed && left)
      pace = t("onboarding.download.speedLeft", { speed, time: left });
    else if (speed) pace = speed;
    else if (left) pace = t("onboarding.download.timeLeft", { time: left });
  } else headline = t("onboarding.download.checking");

  return (
    <span className="flex min-w-0 flex-1 flex-col gap-[3px]">
      <ProgressLine
        className="h-[4px]"
        busy={state.state === "checking"}
        value={state.state === "downloading" ? state.progress : 1}
      />
      <span className="flex flex-col text-[11px] leading-[14px] tabular-nums text-ink-2">
        <span className="truncate">{headline}</span>
        {pace && <span className="truncate">{pace}</span>}
      </span>
    </span>
  );
};

const RadioMark: FC<{ id: string; on: boolean }> = ({ id, on }) => (
  <span
    {...vtName(id, "m")}
    aria-hidden="true"
    className={`grid size-[16px] shrink-0 place-items-center rounded-full ${
      on
        ? "bg-accent-fill after:size-[6px] after:rounded-full after:bg-on-accent"
        : "bg-group shadow-[inset_0_0_0_1px_var(--edge)]"
    }`}
  />
);

const RATING_GRID = "grid-cols-[minmax(0,1fr)_auto_28px]";

interface CardProps {
  row: ModelRow;
  role: CardRole;
  /** Four cards share the screen: tighter padding. */
  compact: boolean;
  on: boolean;
  grading: Models["grading"];
  sizeText: string;
  /** What replaces the size row while this card downloads. */
  downloading: ReactNode;
  onPick: () => void;
}

/** One suggested model. Subgrid rows keep the cards in a row aligned. */
export const ModelCard: FC<CardProps> = ({
  row,
  role,
  compact,
  on,
  grading,
  sizeText,
  downloading,
  onPick,
}) => {
  const { t, i18n } = useTranslation();
  const { model } = row;
  const id = model.id;
  const unsupported = row.missing.length > 0;
  const faded = unsupported ? "opacity-60" : "";

  // No model hears these well, or only this one doesn't.
  const weak = grading.langs.filter(isWeakLanguage);
  const weakHere = grading.weak(model);
  let line = t(`onboarding.model.shorts.${ROLE_WORD[role]}`);
  if (unsupported)
    line = t("modelTable.descriptor.lacks", {
      languages: languageList(row.missing, i18n.language),
    });
  else if (
    role !== "extra" &&
    weakHere.some((language) => !weak.includes(language))
  )
    line = t("modelTable.descriptor.weakIn", {
      languages: languageList(weakHere, i18n.language),
    });
  else if (role === "pick" && weak.length)
    line = t("settings.general.preferredLanguages.weak", {
      languages: languageList(weak, i18n.language),
    });
  else if (role === "extra")
    line = aboutModel(
      { kind: "curated", model, languages: [...model.languages] },
      grading,
      t,
      i18n.language,
    );

  const onKey = (e: KeyboardEvent) => {
    if (e.target !== e.currentTarget) return;
    if (e.key !== "Enter" && e.key !== " ") return;
    e.preventDefault();
    if (!on) onPick();
  };

  const surface = on
    ? "cursor-default bg-[color-mix(in_oklab,var(--accent)_7%,var(--group))] shadow-[inset_0_0_0_2px_var(--accent)]"
    : "cursor-pointer bg-group shadow-[var(--group-shadow)] hover:shadow-[var(--group-shadow),inset_0_0_0_1px_var(--edge)]";

  return (
    <div
      data-card={id}
      data-vt-row=""
      {...vtName(id)}
      role="radio"
      aria-checked={on}
      tabIndex={on ? 0 : -1}
      onClick={() => !on && onPick()}
      onKeyDown={onKey}
      className={`relative row-span-5 grid min-w-0 grid-rows-[subgrid] gap-y-0 rounded-[10px] px-[14px] ${compact ? "py-[10px]" : "py-[12px]"} text-start text-small text-text [view-transition-class:mf-row_mf-box] focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent ${surface}`}
    >
      <span className="flex h-[18px] items-center gap-[8px]">
        <RadioMark id={id} on={on} />
        <b
          {...vtName(id, "r")}
          className={`text-[12px] font-semibold ${on ? "text-accent-text" : "text-text2"}`}
        >
          {t(`modelTable.roles.${ROLE_WORD[role]}`)}
        </b>
      </span>
      <span
        {...vtName(id, "n")}
        className={`mt-[8px] line-clamp-2 text-[14px] leading-[18px] font-semibold ${faded}`}
      >
        {model.name}
      </span>
      <span
        {...vtName(id, "d")}
        title={line}
        className="mt-[2px] line-clamp-2 text-[12px] leading-[16px] text-text2"
      >
        {line}
      </span>
      <span
        {...vtName(id, "g")}
        className={`mt-[10px] grid self-end border-t border-sep pt-[10px] text-[12px] leading-[16px] ${RATING_GRID} items-center gap-x-[8px] gap-y-[6px]`}
      >
        <span className="text-text2">{t("modelTable.accuracy")}</span>
        <GradeTip
          grading={grading}
          model={model}
          langs={grading.langs}
          className="col-span-2 justify-self-end"
        >
          <span className="inline-grid">
            <Score
              score={grading.overallAccuracy(model)}
              unsupported={unsupported}
            />
          </span>
        </GradeTip>
        <span className="text-text2">{t("modelTable.speed")}</span>
        <SpeedTip
          grading={grading}
          model={model}
          streaming={streams(model)}
          className="col-span-2 justify-self-end"
        >
          <span className="inline-grid">
            <Score score={grading.speed(model)} />
          </span>
        </SpeedTip>
      </span>
      <span className="mt-[10px] flex min-h-[16px] items-center justify-between gap-[6px] text-[11px] leading-[16px] tabular-nums text-text2">
        {downloading ?? (
          <>
            <span {...vtName(id, "s")}>{sizeText}</span>
            <span className="flex min-w-0 items-center gap-[4px]">
              <CapabilityTags model={model} />
            </span>
          </>
        )}
      </span>
    </div>
  );
};
