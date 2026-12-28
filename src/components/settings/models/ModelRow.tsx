import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, Ellipsis, Loader2, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { MenuButton } from "@/components/ui/MenuButton";
import { useOsType } from "@/hooks/useOsType";
import { revealKeys } from "@/lib/utils/fileManager";
import { Score } from "@/components/shared/Score";
import type { Place } from "./modelEntries";

/** Width of each score column, shared by the heads and the rows. */
export const SCORE_COL = "w-[56px]";
/** The two score columns and the gap between them. */
const SCORE_SPAN = "w-[120px]";
/**
 * The room on the right for the action: a push button and the menu button, or
 * a download's progress. The controls inside size to their content and sit at
 * the end; the slot only keeps the score columns in line from row to row.
 */
export const ACTION_SLOT = "w-[124px]";

const iconBtn =
  "grid size-6 flex-none cursor-pointer place-items-center rounded-[5px] text-text2 transition-colors duration-150 hover:bg-hover hover:text-text focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent";

export interface ModelRowProps {
  id: string;
  name: string;
  /** What the model does besides its job, as icons after the name. */
  badges?: React.ReactNode;
  /** The line under the name. */
  sub: string;
  /** A third line with the model's measurements; the row is taller with one. */
  facts?: string;
  /** What the measurements mean, on hover. */
  factsHint?: string;
  /** The sub-line is an error. */
  subFail?: boolean;
  /** What the sub-line says while a delete waits for its answer. */
  askText: string;
  place: Place;
  /** 0 to 100, while downloading. */
  percent: number;
  /** The last download of this model stopped. */
  failed: boolean;
  accuracy: number | null;
  speed: number | null;
  /** The model doesn't hear the language: both scores read "-". */
  unsupported?: boolean;
  /** Wraps the accuracy cell, for its tip. */
  wrapAccuracy?: (cell: React.ReactElement) => React.ReactNode;
  /** Wraps the speed cell, for its tip. */
  wrapSpeed?: (cell: React.ReactElement) => React.ReactNode;
  /** Wraps the one "Not Rated" cell that spans both columns. */
  wrapUnrated?: (cell: React.ReactElement) => React.ReactNode;
  /** The row can't be changed right now (dimmed, not focusable). */
  disabled?: boolean;
  /** Dim the name and scores only (a download keeps its progress at full strength). */
  dim?: boolean;
  /** Pressing Use says why nothing happens instead of switching. */
  useBlocked?: boolean;
  /** The delete is allowed for this row. */
  canDelete: boolean;
  /** Delete asks first; true when the in-use model is the one going. */
  deleteAsksActive?: boolean;
  onUse: () => void;
  onDownload: () => void;
  onCancel: () => void;
  onDelete: () => void;
  onReveal: () => void;
}

/**
 * One model, on the Models page and in Ghost Edit: a mark column, the name with
 * what it's good for and its measurements under it, accuracy and speed, then the action. The model in use carries a check
 * in the mark column and nothing else; Use shows on hover and keyboard focus;
 * the menu holds Use, the file manager and Delete.
 */
export const ModelRow: React.FC<ModelRowProps> = ({
  id,
  name,
  badges,
  sub,
  facts,
  factsHint,
  subFail = false,
  askText,
  place,
  percent,
  failed,
  accuracy,
  speed,
  unsupported = false,
  wrapAccuracy,
  wrapSpeed,
  wrapUnrated,
  disabled = false,
  dim = false,
  useBlocked = false,
  canDelete,
  onUse,
  onDownload,
  onCancel,
  onDelete,
  onReveal,
}) => {
  const { t } = useTranslation();
  const reveal = revealKeys(useOsType());
  const [asking, setAsking] = useState(false);
  const askRef = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (asking) askRef.current?.querySelector("button")?.focus();
  }, [asking]);

  const on = place === "active";
  const onDisk = place === "active" || place === "ready";
  const downloading = place === "downloading" || place === "checking";
  const pct = Math.round(percent);

  const passthrough = (cell: React.ReactElement) => cell;
  const accTip = wrapAccuracy ?? passthrough;
  const spdTip = wrapSpeed ?? passthrough;
  const unratedTip = wrapUnrated ?? passthrough;
  const unrated = !unsupported && accuracy == null && speed == null;

  const cancelLabel = t("settings.models.cancelDownload", { name });

  let act: React.ReactNode = null;
  if (asking) {
    act = (
      <span ref={askRef} className="flex items-center gap-2">
        <Button variant="secondary" onClick={() => setAsking(false)}>
          {t("settings.models.cancel")}
        </Button>
        <Button
          variant="danger"
          onClick={() => {
            setAsking(false);
            onDelete();
          }}
        >
          {t("common.delete")}
        </Button>
      </span>
    );
  } else if (downloading) {
    act = (
      <>
        <span
          className="h-1 min-w-0 flex-1 overflow-hidden rounded-sm bg-sep"
          role="progressbar"
          aria-valuenow={place === "checking" ? undefined : pct}
          aria-valuemin={0}
          aria-valuemax={100}
        >
          <i
            className="block h-full bg-accent transition-[width] duration-150"
            style={{ width: `${place === "checking" ? 100 : pct}%` }}
          />
        </span>
        <span className="w-9 text-end tabular-nums text-text2">
          {place === "checking" ? "" : `${pct}%`}
        </span>
        <button
          type="button"
          title={cancelLabel}
          aria-label={cancelLabel}
          className={iconBtn}
          onClick={onCancel}
        >
          <X className="size-4" aria-hidden="true" />
        </button>
      </>
    );
  } else if (place === "loading") {
    act = (
      <Loader2 className="size-4 animate-spin text-text2" aria-hidden="true" />
    );
  } else if (onDisk) {
    const moreLabel = t("settings.models.moreActions", { name });
    act = (
      <>
        {!on && (
          <Button
            variant="secondary"
            data-use=""
            className="opacity-0 [transition-property:opacity,background-color] focus-visible:opacity-100 group-focus-within/mrow:opacity-100 group-hover/mrow:opacity-100"
            onClick={onUse}
            aria-disabled={useBlocked || undefined}
          >
            {t("settings.models.use")}
          </Button>
        )}
        <MenuButton
          icon={<Ellipsis className="size-4" aria-hidden="true" />}
          ariaLabel={moreLabel}
          items={[
            {
              value: "use",
              label: t("settings.models.use"),
              disabled: on,
            },
            {
              value: "reveal",
              label: t(reveal.label),
              ariaLabel: t(reveal.named, { name }),
            },
            {
              value: "delete",
              label: t("settings.models.deleteAction"),
              disabled: !canDelete,
            },
          ]}
          onSelect={(value) => {
            if (value === "use") onUse();
            else if (value === "reveal") onReveal();
            else if (value === "delete") setAsking(true);
          }}
        />
      </>
    );
  } else {
    act = (
      <Button
        variant="secondary"
        title={t("settings.models.download")}
        onClick={onDownload}
      >
        {failed
          ? t("settings.models.retry")
          : t("settings.models.downloadAction")}
      </Button>
    );
  }

  // A question or an error takes the measurements' line too, to be read whole.
  const tells = facts !== undefined && (asking || subFail);
  const dimmed = dim ? " opacity-70" : "";
  // How far the text runs on: past the gap where "Not Rated" alone fills the
  // accuracy column, on into the free space beside a centered number, and not at
  // all before the buttons that confirm a delete. Linux needs the room: its
  // scrollbar narrows the row and its system font is wider.
  const reach = asking
    ? ""
    : unrated || unsupported || accuracy != null
      ? " -me-5"
      : " -me-2";
  const accuracyCell = (
    <span
      data-score="accuracy"
      className={`flex ${SCORE_COL} flex-none items-center justify-center${dimmed}`}
    >
      <Score plain compact score={accuracy} unsupported={unsupported} />
    </span>
  );
  const speedCell = (
    <span
      data-score="speed"
      className={`flex ${SCORE_COL} flex-none items-center justify-center${dimmed}`}
    >
      <Score plain compact score={speed} />
    </span>
  );

  return (
    <div
      data-row={id}
      data-place={place}
      data-row-size={facts === undefined ? "2" : "3"}
      className={`group/mrow ${facts === undefined ? "row-2" : "row-3"} flex items-center gap-2 px-4${
        disabled ? " opacity-50" : ""
      }`}
      {...(disabled ? { inert: "" } : {})}
    >
      <span
        data-mark=""
        className="grid size-5 flex-none place-items-center text-accent"
      >
        {on && (
          <Check
            className="size-4"
            strokeWidth={2.25}
            role="img"
            aria-label={t("settings.models.inUse")}
          />
        )}
      </span>
      <div className={`min-w-0 flex-1${reach}${dimmed}`}>
        <div className="flex items-center gap-1">
          <span
            dir="auto"
            title={name}
            className="min-w-0 truncate leading-snug"
          >
            {name}
          </span>
          {badges}
        </div>
        <span
          title={asking ? askText : sub}
          className={`mt-0.5 text-xs tabular-nums ${tells ? "line-clamp-2" : "block truncate"} ${subFail ? "text-neg" : "text-text2"}`}
        >
          {asking ? askText : sub}
        </span>
        {facts !== undefined && !tells && (
          <span
            data-facts=""
            title={factsHint}
            className="mt-0.5 block truncate text-xs tabular-nums text-text2"
          >
            {facts}
          </span>
        )}
      </div>
      {/* Confirming a delete takes the score columns too, so nothing overlaps. */}
      {asking ? (
        <span className="flex flex-none items-center justify-end gap-2">
          {act}
        </span>
      ) : (
        <>
          {unrated ? (
            unratedTip(
              <span
                data-testid="not-rated"
                className={`flex ${SCORE_SPAN} flex-none items-center justify-center text-[11px] leading-[14px] text-text2${dimmed}`}
              >
                {t("settings.models.notRated")}
              </span>,
            )
          ) : (
            <>
              {accTip(accuracyCell)}
              {spdTip(speedCell)}
            </>
          )}
          <span
            data-trailing-control=""
            className={`flex ${ACTION_SLOT} flex-none items-center justify-end gap-2`}
          >
            {act}
          </span>
        </>
      )}
    </div>
  );
};
