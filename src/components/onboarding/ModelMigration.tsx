import type { FC, ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { formatModelSize } from "@/lib/utils/format";
import { Button } from "../ui/Button";
import { Spinner } from "../ui/Spinner";
import { TextLink } from "../ui/TextLink";
import { OnboardingShell, ScreenHeader, ScreenMain } from "./OnboardingShell";
import { MigrationRow } from "./MigrationRow";
import { useModelMigration } from "./useModelMigration";

interface ModelMigrationProps {
  onComplete: () => void;
  /** Escape hatch to the picker when nothing is ticked or the update fails. */
  onChooseAnother: () => void;
  /** The persisted selection, which is a retired model on disk. */
  inUseModelId: string;
}

const ModelMigration: FC<ModelMigrationProps> = (props) => {
  const { t } = useTranslation();
  const run = useModelMigration(props);
  const { onChooseAnother } = props;
  if (!run.loaded) return null;

  const choosing = run.phase === "choose";
  // Nothing ticked: the only way on is the picker.
  const stuck = run.chosen.length === 0;
  const busy = !choosing && (run.downloading || !run.targetFailed);
  const pickerButton = (
    <Button variant="primary" size="lg" onClick={onChooseAnother}>
      {t("onboarding.migration.chooseAnother")}
    </Button>
  );

  let primary: ReactNode;
  if (choosing && stuck) primary = pickerButton;
  else if (choosing)
    primary = (
      <Button variant="primary" size="lg" onClick={run.start}>
        {run.pendingCount > 0
          ? t("onboarding.migration.download", {
              size: formatModelSize(run.downloadMb),
            })
          : t("onboarding.migration.continue")}
      </Button>
    );
  else if (run.targetFailed && !run.downloading) primary = pickerButton;

  const hint: ReactNode = busy ? (
    <span className="inline-flex items-center gap-[8px]" aria-live="polite">
      <Spinner />
      {run.loadingTarget &&
        t("modelSelector.loading", { modelName: run.targetName })}
      {run.timeLeft && (
        <span className="tabular-nums">
          {t("onboarding.download.timeLeft", { time: run.timeLeft })}
        </span>
      )}
      {run.perSecond > 0 && (
        <span className="tabular-nums">{run.words.speed(run.perSecond)}</span>
      )}
    </span>
  ) : undefined;

  const skip =
    choosing && !stuck ? (
      <TextLink onClick={onChooseAnother}>
        {t("onboarding.migration.chooseAnother")}
      </TextLink>
    ) : undefined;

  return (
    <OnboardingShell left={skip} hint={hint} primary={primary}>
      <ScreenMain
        layout="top"
        header={
          <ScreenHeader
            title={t("onboarding.migration.title")}
            sub={t("onboarding.migration.description")}
          />
        }
      >
        <ul className="rounded-panel border-line-strong mb-0 flex min-h-0 w-full flex-col overflow-y-auto border-[1.5px] px-[22px] py-[4px] text-start">
          {run.rows.map((pair) => (
            <MigrationRow
              key={pair.retired.id}
              pair={pair}
              phase={run.phase}
              state={run.stateOf(pair)}
              chosen={run.picked.has(pair.retired.id)}
              showCheck={run.rows.length > 1}
              onToggle={run.toggle}
              onRetry={run.retry}
            />
          ))}
        </ul>
      </ScreenMain>
    </OnboardingShell>
  );
};

export default ModelMigration;
