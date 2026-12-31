import React, {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { commands, type ChineseScript } from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { useOsType } from "@/hooks/useOsType";
import { useModelStore } from "@/stores/modelStore";
import {
  isChinese,
  type ChineseScriptChoice,
} from "@/lib/utils/languageSuggestions";
import type { OSType } from "@/lib/utils/keyboard";
import {
  STEP_ORDER,
  clearOnboardingProgress,
  useOnboardingStore,
  type OnboardingStep,
} from "./onboardingStore";
import {
  usePermissions,
  type Permissions as PermissionState,
} from "./usePermissions";
import { useOnboardingModels } from "./useOnboardingModels";
import { DownloadStatus, type ModelLoad } from "./DownloadStatus";
import { downloadPick } from "./downloadPick";
import { moveScreens } from "./screenTransitions";
import { Welcome } from "./screens/Welcome";
import { Permissions } from "./screens/Permissions";
import { Model } from "./screens/Model";
import { Demo } from "./screens/Demo";
import { TryIt } from "./screens/TryIt";
import "./screenTransitions.css";

interface OnboardingFlowProps {
  /** Inert walkthrough: no prompts, downloads or setting writes. */
  preview?: boolean;
  /** Where a preview opens. */
  previewStep?: OnboardingStep;
  /** Runs after the last screen, to hand over to Settings. */
  onComplete: () => void;
}

const SCRIPT_TO_SETTING: Record<ChineseScriptChoice, ChineseScript> = {
  "zh-Hans": "simplified",
  "zh-Hant": "traditional_tw",
  "zh-HK": "traditional_hk",
};

type Models = ReturnType<typeof useOnboardingModels>;
type FlowState = ReturnType<typeof useOnboardingStore.getState>;

/** Everything a screen builder may need, assembled once per render. */
interface Scene {
  preview: boolean;
  os: OSType;
  step: OnboardingStep;
  progress: { index: number; count: number };
  flow: FlowState;
  permissions: PermissionState;
  models: Models;
  /** The model the user picked, once it is one the app offers. */
  picked: Models["offered"][number] | undefined;
  selectedModelId: string | undefined;
  /** The model is on disk and the one in use. */
  ready: boolean;
  /** It isn't on disk yet. */
  needsDownload: boolean;
  /** Its download stopped. */
  failed: boolean;
  /** What became of loading it. */
  load: ModelLoad;
  forward: () => void;
  backward: () => void;
  jump: (to: OnboardingStep) => void;
  finish: () => Promise<void>;
  startModel: (id: string) => void;
  saveLanguages: () => void;
}

const footerStatus = (s: Scene) => (
  <DownloadStatus models={s.models} model={s.picked} load={s.load} />
);

/** The model downloaded was chosen for these languages, or hears them all. One
 * that is only selected in the list isn't chosen yet, and a download that
 * stopped, or a model that didn't load, is no model. */
const hasModel = (s: Scene): boolean =>
  !s.failed &&
  s.load !== "failed" &&
  !!s.picked &&
  (s.flow.chosenId === s.picked.id ||
    !s.models.grading.missing(s.picked).length);

/** One builder per step: the screen and what its buttons do. */
const SCREENS: Record<OnboardingStep, (s: Scene) => ReactNode> = {
  welcome: (s) => (
    <Welcome
      progress={s.progress}
      onContinue={() => {
        s.saveLanguages();
        // The new languages may need another model first.
        if (s.flow.returnTo) s.jump(hasModel(s) ? s.flow.returnTo : "model");
        else s.forward();
      }}
    />
  ),
  permissions: (s) => (
    <Permissions
      permissions={s.permissions}
      progress={s.progress}
      onBack={s.backward}
      onContinue={s.forward}
    />
  ),
  model: (s) => (
    <Model
      progress={s.progress}
      models={s.models}
      onBack={
        s.flow.returnTo
          ? () => s.jump(hasModel(s) ? s.flow.returnTo! : "welcome")
          : s.backward
      }
      onChoose={(id) => {
        s.startModel(id);
        s.flow.returnTo ? s.jump(s.flow.returnTo) : s.forward();
      }}
    />
  ),
  demo: (s) => (
    <Demo
      progress={s.progress}
      os={s.os}
      ready={s.ready}
      needsDownload={s.needsDownload}
      downloadFailed={s.failed}
      loadFailed={s.load === "failed"}
      download={footerStatus(s)}
      onRetry={() => s.picked && s.startModel(s.picked.id)}
      onBack={s.backward}
      onContinue={() => moveScreens("in", s.forward)}
    />
  ),
  try: (s) => tryIt(s),
  done: (s) => tryIt(s),
};

/** Try it and All set are one element, so the note stays mounted between them. */
const tryIt = (s: Scene) => (
  <TryIt
    key="try"
    progress={s.progress}
    os={s.os}
    finished={s.step === "done"}
    model={s.picked ?? s.models.catalogFor(s.selectedModelId ?? "")}
    ready={s.ready}
    checking={!s.needsDownload && s.load === "checking"}
    needsDownload={s.needsDownload}
    downloadFailed={s.failed}
    loadFailed={s.load === "failed"}
    download={footerStatus(s)}
    onRetry={() => s.picked && s.startModel(s.picked.id)}
    onChangeModel={() => s.jump("model")}
    onEdit={(to) => s.flow.set({ step: to, returnTo: "done" })}
    onBack={() => moveScreens("out", s.backward)}
    onArrive={() => s.jump("done")}
    onUnfinish={() => s.jump("try")}
    onDone={s.finish}
  />
);

/** Once the catalog is in: resume an interrupted download, or adopt a model on disk. */
const useAdoptExistingModel = (preview: boolean, models: Models) => {
  const { settings } = useSettings();
  useEffect(() => {
    if (preview || models.offered.length === 0) return;
    const flow = useOnboardingStore.getState();
    if (flow.downloadId) {
      const known = models.modelFor(flow.downloadId);
      if (known && models.downloadState(known).state === "none")
        flow.set({ downloadFailed: true });
      return;
    }
    const onDisk = models.offered.filter(
      (m) => models.infoFor(m)?.is_downloaded,
    );
    if (onDisk.length === 0) return;
    const selected = models.catalogFor(settings?.selected_model ?? "");
    const isRecommended = (m: (typeof onDisk)[number]) =>
      models.picks.some((p) => p.model.id === m.id);
    const chosen =
      onDisk.find((m) => m.id === selected?.id) ??
      onDisk.find(isRecommended) ??
      onDisk[0];
    flow.set({ downloadId: chosen.id });
    // The list loads once; the decision is not revisited.
  }, [models.offered.length]);
};

/** The last load: the model it is for, and how it went. */
interface LastLoad {
  id: string;
  load: "loading" | "loaded" | "failed";
}

interface ModelEvent {
  event_type: string;
  model_id: string | null;
  model_name: string | null;
}

/** Where a model is once the app has sent this event about it. */
const LOAD_AFTER: Record<string, LastLoad["load"] | undefined> = {
  loading_started: "loading",
  loading_completed: "loaded",
  loading_failed: "failed",
  // Unload set to Immediately: it is loaded with each dictation.
  selection_changed: "loaded",
};

/** The app answers what it has loaded from memory, at once. Past this wait
 * it won't answer at all. */
const STATUS_WAIT_MS = 5000;

/** The engine holds this model and it is the one selected. */
const isInUse = async (id: string): Promise<boolean> => {
  if (useModelStore.getState().currentModel !== id) return false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const status = await Promise.race([
    commands.getModelLoadStatus(),
    new Promise<never>((_, fail) => {
      timer = setTimeout(() => fail(new Error("no answer")), STATUS_WAIT_MS);
    }),
  ]).finally(() => clearTimeout(timer));
  if (status.status !== "ok" || !status.data?.is_loaded) return false;
  return status.data.current_model === id;
};

/** Makes the picked model the active one as soon as it is on disk. One that
 * can't be loaded isn't tried again until `retry`. The app names a model as
 * selected before it has loaded it, so only the end of the load counts.
 * `onOther` hears of a model the app loads or uses without being asked here, as
 * from the tray menu, and says whether setup goes on with that. The person's
 * own pick comes first while it downloads or loads. */
const useActivateDownloaded = (
  preview: boolean,
  info: ReturnType<Models["infoFor"]>,
  isDownloading: boolean,
  onOther: (id: string) => boolean,
): { load: ModelLoad; retry: () => void } => {
  const activate = useModelStore((s) => s.selectModel);
  const [last, setLast] = useState<LastLoad | null>(null);
  // Read by a waiting load, which would otherwise see an older render.
  const latest = useRef<LastLoad | null>(null);
  const note = (to: LastLoad | null) => {
    latest.current = to;
    setLast(to);
  };
  const id = info?.is_downloaded ? info.id : null;
  const wanted = useRef(id);
  wanted.current = id;
  // The app refuses a load while another runs, so each waits for the last.
  const queue = useRef(Promise.resolve());
  const isActivating = useRef(false);
  useEffect(() => {
    if (preview || !id || last?.id === id) return;
    queue.current = queue.current.then(async () => {
      if (wanted.current !== id || latest.current?.id === id) return;
      // A request the app refused or never answered is a failed load, with Try
      // Again. Left thrown or waiting, it would hold up every pick after it.
      try {
        if (!(await isInUse(id))) {
          note({ id, load: "loading" });
          isActivating.current = true;
          const works = await activate(id);
          isActivating.current = false;
          if (!works) return note({ id, load: "failed" });
        }
        note({ id, load: "loaded" });
      } catch {
        isActivating.current = false;
        note({ id, load: "failed" });
      }
    });
  }, [preview, id, activate, last]);

  const heard = useRef<(event: ModelEvent) => void>(() => {});
  const endOther = useRef(() => {});
  heard.current = ({ event_type: type, model_id: used, model_name: name }) => {
    const load = LOAD_AFTER[type];
    if (!load || !used || isActivating.current) return;
    endOther.current();
    if (load === "loading")
      queue.current = Promise.all([
        queue.current,
        new Promise<void>((done) => (endOther.current = done)),
      ]).then(() => {});
    // A switch that failed goes back to the model before it, without a name.
    if (type === "selection_changed" && !name) return;
    const now = latest.current;
    const hasOwn =
      isDownloading || (wanted.current && wanted.current !== now?.id);
    if (hasOwn) return;
    if (used === wanted.current) {
      // One that is loaded may be loaded afresh at any time, and fail then.
      if (now?.load !== "loaded" || load === "failed") note({ id: used, load });
    } else if (load !== "failed" && onOther(used)) {
      wanted.current = used;
      note({ id: used, load });
    }
  };
  useEffect(() => {
    if (preview) return;
    const listening = listen<ModelEvent>("model-state-changed", (event) =>
      heard.current(event.payload),
    );
    return () => {
      void listening.then((stop) => stop());
    };
  }, [preview]);

  const load = (): ModelLoad => {
    if (preview) return "loaded";
    if (last && last.id === id) return last.load;
    // Its own load waits for one that is running.
    return last?.load === "loading" ? "loading" : "checking";
  };
  const retry = () => {
    const now = latest.current;
    const isLost =
      now?.load === "loaded" &&
      useModelStore.getState().currentModel !== now.id;
    if (now?.load === "failed" || isLost) note(null);
  };
  return { load: load(), retry };
};

/** Demo and Try it teach hold and tap, which only hold_or_toggle supports. */
const useHoldOrToggleActivation = (preview: boolean) => {
  const { settings, updateSetting } = useSettings();
  const current = settings?.shortcut_activation;
  const applied = useRef(false);
  useEffect(() => {
    if (preview || !current || applied.current) return;
    applied.current = true;
    if (current !== "hold_or_toggle")
      updateSetting("shortcut_activation", "hold_or_toggle");
  }, [preview, current]);
};

/** Starts the flow from storage (or a preview step) before the first paint. */
const usePreviewLifecycle = (
  preview: boolean,
  previewStep?: OnboardingStep,
) => {
  const { i18n } = useTranslation();
  useLayoutEffect(() => {
    const flow = useOnboardingStore.getState();
    flow.reset(preview);
    if (preview && previewStep) flow.set({ step: previewStep });
    return () => {
      if (preview) useOnboardingStore.getState().reset(false);
    };
    // Mount only.
  }, []);

  // A preview may switch the UI language on Welcome; put it back on exit.
  useEffect(() => {
    if (!preview) return;
    const original = i18n.language;
    return () => {
      if (i18n.language !== original) i18n.changeLanguage(original);
    };
  }, [preview]);
};

/** First-run onboarding. Progress is saved, so quitting resumes where it left off. */
export const OnboardingFlow: React.FC<OnboardingFlowProps> = ({
  preview = false,
  previewStep,
  onComplete,
}) => {
  const flow = useOnboardingStore();
  const { settings, updateSetting } = useSettings();
  const permissions = usePermissions(preview);
  const os = useOsType();
  const models = useOnboardingModels(flow.languages);

  useAdoptExistingModel(preview, models);
  const picked = models.modelFor(flow.downloadId);
  const { load, retry } = useActivateDownloaded(
    preview,
    picked && models.infoFor(picked),
    ["downloading", "checking"].includes(models.downloadState(picked).state),
    (id) => {
      const used = models.catalogFor(id)?.id;
      if (used)
        flow.set({
          modelId: used,
          chosenId: used,
          downloadId: used,
          downloadFailed: false,
        });
      return used !== undefined;
    },
  );
  useHoldOrToggleActivation(preview);
  usePreviewLifecycle(preview, previewStep);

  if (!permissions.checked) return null;

  const steps = STEP_ORDER.filter(
    (name) => name !== "permissions" || permissions.needed || flow.welcomeBack,
  );
  const step = steps.includes(flow.step) ? flow.step : steps[0];
  const position = steps.indexOf(step);

  const jump = (to: OnboardingStep) =>
    flow.set(
      to === flow.returnTo ? { step: to, returnTo: null } : { step: to },
    );

  const finish = async () => {
    // Login-item changes post a macOS notification, so this waits until now.
    if (!preview) {
      await updateSetting("autostart_enabled", flow.atLogin);
      await commands.completeOnboarding();
    }
    onComplete();
    // After Settings has replaced the flow, so Welcome never flashes.
    if (!preview) clearOnboardingProgress();
  };

  const forward = () => {
    if (position < steps.length - 1) jump(steps[position + 1]);
    else void finish();
  };
  const backward = () => {
    if (position > 0) jump(steps[position - 1]);
  };

  const startModel = (id: string) => {
    if (!preview) downloadPick(models, id, flow.downloadId);
    retry();
    flow.set({ modelId: id, chosenId: id, downloadId: id });
  };

  const saveLanguages = () => {
    if (preview) return;
    const { languages, script } = useOnboardingStore.getState();
    // The model's own Language is left alone; effective_language reads these.
    updateSetting("spoken_languages", languages);
    if (languages.some(isChinese))
      updateSetting("chinese_script", SCRIPT_TO_SETTING[script]);
  };

  const download = preview
    ? ({ state: "ready" } as const)
    : models.downloadState(picked);

  return SCREENS[step]({
    preview,
    os,
    step,
    progress: { index: position, count: steps.length },
    flow,
    permissions,
    models,
    picked,
    selectedModelId: settings?.selected_model,
    ready: download.state === "ready" && load === "loaded",
    needsDownload: download.state !== "ready",
    failed: download.state === "failed",
    load,
    forward,
    backward,
    jump,
    finish,
    startModel,
    saveLanguages,
  });
};
