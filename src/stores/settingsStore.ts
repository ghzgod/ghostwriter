import { create } from "zustand";
import { subscribeWithSelector } from "zustand/middleware";
import { listen } from "@tauri-apps/api/event";
import type {
  AppSettings as Settings,
  SpokenPattern,
  AudioDevice,
  ChineseScript,
  CloseWindowAction,
  TranscribeAcceleratorSetting,
  ShortcutActivation,
  VadBackend,
  LanguageDetectionMode,
  HistoryRetention,
  BuiltinMarkEdit,
  CustomMark,
  CloseMatchMode,
  RestartRemoval,
  BlockedSwap,
  NumberFormat,
  AskSensitivity,
  UnsureCardPosition,
  PowerSaving,
  ModelUnloadTimeout,
  CleanupRunsOn,
  CleanupPower,
  CleanupFallback,
  CleanupReport,
  SuggestedSwap,
} from "@/bindings";
import { commands } from "@/bindings";
import { notify } from "@/stores/noticeStore";
import i18n from "@/i18n";

/** The parts of the dictionary an edit changes; the rest stays as it is. */
export type DictionaryChange = Partial<
  Pick<
    Settings,
    "custom_words" | "word_aliases" | "dictionary_meta" | "dictionary_folders"
  >
>;

interface SettingsStore {
  settings: Settings | null;
  defaultSettings: Settings | null;
  isLoading: boolean;
  isUpdating: Record<string, boolean>;
  audioDevices: AudioDevice[];
  outputDevices: AudioDevice[];
  customSounds: { start: boolean; stop: boolean };
  // null until loadUpdateChecksLocked() resolves
  updateChecksLocked: boolean | null;

  // Actions
  initialize: () => Promise<void>;
  loadDefaultSettings: () => Promise<void>;
  loadUpdateChecksLocked: () => Promise<void>;
  updateSetting: <K extends keyof Settings>(
    key: K,
    value: Settings[K],
    selection?: string | null,
  ) => Promise<boolean>;
  resetSetting: (key: keyof Settings) => Promise<void>;
  refreshSettings: () => Promise<void>;
  refreshAudioDevices: () => Promise<void>;
  refreshOutputDevices: () => Promise<void>;
  saveDictionary: (
    change: DictionaryChange,
    renamed?: { to: string; questions: SuggestedSwap[] },
  ) => Promise<boolean>;
  updateBinding: (id: string, binding: string) => Promise<void>;
  resetBinding: (id: string) => Promise<void>;
  getSetting: <K extends keyof Settings>(key: K) => Settings[K] | undefined;
  isUpdatingKey: (key: string) => boolean;
  playTestSound: (soundType: "start" | "stop") => Promise<void>;
  checkCustomSounds: () => Promise<void>;

  // Internal state setters
  setSettings: (settings: Settings | null) => void;
  setDefaultSettings: (defaultSettings: Settings | null) => void;
  setLoading: (loading: boolean) => void;
  setUpdating: (key: string, updating: boolean) => void;
  setAudioDevices: (devices: AudioDevice[]) => void;
  setOutputDevices: (devices: AudioDevice[]) => void;
  setCustomSounds: (sounds: { start: boolean; stop: boolean }) => void;
}

// Note: Default settings are now fetched from Rust via commands.getDefaultSettings()
// This ensures platform-specific defaults (like overlay_position, shortcuts, paste_method) work correctly

const DEFAULT_AUDIO_DEVICE: AudioDevice = {
  index: "default",
  name: "Default",
  is_default: true,
};

/** Settings with a name for each device, where the backend has none for the
 * system's own choice. */
const withDeviceNames = (settings: Settings): Settings => ({
  ...settings,
  always_on_microphone: settings.always_on_microphone ?? false,
  selected_microphone: settings.selected_microphone ?? "Default",
  clamshell_microphone: settings.clamshell_microphone ?? "Default",
  selected_output_device: settings.selected_output_device ?? "Default",
});

/** A failure whose updater has already raised its own notice. */
class ReportedError extends Error {}

// The backend saves these before it cleans up, so an error says nothing about
// which value it kept.
const RETENTION_KEYS: ReadonlySet<keyof Settings> = new Set<keyof Settings>([
  "history_retention",
  "recording_retention",
]);

/** The writes of one setting, so a late answer can't undo a newer one. */
interface KeyRequests {
  newest: number;
  pending: number;
  newestFailed: boolean;
  /** The last value the backend accepted, and the request that set it. */
  accepted: unknown;
  acceptedSeq: number;
}

const keyRequests = new Map<keyof Settings, KeyRequests>();

/** The newest dictionary write still in flight. */
let dictionaryWrite: Promise<boolean> | null = null;

/** The data of a command's answer; throws when the answer is an error. */
function resultData(result: unknown): unknown {
  if (typeof result !== "object" || result === null) return result;
  const answer = result as {
    status?: unknown;
    error?: unknown;
    data?: unknown;
  };
  if (answer.status === "error") throw new Error(String(answer.error));
  return answer.data;
}

const notifyCleanupIncomplete = () =>
  notify({ title: i18n.t("settings.history.cleanupIncomplete") });

/** The value the backend holds for a setting, or null when it can't be read. */
async function readBackendValue(
  key: keyof Settings,
): Promise<{ value: unknown } | null> {
  try {
    const result = await commands.getAppSettings();
    return result.status === "ok" ? { value: result.data[key] } : null;
  } catch (error) {
    console.error("Failed to re-read settings:", error);
    return null;
  }
}

const settingUpdaters: {
  [K in keyof Settings]?: (
    value: Settings[K],
    selection?: string | null,
  ) => Promise<unknown>;
} = {
  always_on_microphone: (value) =>
    commands.updateMicrophoneMode(value as boolean),
  audio_feedback: (value) =>
    commands.changeAudioFeedbackSetting(value as boolean),
  audio_feedback_volume: (value) =>
    commands.changeAudioFeedbackVolumeSetting(value as number),
  sound_theme: (value) => commands.changeSoundThemeSetting(value as string),
  start_hidden: (value) => commands.changeStartHiddenSetting(value as boolean),
  autostart_enabled: (value) =>
    commands.changeAutostartSetting(value as boolean),
  spoken_languages: (value) =>
    commands.changeSpokenLanguagesSetting(value as string[]),
  update_checks_enabled: (value) =>
    commands.changeUpdateChecksSetting(value as boolean),
  update_checks_automatic: (value) =>
    commands.changeUpdateChecksAutomaticSetting(value as boolean),
  show_whats_new_on_update: (value) =>
    commands.changeShowWhatsNewOnUpdateSetting(value as boolean),
  whats_new_last_seen_version: (value) =>
    commands.changeWhatsNewLastSeenVersionSetting(value as string),
  shortcut_activation: (value) =>
    commands.changeShortcutActivationSetting(value as ShortcutActivation),
  hold_threshold_ms: (value) =>
    commands.changeHoldThresholdMsSetting(value as number),
  selected_microphone: async (value) => {
    const switched = resultData(
      await commands.setSelectedMicrophone(
        (value as string) === "Default" || value === null
          ? "default"
          : (value as string),
      ),
    );
    // The backend went back to the one before and told why.
    if (switched === false)
      throw new ReportedError("The microphone couldn't be opened");
  },
  selected_channel: (value) =>
    commands.setSelectedChannel((value as number | null | undefined) ?? null),
  clamshell_microphone: (value) =>
    commands.setClamshellMicrophone(
      (value as string) === "Default" || value === null
        ? "default"
        : (value as string),
    ),
  selected_output_device: (value) =>
    commands.setSelectedOutputDevice(
      (value as string) === "Default" || value === null
        ? "default"
        : (value as string),
    ),
  history_retention: (value, selection) =>
    commands.updateHistoryRetention(
      value as HistoryRetention,
      selection ?? null,
    ),
  recording_retention: (value, selection) =>
    commands.updateRecordingRetention(
      value as HistoryRetention,
      selection ?? null,
    ),
  translate_to_english: (value) =>
    commands.changeTranslateToEnglishSetting(value as boolean),
  selected_language: (value) =>
    commands.changeSelectedLanguageSetting(value as string),
  overlay_position: (value) =>
    commands.changeOverlayPositionSetting(value as string),
  cleanup_runs_on: (value) =>
    commands.changeCleanupRunsOnSetting(value as CleanupRunsOn),
  cleanup_power: (value) =>
    commands.changeCleanupPowerSetting(value as CleanupPower),
  cleanup_time_limit_secs: (value) =>
    commands.changeCleanupTimeLimitSetting(value as number),
  cleanup_dynamic_wait: (value) =>
    commands.changeCleanupDynamicWaitSetting(value as boolean),
  cleanup_fallback: (value) =>
    commands.changeCleanupFallbackSetting(value as CleanupFallback),
  model_unload_timeout: (value) =>
    commands.setModelUnloadTimeout(value as ModelUnloadTimeout),
  debug_mode: (value) => commands.changeDebugModeSetting(value as boolean),
  // The backend refuses a change that would make two entries conflict.
  close_match_mode: (value) =>
    commands.changeCloseMatchModeSetting(value as CloseMatchMode),
  restart_removal: (value) =>
    commands.changeRestartRemovalSetting(value as RestartRemoval),
  mark_replaced_words: (value) =>
    commands.changeMarkReplacedWordsSetting(value as boolean),
  number_format: (value) =>
    commands.changeNumberFormatSetting(value as NumberFormat),
  spoken_punctuation: (value) =>
    commands.changeSpokenPunctuationSetting(value as boolean),
  spoken_symbols: (value) =>
    commands.changeSpokenSymbolsSetting(value as boolean),
  quote_direct_speech: (value) =>
    commands.changeQuoteDirectSpeechSetting(value as boolean),
  names_by_context: (value) =>
    commands.changeNamesByContextSetting(value as boolean),
  builtin_mark_edits: (value) =>
    commands.updateBuiltinMarkEdits(value as BuiltinMarkEdit[]),
  custom_marks: (value) => commands.updateCustomMarks(value as CustomMark[]),
  spoken_patterns: (value) =>
    commands.updateSpokenPatterns(value as SpokenPattern[]),
  blocked_swaps: (value) => commands.updateBlockedSwaps(value as BlockedSwap[]),
  word_correction_threshold: (value) =>
    commands.changeWordCorrectionThresholdSetting(value as number),
  paste_delay_ms: (value) =>
    commands.changePasteDelayMsSetting(value as number),
  paste_delay_after_ms: (value) =>
    commands.changePasteDelayAfterMsSetting(value as number),
  reliable_paste: (value) =>
    commands.changeReliablePasteSetting(value as boolean),
  paste_method: (value) => commands.changePasteMethodSetting(value as string),
  typing_tool: (value) => commands.changeTypingToolSetting(value as string),
  external_script_path: (value) =>
    commands.changeExternalScriptPathSetting(value as string | null),
  clipboard_handling: (value) =>
    commands.changeClipboardHandlingSetting(value as string),
  auto_submit: (value) => commands.changeAutoSubmitSetting(value as boolean),
  auto_submit_key: (value) =>
    commands.changeAutoSubmitKeySetting(value as string),
  post_process_enabled: (value) =>
    commands.changePostProcessEnabledSetting(value as boolean),
  mute_while_recording: (value) =>
    commands.changeMuteWhileRecordingSetting(value as boolean),
  pause_media_while_recording: (value) =>
    commands.changePauseMediaWhileRecordingSetting(value as boolean),
  append_trailing_space: (value) =>
    commands.changeAppendTrailingSpaceSetting(value as boolean),
  log_level: (value) => commands.setLogLevel(value as any),
  app_language: (value) => commands.changeAppLanguageSetting(value as string),
  theme: (value) => commands.changeThemeSetting(value as string),
  experimental_enabled: (value) =>
    commands.changeExperimentalEnabledSetting(value as boolean),
  lazy_stream_close: (value) =>
    commands.changeLazyStreamCloseSetting(value as boolean),
  airpods_mode: async (value) => {
    const result = await commands.changeAirpodsModeSetting(value as boolean);
    if (result.status === "error") {
      // Rejected changes (e.g. mid-recording) roll the toggle back via the
      // throw below; the notice tells the user why.
      notify({ title: result.error });
      throw new ReportedError(result.error);
    }
  },
  overlay_style: (value) => commands.changeOverlayStyleSetting(value as string),
  overlay_color: (value) => commands.changeOverlayColorSetting(value as string),
  app_icon_color: (value) =>
    commands.changeAppIconColorSetting(value as string),
  overlay_opacity: (value) =>
    commands.changeOverlayOpacitySetting(value as number),
  cancel_when_nothing_heard: (value) =>
    commands.changeCancelWhenNothingHeardSetting(value as boolean),
  silence_timeout_enabled: (value) =>
    commands.changeSilenceTimeoutEnabledSetting(value as boolean),
  silence_timeout_secs: (value) =>
    commands.changeSilenceTimeoutSecsSetting(value as number),
  power_saving: (value) =>
    commands.changePowerSavingSetting(value as PowerSaving),
  ask_when_unsure: (value) =>
    commands.changeAskWhenUnsureSetting(value as boolean),
  learn_from_edits: (value) =>
    commands.changeLearnFromEditsSetting(value as boolean),
  ask_sensitivity: (value) =>
    commands.changeAskSensitivitySetting(value as AskSensitivity),
  unsure_answer_secs: (value) =>
    commands.changeUnsureAnswerSecsSetting(value as number),
  unsure_card_limit_secs: (value) =>
    commands.changeUnsureCardLimitSecsSetting(value as number),
  unsure_card_position: (value) =>
    commands.changeUnsureCardPositionSetting(value as UnsureCardPosition),
  vad_enabled: (value) => commands.changeVadEnabledSetting(value as boolean),
  long_form_chunking: (value) =>
    commands.changeLongFormChunkingSetting(value as boolean),
  vad_backend: async (value) => {
    const result = await commands.changeVadBackendSetting(value as VadBackend);
    if (result.status === "error") {
      // Rejected switches (e.g. mid-recording) roll the dropdown back via the
      // throw below; the notice tells the user why.
      notify({ title: result.error });
      throw new ReportedError(result.error);
    }
  },
  filler_word_removal_enabled: (value) =>
    commands.changeFillerWordRemovalEnabledSetting(value as boolean),
  chinese_script: (value) =>
    commands.changeChineseScriptSetting(value as ChineseScript),
  show_tray_icon: (value) =>
    commands.changeShowTrayIconSetting(value as boolean),
  close_window_action: (value) =>
    commands.changeCloseWindowActionSetting(value as CloseWindowAction),
  transcribe_accelerator: (value) =>
    commands.changeTranscribeAcceleratorSetting(
      value as TranscribeAcceleratorSetting,
    ),
  transcribe_gpu_device: (value) =>
    commands.changeTranscribeGpuDevice(value as string | null),
  extra_recording_buffer_ms: (value) =>
    commands.changeExtraRecordingBufferSetting(value as number),
  language_detection: (value) =>
    commands.changeLanguageDetectionSetting(value as LanguageDetectionMode),
  language_detection_window_secs: (value) =>
    commands.changeLanguageDetectionWindowSetting(value as number),
};

/** The settings with one shortcut's key combination changed; unchanged when the shortcut is unknown. */
function withCurrentBinding(
  settings: Settings,
  id: string,
  current: string,
): Settings {
  const existing = settings.bindings?.[id];
  if (!existing) return settings;
  return {
    ...settings,
    bindings: {
      ...settings.bindings,
      [id]: { ...existing, current_binding: current },
    },
  };
}

export const useSettingsStore = create<SettingsStore>()(
  subscribeWithSelector((set, get) => ({
    settings: null,
    defaultSettings: null,
    isLoading: true,
    isUpdating: {},
    audioDevices: [],
    outputDevices: [],
    customSounds: { start: false, stop: false },
    updateChecksLocked: null,

    // Internal setters
    setSettings: (settings) => set({ settings }),
    setDefaultSettings: (defaultSettings) => set({ defaultSettings }),
    setLoading: (isLoading) => set({ isLoading }),
    setUpdating: (key, updating) =>
      set((state) => ({
        isUpdating: { ...state.isUpdating, [key]: updating },
      })),
    setAudioDevices: (audioDevices) => set({ audioDevices }),
    setOutputDevices: (outputDevices) => set({ outputDevices }),
    setCustomSounds: (customSounds) => set({ customSounds }),

    // Getters
    getSetting: (key) => get().settings?.[key],
    isUpdatingKey: (key) => get().isUpdating[key] || false,

    // Load settings from store
    refreshSettings: async () => {
      try {
        const result = await commands.getAppSettings();
        if (result.status === "ok") {
          set({ settings: withDeviceNames(result.data), isLoading: false });
        } else {
          console.error("Failed to load settings:", result.error);
          set({ isLoading: false });
        }
      } catch (error) {
        console.error("Failed to load settings:", error);
        set({ isLoading: false });
      }
    },

    // Load audio devices
    refreshAudioDevices: async () => {
      try {
        const result = await commands.getAvailableMicrophones();
        if (result.status === "ok") {
          const devicesWithDefault = [
            DEFAULT_AUDIO_DEVICE,
            ...result.data.filter(
              (d) => d.name !== "Default" && d.name !== "default",
            ),
          ];
          set({ audioDevices: devicesWithDefault });
        } else {
          set({ audioDevices: [DEFAULT_AUDIO_DEVICE] });
        }
      } catch (error) {
        console.error("Failed to load audio devices:", error);
        set({ audioDevices: [DEFAULT_AUDIO_DEVICE] });
      }
    },

    // Load output devices
    refreshOutputDevices: async () => {
      try {
        const result = await commands.getAvailableOutputDevices();
        if (result.status === "ok") {
          const devicesWithDefault = [
            DEFAULT_AUDIO_DEVICE,
            ...result.data.filter(
              (d) => d.name !== "Default" && d.name !== "default",
            ),
          ];
          set({ outputDevices: devicesWithDefault });
        } else {
          set({ outputDevices: [DEFAULT_AUDIO_DEVICE] });
        }
      } catch (error) {
        console.error("Failed to load output devices:", error);
        set({ outputDevices: [DEFAULT_AUDIO_DEVICE] });
      }
    },

    // Play a test sound
    playTestSound: async (soundType: "start" | "stop") => {
      try {
        await commands.playTestSound(soundType);
      } catch (error) {
        console.error(`Failed to play test sound (${soundType}):`, error);
      }
    },

    checkCustomSounds: async () => {
      try {
        const sounds = await commands.checkCustomSounds();
        get().setCustomSounds(sounds);
      } catch (error) {
        console.error("Failed to check custom sounds:", error);
      }
    },

    // Update a specific setting. Resolves to true when it was saved.
    updateSetting: async <K extends keyof Settings>(
      key: K,
      value: Settings[K],
      selection?: string | null,
    ) => {
      const { settings, setUpdating } = get();
      const updateKey = String(key);
      let requests = keyRequests.get(key);
      if (!requests) {
        requests = {
          newest: 0,
          pending: 0,
          newestFailed: false,
          accepted: undefined,
          acceptedSeq: 0,
        };
        keyRequests.set(key, requests);
      }
      // With nothing in flight, what's shown is what the backend holds.
      if (requests.pending === 0) requests.accepted = settings?.[key];
      const seq = ++requests.newest;
      requests.pending += 1;
      requests.newestFailed = false;

      const show = (next: unknown) =>
        set((state) => ({
          settings: state.settings ? { ...state.settings, [key]: next } : null,
        }));
      const accept = (accepted: unknown) => {
        if (seq < requests.acceptedSeq) return;
        requests.accepted = accepted;
        requests.acceptedSeq = seq;
        // A newer write failed first, so this is what the backend holds.
        if (requests.newestFailed) show(accepted);
      };

      setUpdating(updateKey, true);

      try {
        show(value);

        const updater = settingUpdaters[key];
        let data: unknown;
        if (updater) {
          data = resultData(await updater(value, selection));
        } else if (key !== "bindings" && key !== "selected_model") {
          console.warn(`No handler for setting: ${String(key)}`);
        }
        accept(value);
        if (
          RETENTION_KEYS.has(key) &&
          ((data as CleanupReport | null | undefined)?.failed ?? 0) > 0
        ) {
          notifyCleanupIncomplete();
        }
        return true;
      } catch (error) {
        console.error(`Failed to update setting ${String(key)}:`, error);
        const cleansUp = RETENTION_KEYS.has(key);
        const actual =
          cleansUp || key === "selected_microphone"
            ? await readBackendValue(key)
            : null;
        if (seq === requests.newest) {
          if (actual)
            accept(cleansUp ? actual.value : (actual.value ?? "Default"));
          requests.newestFailed = true;
          show(requests.accepted);
        }
        if (cleansUp && actual?.value === value) {
          notifyCleanupIncomplete();
          return true;
        }
        if (!(error instanceof ReportedError)) {
          notify({
            title: i18n.t("errors.settingNotSaved"),
            // A cleanup error can name local files.
            detail:
              !cleansUp && error instanceof Error ? error.message : undefined,
          });
        }
        return false;
      } finally {
        requests.pending -= 1;
        if (requests.pending === 0) setUpdating(updateKey, false);
      }
    },

    // Save several parts of the dictionary in one write. Resolves to true
    // when it was saved; a refused change leaves the dictionary as it was.
    // `mergedInto` names the entry that took over the ones removed.
    saveDictionary: async (change, renamed) => {
      const { settings, refreshSettings } = get();
      if (!settings) return false;
      // What is shown may still be on its way to disk. A change that alters
      // nothing shown succeeds only if that write does.
      const unchanged = Object.entries(change).every(
        ([key, value]) =>
          JSON.stringify(value) ===
          JSON.stringify(settings[key as keyof Settings]),
      );
      if (unchanged) return dictionaryWrite ?? true;
      // What it was changed from goes along, so words the app learned in the
      // meantime are kept.
      const edited = <T>(before: T[] | undefined, after: T[] | undefined) =>
        after && { before: before ?? [], after };
      set({ settings: { ...settings, ...change } });
      const earlier = dictionaryWrite;
      const write = (async () => {
        // Built on a change that is still being saved: without that one it
        // could save nothing and still pass, so it is refused with it.
        if (earlier && !(await earlier)) {
          await refreshSettings();
          return false;
        }
        try {
          resultData(
            await commands.saveDictionary({
              words: edited(settings.custom_words, change.custom_words),
              aliases: edited(settings.word_aliases, change.word_aliases),
              meta: edited(settings.dictionary_meta, change.dictionary_meta),
              folders: edited(
                settings.dictionary_folders,
                change.dictionary_folders,
              ),
              merged_into: renamed?.to ?? null,
              questions: renamed?.questions ?? [],
            }),
          );
          return true;
        } catch (error) {
          await refreshSettings();
          notify({
            title: i18n.t("errors.settingNotSaved"),
            detail: error instanceof Error ? error.message : undefined,
          });
          return false;
        }
      })();
      dictionaryWrite = write;
      try {
        return await write;
      } finally {
        if (dictionaryWrite === write) dictionaryWrite = null;
      }
    },

    // Reset a setting to its default value
    resetSetting: async (key) => {
      const { defaultSettings } = get();
      if (defaultSettings) {
        const defaultValue = defaultSettings[key];
        if (defaultValue !== undefined) {
          await get().updateSetting(key, defaultValue as any);
        }
      }
    },

    // Update a specific binding
    updateBinding: async (id, binding) => {
      const { settings, setUpdating } = get();
      const updateKey = `binding_${id}`;
      const originalBinding = settings?.bindings?.[id]?.current_binding;

      setUpdating(updateKey, true);

      try {
        // Optimistic update
        set((state) => ({
          settings: state.settings
            ? withCurrentBinding(state.settings, id, binding)
            : null,
        }));

        const result = await commands.changeBinding(id, binding);

        // Check if the command executed successfully
        if (result.status === "error") {
          throw new Error(result.error);
        }

        // Check if the binding change was successful
        if (!result.data.success) {
          throw new Error(result.data.error || "Failed to update binding");
        }
      } catch (error) {
        console.error(`Failed to update binding ${id}:`, error);

        // Rollback on error, also to no keys (Paste Last starts unset)
        if (originalBinding !== undefined && get().settings) {
          set((state) => ({
            settings: state.settings
              ? withCurrentBinding(state.settings, id, originalBinding)
              : null,
          }));
        }

        // Re-throw to let the caller know it failed
        throw error;
      } finally {
        setUpdating(updateKey, false);
      }
    },

    // Reset a specific binding. Throws when it was refused, for instance
    // because another shortcut has these keys by now.
    resetBinding: async (id) => {
      const { setUpdating, refreshSettings } = get();
      const updateKey = `binding_${id}`;

      setUpdating(updateKey, true);

      try {
        const result = await commands.resetBinding(id);
        if (result.status === "error") throw new Error(result.error);
        if (!result.data.success) {
          throw new Error(result.data.error || "Failed to reset binding");
        }
        await refreshSettings();
      } finally {
        setUpdating(updateKey, false);
      }
    },

    // Load default settings from Rust
    loadDefaultSettings: async () => {
      try {
        const result = await commands.getDefaultSettings();
        if (result.status === "ok") {
          set({ defaultSettings: withDeviceNames(result.data) });
        } else {
          console.error("Failed to load default settings:", result.error);
        }
      } catch (error) {
        console.error("Failed to load default settings:", error);
      }
    },

    // Check whether update checks are locked by system configuration
    // (e.g. GHOSTWRITER_DISABLE_UPDATER, set by the Nix package)
    loadUpdateChecksLocked: async () => {
      try {
        const locked = await commands.isUpdateChecksLocked();
        set({ updateChecksLocked: locked });
      } catch (error) {
        console.error("Failed to check update checks lock state:", error);
        // Fail open: an unknown lock state means "not locked", otherwise the
        // update checker waits for it forever and checks never start.
        set({ updateChecksLocked: false });
      }
    },

    // Initialize everything
    initialize: async () => {
      const {
        refreshSettings,
        checkCustomSounds,
        loadDefaultSettings,
        loadUpdateChecksLocked,
      } = get();

      // Note: Audio devices are NOT refreshed here. The frontend (App.tsx)
      // is responsible for calling refreshAudioDevices/refreshOutputDevices
      // after onboarding completes. This avoids triggering permission dialogs
      // on macOS before the user is ready.
      await Promise.all([
        loadDefaultSettings(),
        refreshSettings(),
        checkCustomSounds(),
        loadUpdateChecksLocked(),
      ]);

      // Re-fetch settings when the backend changes them (e.g. language
      // reset during model switch). The backend is the source of truth.
      listen("model-state-changed", () => {
        get().refreshSettings();
      });
      listen<{ setting?: string }>("settings-changed", (event) => {
        get().refreshSettings();
        if (event.payload.setting === "selected_microphone") {
          get().refreshAudioDevices();
        }
      });
    },
  })),
);
