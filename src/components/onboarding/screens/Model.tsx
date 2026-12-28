import {
  type RefObject,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FC,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import { formatModelSize } from "@/lib/utils/format";
import type { CatalogModel, ModelRow } from "@/lib/models/catalog";
import { Button } from "../../ui/Button";
import { Radio } from "../../ui/Radio";
import { useHfToken } from "../../shared/HfTokenField";
import type { TableModel } from "../../shared/modelTable/context";
import { toTableModel } from "../../shared/modelTable/tableModel";
import {
  ModelTable,
  NO_FILTERS,
  useModelFilters,
  type TableSection,
} from "../../shared/modelTable/ModelTable";
import { ModelTableRow } from "../../shared/modelTable/ModelTableRow";
import { OnboardingShell, ScreenHeader, ScreenMain } from "../OnboardingShell";
import { useOnboardingStore } from "../onboardingStore";
import { useDownloadWords } from "../DownloadStatus";
import type { useOnboardingModels } from "../useOnboardingModels";
import { HfTokenPanel } from "./HfTokenPanel";
import {
  DownloadLine,
  ModelCard,
  isLoadingLine,
  vtName,
  type CardRole,
} from "./ModelCard";
import { moveModels } from "./modelTransitions";
import "./modelTransitions.css";

type Models = ReturnType<typeof useOnboardingModels>;

const ShowAllArrow = () => (
  <span
    aria-hidden="true"
    className="inline-block size-[6px] shrink-0 -rotate-45 border-e-[1.5px] border-b-[1.5px] border-current rtl:rotate-45"
  />
);

const typesCharacter = (e: KeyboardEvent | globalThis.KeyboardEvent) =>
  e.key.length === 1 && e.key !== " " && !e.metaKey && !e.ctrlKey && !e.altKey;

const FORM_TAGS = new Set(["INPUT", "TEXTAREA", "SELECT"]);

/** Which model is selected, and which extra card (picked from the full list) shows. */
const useSelection = (models: Models) => {
  const { modelId, extraModelId, downloadId, set } = useOnboardingStore();
  const recommended =
    models.picks.find((p) => p.role === "pick") ?? models.picks[0];
  const suggested = (id: string | null) =>
    !!id && models.picks.some((p) => p.model.id === id);
  // A download from before the languages changed goes on, but is only the
  // choice while it still hears them all.
  const suits = (id: string | null) => {
    const model = models.modelFor(id);
    return suggested(id) || (!!model && !models.grading.missing(model).length);
  };
  const selectedId =
    (models.modelFor(modelId) && modelId) ??
    (suits(downloadId) ? downloadId : null) ??
    recommended?.model.id ??
    null;

  let extraId: string | null;
  if (selectedId && !suggested(selectedId)) extraId = selectedId;
  else extraId = suggested(extraModelId) ? null : extraModelId;

  useEffect(() => {
    if (extraId !== extraModelId) set({ extraModelId: extraId });
  }, [extraId, extraModelId, set]);

  return { recommended, selectedId, extraId, downloadId };
};

interface ModelProps {
  models: Models;
  /** The chosen model's catalog id, once Download or Continue is pressed. */
  onChoose: (modelId: string) => void;
  onBack?: () => void;
  progress?: { index: number; count: number };
}

interface FrameProps {
  progress: ModelProps["progress"];
  onBack: (() => void) | undefined;
  hint: ReactNode;
  primary: ReactNode;
  layoutProps: { layout?: "top"; className?: string };
  rootRef: RefObject<HTMLDivElement>;
  children: ReactNode;
}

/** Shell and main block shared by the card view and the table view. */
const ModelFrame: FC<FrameProps> = ({
  rootRef,
  layoutProps,
  children,
  ...shell
}) => {
  const { t } = useTranslation();
  return (
    <OnboardingShell {...shell}>
      <ScreenMain
        ref={rootRef}
        align="stretch"
        data-model-root=""
        header={
          <ScreenHeader
            title={
              <span data-vt="mf-title">{t("onboarding.model.title")}</span>
            }
            sub={<span data-vt="mf-sub">{t("onboarding.model.subtitle")}</span>}
          />
        }
        {...layoutProps}
      >
        {children}
      </ScreenMain>
    </OnboardingShell>
  );
};

/** Screen 3: choose among the suggested models, or open the full table. */
export const Model: FC<ModelProps> = ({
  progress,
  models,
  onBack,
  onChoose,
}) => {
  const { t } = useTranslation();
  const words = useDownloadWords();
  const { preview, set } = useOnboardingStore();
  const hf = useHfToken({ persist: !preview });
  const [tableOpen, setTableOpen] = useState(false);
  const { filters, setFilters, matches } = useModelFilters();
  const rootRef = useRef<HTMLDivElement>(null);
  const groupRef = useRef<HTMLDivElement>(null);
  const { recommended, selectedId, extraId, downloadId } = useSelection(models);

  const { picks, groups, known, untested, grading } = models;
  const findRow = (id: string): ModelRow | undefined =>
    [...groups.picks, ...groups.others, ...groups.partial, ...untested].find(
      (r) => r.model.id === id,
    );
  const sizeText = (m: CatalogModel) =>
    formatModelSize(models.infoFor(m)?.size_mb);

  const animated = (update: () => void) => moveModels(rootRef.current, update);

  const openTable = (query = "") =>
    animated(() => {
      setFilters({ ...NO_FILTERS, query });
      setTableOpen(true);
    });
  const closeTable = () =>
    animated(() => {
      setTableOpen(false);
      setFilters(NO_FILTERS);
    });

  const select = (id: string, withMotion: boolean) => {
    const apply = () => set({ modelId: id });
    if (withMotion) animated(apply);
    else apply();
  };

  // Typing anywhere on this screen opens the full table, seeded as the query.
  useEffect(() => {
    if (tableOpen) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      const el = e.target as HTMLElement | null;
      if (el && FORM_TAGS.has(el.tagName)) return;
      if (!typesCharacter(e)) return;
      e.preventDefault();
      openTable(e.key);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [tableOpen]);

  if (!recommended || !selectedId) return null;
  const selected = models.modelFor(selectedId) ?? recommended.model;

  const loading = models.modelFor(downloadId);
  const loadingState = models.downloadState(loading);
  const loadingSizeMb = loading && models.infoFor(loading)?.size_mb;
  const lineActive = (id: string) =>
    isLoadingLine(id, downloadId, loadingState);

  const downloadSlot = (id: string): ReactNode => {
    if (id === downloadId && loadingState.state === "failed")
      return <DownloadLine state={loadingState} sizeMb={loadingSizeMb} />;
    return lineActive(id) ? (
      <DownloadLine state={loadingState} sizeMb={loadingSizeMb} />
    ) : null;
  };

  // The button only downloads when nothing is on disk or running for this
  // model; a stopped download makes it a retry.
  const selectedPhase = models.downloadState(selected).state;
  const carryOn =
    selectedPhase === "ready" ||
    (downloadId === selectedId && selectedPhase !== "failed");
  // Switching away pauses the running download (its partial file stays).
  const pausing =
    loading && loading.id !== selectedId && loadingState.state === "downloading"
      ? { name: loading.name, percent: words.percent(loadingState) }
      : null;
  const tokenMissing = !carryOn && hf.status !== "ok";

  const primaryLabel = carryOn
    ? t("onboarding.shell.continue")
    : t(
        pausing
          ? "onboarding.model.downloadInstead"
          : "onboarding.model.download",
        { size: sizeText(selected) },
      );

  let hint: ReactNode = "";
  if (tokenMissing) hint = t("hfToken.required");
  else if (pausing)
    hint = (
      <div className="text-start leading-[1.35]">
        <div className="truncate font-medium text-text">
          {t("onboarding.model.pauses", pausing)}
        </div>
        <div className="truncate text-label">
          {t("onboarding.model.resumeLater")}
        </div>
      </div>
    );
  else if (!carryOn) hint = t("onboarding.model.hint");

  const primary = (
    <Button
      variant="primary"
      size="lg"
      disabled={tokenMissing}
      onClick={() => onChoose(selectedId)}
    >
      {primaryLabel}
    </Button>
  );

  if (tableOpen) {
    const visible = (rows: ModelRow[]): TableModel[] =>
      rows
        .flatMap((row) => {
          const info = models.infoFor(row.model);
          return info ? [{ ...toTableModel(info, t), id: row.model.id }] : [];
        })
        .filter(matches);
    // A pick can miss a language when no model hears all of them.
    const hearsAll = (row: ModelRow) => !row.missing.length;
    const sections: TableSection[] = [
      {
        key: "fits",
        label: t("onboarding.model.model"),
        rows: visible([...groups.picks.filter(hearsAll), ...groups.others]),
      },
      {
        key: "partial",
        label: t("modelTable.missingLanguage"),
        rows: visible([
          ...groups.picks.filter((row) => !hearsAll(row)),
          ...groups.partial,
        ]),
      },
      {
        key: "untested",
        label: t("settings.models.sections.untested"),
        note: t("settings.models.untestedNote"),
        rows: visible(untested),
      },
    ].filter((section) => section.rows.length > 0);

    const renderRow = (entry: TableModel) => {
      const on = entry.id === selectedId;
      const bar = lineActive(entry.id)
        ? {
            state:
              loadingState.state === "checking"
                ? ("checking" as const)
                : ("downloading" as const),
            percent:
              (loadingState.state === "downloading"
                ? loadingState.progress
                : 1) * 100,
          }
        : null;
      return (
        <ModelTableRow
          key={entry.id}
          entry={entry}
          selected={on}
          mark={<Radio checked={on} />}
          download={bar}
          onActivate={() => select(entry.id, false)}
          vt={(part) => vtName(entry.id, part)}
        />
      );
    };

    return (
      <ModelFrame
        progress={progress}
        onBack={closeTable}
        hint={hint}
        primary={primary}
        rootRef={rootRef}
        layoutProps={{ layout: "top" }}
      >
        <HfTokenPanel hf={hf} />
        <ModelTable
          grading={grading}
          filters={filters}
          setFilters={setFilters}
          sections={sections}
          renderRow={renderRow}
          onEscape={closeTable}
          focusOnMount
        />
      </ModelFrame>
    );
  }

  const extraRow = extraId ? findRow(extraId) : undefined;
  const lineup: { row: ModelRow; role: CardRole }[] = [];
  for (const { model, role } of picks) {
    const row = findRow(model.id);
    if (row) lineup.push({ row, role });
  }
  if (extraRow) lineup.push({ row: extraRow, role: "extra" });
  const crowded = lineup.length > 3;
  const columns = crowded ? 2 : lineup.length;

  // Arrow keys move the choice between cards, like any radio group.
  const onGroupKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[
      e.key as "ArrowRight"
    ];
    if (!step) return;
    e.preventDefault();
    const order = lineup.map((entry) => entry.row.model.id);
    const target =
      order[(order.indexOf(selectedId) + step + order.length) % order.length];
    if (!target || target === selectedId) return;
    select(target, true);
    requestAnimationFrame(() =>
      groupRef.current
        ?.querySelector<HTMLElement>(`[data-card="${CSS.escape(target)}"]`)
        ?.focus(),
    );
  };

  return (
    <ModelFrame
      progress={progress}
      onBack={onBack}
      hint={hint}
      primary={primary}
      rootRef={rootRef}
      // Four cards outgrow the screen: scroll instead of sliding under the footer.
      layoutProps={{ className: crowded ? "overflow-y-auto pb-[6px]" : "" }}
    >
      <HfTokenPanel hf={hf} />
      <div
        ref={groupRef}
        role="radiogroup"
        aria-label={t("onboarding.model.label")}
        onKeyDown={onGroupKey}
        style={{ gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))` }}
        className="grid w-full flex-none gap-x-[10px] gap-y-[10px] text-start"
      >
        {lineup.map(({ row, role }) => (
          <ModelCard
            key={row.model.id}
            row={row}
            role={role}
            compact={!!extraRow}
            on={row.model.id === selectedId}
            grading={grading}
            sizeText={sizeText(row.model)}
            downloading={downloadSlot(row.model.id)}
            onPick={() => select(row.model.id, true)}
          />
        ))}
      </div>
      <button
        type="button"
        onClick={() => openTable()}
        className={`${crowded ? "mt-[8px]" : "mt-[14px]"} inline-flex cursor-pointer items-center gap-[4px] self-start rounded-[4px] text-small text-accent-text hover:underline focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent`}
      >
        {t("onboarding.model.showAll", { count: known.length })}
        <ShowAllArrow />
      </button>
    </ModelFrame>
  );
};
