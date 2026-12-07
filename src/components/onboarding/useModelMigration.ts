import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { commands, type RetiredModel } from "@/bindings";
import { notify } from "@/stores/noticeStore";
import { BYTES_PER_MB } from "@/lib/utils/format";
import {
  deleteRetiredModel,
  findReplacement,
  type ModelMigrationPair,
} from "@/lib/models/retired";
import { useModelStore } from "../../stores/modelStore";
import { useDownloadWords } from "./DownloadStatus";

export type Phase = "choose" | "migrating";
/** A number is download progress in percent. */
export type RowState = "idle" | "ready" | "failed" | number;
type Outcome = "done" | "failed";

interface Options {
  inUseModelId: string;
  onComplete: () => void;
  onChooseAnother: () => void;
}

type Progress = ReturnType<typeof useModelStore.getState>["downloadProgress"];

/** Combined speed and bytes left; `measured` is false until every active download reports a rate. */
const tally = (
  active: { pair: ModelMigrationPair; percent: number }[],
  progress: Progress,
) => {
  let perSecond = 0;
  let left = 0;
  let measured = true;
  for (const { pair, percent } of active) {
    const p = progress[pair.replacement.id];
    if (p?.bytes_per_sec == null) measured = false;
    perSecond += p?.bytes_per_sec ?? 0;
    left +=
      p && p.total > 0
        ? p.total - p.downloaded
        : Number(pair.replacement.size_mb) * BYTES_PER_MB * (1 - percent / 100);
  }
  return { perSecond, left, measured };
};

type Outcomes = Record<string, Outcome | undefined>;

/** The retired models, listed once the model store has loaded. */
const useRetiredList = (
  inUseModelId: string,
  loading: boolean,
  fallBack: () => void,
) => {
  const [list, setList] = useState<RetiredModel[] | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const asked = useRef(false);
  useEffect(() => {
    if (asked.current || loading) return;
    asked.current = true;
    const lead = (m: RetiredModel) => (m.id === inUseModelId ? 1 : 0);
    commands
      .getRetiredModels()
      .then((found) => {
        setList(found.sort((a, b) => lead(b) - lead(a)));
        setPicked(new Set([inUseModelId]));
      })
      .catch((e) => {
        // No list means nothing to update: fall back to the picker.
        console.error("Failed to list retired models:", e);
        fallBack();
      });
  }, [loading, inUseModelId, fallBack]);
  return { list, picked, setPicked };
};

interface Finalize {
  phase: Phase;
  chosen: ModelMigrationPair[];
  rows: ModelMigrationPair[];
  picked: Set<string>;
  outcomes: Outcomes;
  targetId: string | undefined;
  isReady: (p: ModelMigrationPair) => boolean;
  record: (retiredId: string, outcome?: Outcome) => void;
  inFlight: { current: Set<string> };
  onComplete: () => void;
}

/** Switches to each ready replacement, drops its old file, then closes up. */
const useFinalize = (f: Finalize) => {
  const { t } = useTranslation();
  const selectModel = useModelStore((s) => s.selectModel);
  const closing = useRef(false);
  const { phase, chosen, rows, picked, outcomes, targetId } = f;

  // The old file goes only after the switch succeeds, so a failure never
  // leaves neither version.
  useEffect(() => {
    if (phase !== "migrating") return;
    for (const p of chosen) {
      const oldId = p.retired.id;
      if (f.inFlight.current.has(oldId)) continue;
      if (outcomes[oldId] === "failed" || !f.isReady(p)) continue;
      f.inFlight.current.add(oldId);
      void (async () => {
        const switched =
          oldId !== targetId || (await selectModel(p.replacement.id));
        if (!switched) {
          notify({ title: t("onboarding.errors.selectModel") });
          f.inFlight.current.delete(oldId);
          f.record(oldId, "failed");
          return;
        }
        await deleteRetiredModel(oldId);
        f.record(oldId, "done");
      })();
    }
  }, [phase, chosen, outcomes, targetId, f.isReady, selectModel, t]);

  // Done once the target is switched to and every other pick has finished or
  // failed. A failed extra keeps its old file (the Models page notice can
  // clean it up); unticked models are removed here.
  useEffect(() => {
    if (phase !== "migrating" || closing.current) return;
    const targetPending =
      targetId !== undefined && outcomes[targetId] !== "done";
    if (targetPending || chosen.some((p) => !outcomes[p.retired.id])) return;
    closing.current = true;
    void (async () => {
      for (const p of rows)
        if (!picked.has(p.retired.id)) await deleteRetiredModel(p.retired.id);
      f.onComplete();
    })();
  }, [phase, targetId, picked, outcomes, chosen, rows, f.onComplete]);
};

/** Updates retired models to their replacements, then removes the old files. */
export const useModelMigration = ({
  inUseModelId,
  onComplete,
  onChooseAnother,
}: Options) => {
  const words = useDownloadWords();
  const store = useModelStore();
  const { models, loading, downloadProgress, downloadModel } = store;
  const { downloadingModels, verifyingModels } = store;
  const { list, picked, setPicked } = useRetiredList(
    inUseModelId,
    loading,
    onChooseAnother,
  );
  const [phase, setPhase] = useState<Phase>("choose");
  const [outcomes, setOutcomes] = useState<Outcomes>({});
  const inFlight = useRef(new Set<string>());

  // A row drops only if RETIRED_ONNX_MODELS drifts from catalog.json.
  const rows: ModelMigrationPair[] = useMemo(
    () =>
      (list ?? []).flatMap((old) => {
        const replacement = findReplacement(models, old);
        return replacement ? [{ retired: old, replacement }] : [];
      }),
    [list, models],
  );
  const chosen = useMemo(
    () => rows.filter((p) => picked.has(p.retired.id)),
    [rows, picked],
  );
  // The model in use becomes the selected one if ticked, else the first ticked.
  const target = chosen.find((p) => p.retired.id === inUseModelId) ?? chosen[0];
  const targetId = target?.retired.id;
  const pending = chosen.filter((p) => !p.replacement.is_downloaded);
  const downloadMb = pending.reduce(
    (sum, p) => sum + Number(p.replacement.size_mb),
    0,
  );

  // Downloaded and verified: safe to switch to, and to drop the old one.
  const isReady = useCallback(
    ({ replacement: { id, is_downloaded } }: ModelMigrationPair) =>
      is_downloaded && !(id in downloadingModels) && !(id in verifyingModels),
    [downloadingModels, verifyingModels],
  );

  const stateOf = (p: ModelMigrationPair): RowState => {
    if (phase === "choose" || !picked.has(p.retired.id)) return "idle";
    const outcome = outcomes[p.retired.id];
    if (outcome) return outcome === "done" ? "ready" : "failed";
    const id = p.replacement.id;
    if (id in downloadingModels) return downloadProgress[id]?.percentage ?? 0;
    // Verifying, waiting for the model list, or being switched to: the bytes
    // are all here.
    return 100;
  };

  const states = chosen.map((pair) => ({ pair, state: stateOf(pair) }));
  const downloading = states.some(({ state }) => typeof state === "number");
  const targetFailed =
    targetId !== undefined && outcomes[targetId] === "failed";
  const loadingTarget =
    phase === "migrating" &&
    !downloading &&
    target !== undefined &&
    !outcomes[target.retired.id] &&
    isReady(target);

  const active = states.flatMap(({ pair, state }) =>
    typeof state === "number" && state < 100 ? [{ pair, percent: state }] : [],
  );
  const { perSecond, left, measured } = tally(active, downloadProgress);
  const timeLeft = words.time(
    measured && perSecond > 0 && left > 0 ? left / perSecond : null,
  );

  const record = (retiredId: string, outcome?: Outcome) =>
    setOutcomes((prev) => ({ ...prev, [retiredId]: outcome }));

  const fetchReplacement = async (p: ModelMigrationPair) => {
    record(p.retired.id);
    // The store's model-download-failed listener raises the notice.
    if (!(await downloadModel(p.replacement.id)))
      record(p.retired.id, "failed");
  };

  useFinalize({
    phase,
    chosen,
    rows,
    picked,
    outcomes,
    targetId,
    isReady,
    record,
    inFlight,
    onComplete,
  });

  return {
    loaded: list !== null,
    rows,
    chosen,
    phase,
    picked,
    stateOf,
    toggle: (id: string) =>
      setPicked((prev) => {
        const next = new Set(prev);
        if (!next.delete(id)) next.add(id);
        return next;
      }),
    start: () => {
      setPhase("migrating");
      // All at once; replacements already on disk are picked up by the effect.
      pending.forEach((p) => void fetchReplacement(p));
    },
    retry: (p: ModelMigrationPair) => {
      record(p.retired.id);
      inFlight.current.delete(p.retired.id);
      // One that downloaded but could not be selected only needs the finalize
      // step again, which the effect reruns once it is no longer failed.
      if (!isReady(p)) void fetchReplacement(p);
    },
    pendingCount: pending.length,
    downloadMb,
    downloading,
    targetFailed,
    loadingTarget,
    targetName: target?.replacement.name ?? "",
    timeLeft,
    perSecond,
    words,
  };
};
