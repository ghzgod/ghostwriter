import { create } from "zustand";
import * as suggestions from "@/lib/utils/languageSuggestions";
import type { ChineseScriptChoice } from "@/lib/utils/languageSuggestions";

export const STEP_ORDER = [
  "welcome",
  "permissions",
  "model",
  "demo",
  "try",
  "done",
] as const;

export type OnboardingStep = (typeof STEP_ORDER)[number];

interface Lessons {
  hold: boolean;
  tap: boolean;
}

/** Everything that survives a relaunch. */
interface Progress {
  atLogin: boolean;
  step: OnboardingStep;
  returnTo: OnboardingStep | null;
  lessons: Lessons;
  welcomeBack: boolean;
  languages: string[];
  script: ChineseScriptChoice;
  downloadId: string | null;
  /** The model highlighted in the list. */
  modelId: string | null;
  /** The model confirmed for `languages` with Download or Continue. */
  chosenId: string | null;
  extraModelId: string | null;
}

interface OnboardingState extends Progress {
  /** Inert walkthrough: nothing is saved and nothing is prompted. */
  preview: boolean;
  /** Session only: the download for `downloadId` ended without a model. */
  downloadFailed: boolean;
  set: (patch: Partial<Progress & { downloadFailed: boolean }>) => void;
  setLessons: (patch: Partial<Lessons>) => void;
  reset: (preview: boolean) => void;
}

const STORAGE_KEY = "ghostwriter.onboarding";

const isKnownStep = (v: unknown) => STEP_ORDER.some((s) => s === v);
const isBoolean = (v: unknown) => typeof v === "boolean";
const isIdOrNull = (v: unknown) => v === null || typeof v === "string";

/** One validator per saved field; the keys of this table are what gets saved. */
const VALIDATORS: { [K in keyof Progress]: (v: unknown) => boolean } = {
  step: isKnownStep,
  languages: (v) =>
    Array.isArray(v) && v.every((entry) => typeof entry === "string"),
  script: (v) => suggestions.CHINESE_SCRIPTS.some((c) => c.id === v),
  modelId: isIdOrNull,
  chosenId: isIdOrNull,
  extraModelId: isIdOrNull,
  downloadId: isIdOrNull,
  welcomeBack: isBoolean,
  lessons: (v) => {
    const l = v as Partial<Lessons> | null;
    return (
      !!l && typeof l === "object" && isBoolean(l.hold) && isBoolean(l.tap)
    );
  },
  returnTo: (v) => v === null || isKnownStep(v),
  atLogin: isBoolean,
};

const FIELDS = Object.keys(VALIDATORS) as (keyof Progress)[];

const defaults = (): Progress => ({
  atLogin: true,
  lessons: { tap: false, hold: false },
  welcomeBack: false,
  returnTo: null,
  step: STEP_ORDER[0],
  languages: suggestions.suggestedLanguages(),
  script: suggestions.suggestedScript(),
  extraModelId: null,
  modelId: null,
  chosenId: null,
  downloadId: null,
});

const readStored = (): Record<string, unknown> | null => {
  try {
    const parsed: unknown = JSON.parse(
      localStorage.getItem(STORAGE_KEY) ?? "null",
    );
    return parsed && typeof parsed === "object"
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
};

/** Stored progress where each field checks out, defaults everywhere else. */
const restore = (): Progress => {
  const merged: Record<string, unknown> = { ...defaults() };
  const stored = readStored();
  if (stored)
    for (const key of FIELDS)
      if (VALIDATORS[key](stored[key])) merged[key] = stored[key];
  return merged as unknown as Progress;
};

const persist = (state: OnboardingState) => {
  if (state.preview) return;
  const snapshot = Object.fromEntries(FIELDS.map((key) => [key, state[key]]));
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(snapshot));
  } catch {
    // Without storage a relaunch begins again; nothing else depends on it.
  }
};

export const useOnboardingStore = create<OnboardingState>()((put, read) => {
  const apply = (patch: Partial<OnboardingState>) => {
    put(patch);
    persist(read());
  };
  return {
    ...restore(),
    preview: false,
    downloadFailed: false,
    set: apply,
    setLessons: (patch) => apply({ lessons: { ...read().lessons, ...patch } }),
    reset: (preview) =>
      put({
        ...(preview ? defaults() : restore()),
        preview,
        downloadFailed: false,
      }),
  };
});

/** Drop the saved progress and go back to a clean in-memory flow. */
export const clearOnboardingProgress = () => {
  try {
    localStorage.removeItem(STORAGE_KEY);
  } catch {
    // Nothing saved means nothing to drop.
  }
  useOnboardingStore.getState().reset(false);
};
