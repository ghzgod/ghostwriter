import type { FC, KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import type { ModelMigrationPair } from "@/lib/models/retired";
import { formatModelSize } from "@/lib/utils/format";
import { Button } from "../ui/Button";
import { Radio } from "../ui/Radio";
import { DoneMark } from "../shared/DoneMark";
import { ProgressRing } from "../shared/ProgressRing";
import { Tag } from "../shared/Tag";
import type { Phase, RowState } from "./useModelMigration";

interface StatusProps {
  pair: ModelMigrationPair;
  state: RowState;
  chosen: boolean;
  onRetry: (pair: ModelMigrationPair) => void;
}

const Failed: FC<{ onRetry: () => void }> = ({ onRetry }) => {
  const { t } = useTranslation();
  return (
    <>
      <span className="text-error">{t("onboarding.migration.failed")}</span>
      <Button
        size="sm"
        variant="outline"
        onClick={(e) => {
          e.stopPropagation();
          onRetry();
        }}
      >
        {t("onboarding.migration.retry")}
      </Button>
    </>
  );
};

const Ready: FC = () => {
  const { t } = useTranslation();
  return (
    <span aria-label={t("modelSelector.modelReady")} role="img">
      <DoneMark />
    </span>
  );
};

const Percent: FC<{ value: number }> = ({ value }) => (
  <>
    <span className="tabular-nums">{Math.round(value)}%</span>
    <ProgressRing size={22} value={value / 100} />
  </>
);

/** The right-hand end of a row: failure, done, progress, or the download size. */
const RowStatus: FC<StatusProps> = ({ pair, state, chosen, onRetry }) => {
  const onDisk = chosen && pair.replacement.is_downloaded;
  // Failure wins: a replacement that downloaded but could not be selected
  // still needs its Retry button.
  if (state === "failed") return <Failed onRetry={() => onRetry(pair)} />;
  if (state === "ready" || onDisk) return <Ready />;
  if (typeof state === "number") return <Percent value={state} />;
  return (
    <span className="tabular-nums">
      {formatModelSize(Number(pair.replacement.size_mb))}
    </span>
  );
};

interface RowProps {
  pair: ModelMigrationPair;
  phase: Phase;
  state: RowState;
  chosen: boolean;
  showCheck: boolean;
  onToggle: (id: string) => void;
  onRetry: (pair: ModelMigrationPair) => void;
}

const ROW_BOX =
  "flex items-center gap-[14px] py-[14px] [&+&]:border-line [&+&]:border-t";

/** One model to update: its replacement, what it replaces, and where it stands. */
export const MigrationRow: FC<RowProps> = ({
  pair,
  phase,
  state,
  chosen,
  showCheck,
  onToggle,
  onRetry,
}) => {
  const { t } = useTranslation();
  const { retired, replacement } = pair;
  // Checkbox semantics only while choosing; afterwards a row may hold a button.
  const toggleable = showCheck && phase === "choose";
  const flip = () => onToggle(retired.id);
  const checkbox = toggleable
    ? {
        role: "checkbox",
        "aria-checked": chosen,
        tabIndex: 0,
        onClick: flip,
        onKeyDown: (e: KeyboardEvent) => {
          if (e.key !== " " && e.key !== "Enter") return;
          e.preventDefault();
          flip();
        },
      }
    : {};

  return (
    <li
      {...checkbox}
      className={toggleable ? `${ROW_BOX} cursor-pointer` : ROW_BOX}
    >
      {showCheck ? (
        <Radio checked={chosen} className={toggleable ? "" : "opacity-55"} />
      ) : null}
      <div className="flex-1 min-w-0">
        <p className="font-display text-row m-0 truncate leading-[1.3] font-[650]">
          {replacement.name}
        </p>
        <div className="text-small text-ink-2 flex items-center gap-[8px]">
          <span className="truncate">
            {t("onboarding.migration.replaces", { name: retired.name })}
          </span>
          <Tag>{t("onboarding.migration.oldFormat")}</Tag>
        </div>
      </div>
      <div className="text-label text-ink-3 flex shrink-0 items-center gap-[8px]">
        <RowStatus
          pair={pair}
          state={state}
          chosen={chosen}
          onRetry={onRetry}
        />
      </div>
    </li>
  );
};
