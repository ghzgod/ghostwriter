import type { Page } from "@playwright/test";

/**
 * A fake Tauri IPC layer for the browser. It answers `invoke` from a table of
 * canned results keyed by command name (snake_case, as the backend names
 * them), keeps the callback and listener plumbing that `@tauri-apps/api` needs
 * so `listen` works, and lets a test emit events into the page.
 */

/** The Email Address example pattern, as the backend sends it. */
export const EMAIL_PATTERN = {
  name: "Email Address",
  enabled: true,
  said: "{name} at {site}",
  typed: "{name}@{site}",
  parts: [
    { slot: "name", kind: "name", words: [] },
    { slot: "site", kind: "web_address", words: [] },
  ],
  spoken_symbols: true,
  lowercase: true,
  only_when: [],
  is_regex: false,
};

export const DEFAULT_SETTINGS = {
  settings_schema_version: 1,
  bindings: {
    transcribe: {
      id: "transcribe",
      name: "Transcribe",
      description: "Start dictation",
      default_binding: "alt+space",
      current_binding: "alt+space",
    },
    cancel: {
      id: "cancel",
      name: "Cancel",
      description: "Cancel dictation",
      default_binding: "escape",
      current_binding: "escape",
    },
  },
  shortcut_activation: "hold_or_toggle",
  hold_threshold_ms: 300,
  audio_feedback: false,
  audio_feedback_volume: 0.5,
  sound_theme: "marimba",
  start_hidden: false,
  autostart_enabled: false,
  update_checks_enabled: false,
  update_checks_automatic: true,
  show_whats_new_on_update: false,
  whats_new_last_seen_version: "2.0.0-beta.1",
  selected_model: "",
  onboarding_completed: true,
  always_on_microphone: false,
  selected_microphone: "Default",
  clamshell_microphone: "Default",
  selected_output_device: "Default",
  translate_to_english: false,
  selected_language: "auto",
  spoken_languages: ["en-US"],
  overlay_position: "bottom",
  overlay_style: "minimal",
  overlay_color: "#1c1c1e",
  app_icon_color: "#2c2c2e",
  overlay_opacity: 94,
  cancel_when_nothing_heard: true,
  silence_timeout_enabled: true,
  silence_timeout_secs: 60,
  debug_mode: false,
  log_level: "info",
  custom_words: [],
  word_aliases: [],
  dictionary_folders: [],
  dictionary_meta: [],
  close_match_mode: "when_unsure",
  ask_when_unsure: false,
  ask_sensitivity: "balanced",
  unsure_answer_secs: 30,
  unsure_card_limit_secs: 2,
  unsure_card_position: "screen_middle",
  unsure_card_spot: null,
  blocked_swaps: [],
  suggested_swaps: [],
  mark_replaced_words: true,
  learn_from_edits: true,
  number_format: {
    enabled: true,
    spell_out_up_to: 9,
    ordinals: true,
    money: true,
    percent: true,
    times: true,
    years: true,
    phone_numbers: true,
    style: "language",
    clock: "twelve",
    phone_style: "dash",
    round_large: true,
    keep_as_words: [],
    removed_phrases: [],
    rules: [],
  },
  spoken_punctuation: true,
  spoken_symbols: true,
  custom_marks: [],
  builtin_mark_edits: [],
  // The settings sweeps (layout, alignment, icons) see a filled list.
  spoken_patterns: [EMAIL_PATTERN],
  model_unload_timeout: "never",
  word_correction_threshold: 0.18,
  history_limit: 5,
  recording_retention_period: "preserve_limit",
  paste_method: "ctrl_v",
  clipboard_handling: "dont_modify",
  auto_submit: false,
  auto_submit_key: "enter",
  post_process_enabled: false,
  cleanup_dynamic_wait: true,
  post_process_provider_id: "",
  post_process_providers: [],
  post_process_api_keys: {},
  post_process_models: {},
  post_process_prompts: [],
  post_process_selected_prompt_id: null,
  hf_token: "",
  mute_while_recording: false,
  pause_media_while_recording: false,
  append_trailing_space: false,
  app_language: "en",
  theme: "light",
  experimental_enabled: false,
  lazy_stream_close: false,
  airpods_mode: false,
  keyboard_implementation: "tauri",
  show_tray_icon: true,
  close_window_action: "keep_running",
  paste_delay_ms: 60,
  paste_delay_after_ms: 50,
  reliable_paste: false,
  typing_tool: "auto",
  external_script_path: null,
  filler_word_removal_enabled: false,
  custom_filler_words: null,
  chinese_script: "as_transcribed",
  transcribe_accelerator: "auto",
  transcribe_gpu_device: null,
  extra_recording_buffer_ms: 0,
  vad_enabled: true,
  vad_backend: "silero",
  long_form_chunking: false,
  language_detection: "auto",
  language_detection_window_secs: 5,
  power_saving: "auto",
};

/** Canned answers by command. A function value is not allowed: data only. */
export type CommandTable = Record<string, unknown>;

export const DEFAULT_COMMANDS: CommandTable = {
  get_app_settings: DEFAULT_SETTINGS,
  get_default_settings: DEFAULT_SETTINGS,
  is_update_checks_locked: false,
  is_transcription_in_progress: false,
  hold_for_restart: true,
  check_custom_sounds: { start: false, stop: false },
  get_retired_models: [],
  get_builtin_marks: [
    ["comma", ","],
    ["colon", ":"],
    ["semicolon", ";"],
    ["question mark", "?"],
    ["exclamation mark", "!"],
    ["exclamation point", "!"],
    ["dot dot dot", "\u2026"],
    ["ellipsis", "\u2026"],
    ["period", "."],
    ["full stop", "."],
    ["new line", "\n"],
    ["new paragraph", "\n\n"],
    ["quote", '"'],
    ["open quote", '"'],
    ["begin quote", '"'],
    ["unquote", '"'],
    ["end quote", '"'],
    ["close quote", '"'],
    ["open paren", "("],
    ["open parenthesis", "("],
    ["close paren", ")"],
    ["close parenthesis", ")"],
    ["open bracket", "["],
    ["close bracket", "]"],
    // From here on, symbols.
    ["slash", "/"],
    ["forward slash", "/"],
    ["backslash", "\\"],
    ["hyphen", "-"],
    ["dash", "-"],
    ["underscore", "_"],
    ["at sign", "@"],
    ["hashtag", "#"],
    ["number sign", "#"],
    ["dollar sign", "$"],
    ["tilde", "~"],
    ["percent sign", "%"],
    ["degree sign", "\u00b0"],
    ["ampersand", "&"],
    ["asterisk", "*"],
    ["plus sign", "+"],
    ["minus sign", "-"],
    ["equals sign", "="],
    ["equal sign", "="],
    ["greater than sign", ">"],
    ["less than sign", "<"],
    ["vertical bar", "|"],
    ["backtick", "`"],
    ["open brace", "{"],
    ["close brace", "}"],
  ].map(([id, typed], i) => ({ id, typed, symbol: i >= 24 })),
  update_builtin_mark_edits: null,
  get_available_models: [],
  get_available_microphones: [],
  get_available_output_devices: [],
  get_available_accelerators: { transcribe: ["auto", "cpu"], gpu_devices: [] },
  get_active_notices: [],
  get_current_model: "",
  get_history_entries: { entries: [], has_more: false },
  get_file_transcriptions: { entries: [], has_more: false },
  get_dictionary_counts: [],
  get_learned_entries: [],
  get_builtin_number_phrases: [
    "nine to five",
    "catch twenty two",
    "one on one",
    "one by one",
    "one or two",
    "one or the other",
    "first come first served",
    "at first",
    "first of all",
    "second guess",
    "second hand",
    "second nature",
    "third party",
    "on second thought",
    "a couple",
    "ten to one",
    "six of one",
    "high five",
    "take five",
    "cloud nine",
    "forty winks",
    "one and only",
    "number one",
    "the one",
    "no one",
    "someone",
    "anyone",
    "everyone",
  ],
  get_usage_totals: { words: 0, speech_ms: 0 },
  get_everyday_aliases: [],
  spoken_pattern_examples: [EMAIL_PATTERN],
  test_spoken_pattern: {
    pieces: [
      { text: "my email is ", changed: false },
      { text: "fern.quill@inkwell.io", changed: true },
    ],
    matched: true,
    problem: null,
  },
  get_recent_word_changes: [],
  get_last_updated: null,
  get_decision_traces: [],
  get_power_state: {
    has_battery: true,
    on_battery: false,
    battery_percent: 90,
    os_saver: false,
    tier: "full",
  },
};

export interface TauriMockOptions {
  /** Merged over `DEFAULT_COMMANDS`. */
  commands?: CommandTable;
  /** Merged over `DEFAULT_SETTINGS` for `get_app_settings`. */
  settings?: Record<string, unknown>;
  platform?: string;
  /**
   * Every default differs from the setting, so every row counts as changed
   * and shows its Reset button.
   */
  everyRowChanged?: boolean;
  /**
   * Milliseconds every command waits before answering, as the real backend
   * does. Without it every answer lands before the first paint, so a row that
   * appears only once its answer arrives never shows up as a late jump.
   */
  latencyMs?: number;
}

/** A value of the same shape that differs from `v` everywhere. */
const unlike = (v: unknown): unknown => {
  if (typeof v === "boolean") return !v;
  if (typeof v === "number") return v + 1;
  if (typeof v === "string") return `${v}~`;
  if (Array.isArray(v)) return [...v, "~"];
  if (v && typeof v === "object")
    return Object.fromEntries(
      Object.entries(v).map(([k, x]) => [k, unlike(x)]),
    );
  return "~";
};

/** Install before `page.goto`. */
export async function installTauriMock(
  page: Page,
  options: TauriMockOptions = {},
) {
  const table: CommandTable = {
    ...DEFAULT_COMMANDS,
    ...options.commands,
  };
  if (options.settings) {
    const merged = { ...DEFAULT_SETTINGS, ...options.settings };
    table.get_app_settings = merged;
    table.get_default_settings = merged;
  }
  if (options.everyRowChanged)
    table.get_default_settings = unlike(
      table.get_app_settings ?? DEFAULT_SETTINGS,
    );
  const platform = options.platform ?? "linux";
  const latencyMs = options.latencyMs ?? 0;

  await page.addInitScript(
    ({ table, platform, latencyMs }) => {
      const callbacks = new Map<number, (payload: unknown) => void>();
      const listeners = new Map<string, Map<number, number>>();
      let nextId = 1;
      const calls: { cmd: string; args: unknown }[] = [];
      const w = window as unknown as Record<string, unknown>;

      w.__TAURI_OS_PLUGIN_INTERNALS__ = {
        platform,
        os_type: platform,
        family: platform === "windows" ? "windows" : "unix",
        version: "1.0.0",
        arch: "x86_64",
        eol: platform === "windows" ? "\r\n" : "\n",
      };
      w.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
        unregisterListener: (event: string, eventId: number) => {
          listeners.get(event)?.delete(eventId);
        },
      };
      w.__TAURI_INTERNALS__ = {
        metadata: {
          currentWindow: { label: "main" },
          currentWebview: { windowLabel: "main", label: "main" },
        },
        transformCallback: (cb: (payload: unknown) => void) => {
          const id = nextId++;
          callbacks.set(id, cb);
          return id;
        },
        unregisterCallback: (id: number) => {
          callbacks.delete(id);
        },
        convertFileSrc: (path: string) => path,
        invoke: async (
          cmd: string,
          args: Record<string, unknown> | undefined,
        ) => {
          calls.push({ cmd, args });
          if (cmd === "plugin:event|listen") {
            const event = args?.event as string;
            const eventId = nextId++;
            const byEvent = listeners.get(event) ?? new Map();
            byEvent.set(eventId, args?.handler as number);
            listeners.set(event, byEvent);
            return eventId;
          }
          if (cmd === "plugin:event|unlisten") {
            listeners
              .get(args?.event as string)
              ?.delete(args?.eventId as number);
            return null;
          }
          if (latencyMs > 0)
            await new Promise((done) => setTimeout(done, latencyMs));
          return cmd in table ? table[cmd] : null;
        },
      };

      /** Deliver an event to every listener the page registered for it. */
      w.__emitTauriEvent = (event: string, payload: unknown) => {
        for (const handlerId of listeners.get(event)?.values() ?? []) {
          callbacks.get(handlerId)?.({ event, id: 0, payload });
        }
      };
      w.__tauriCalls = calls;
      w.__tauriTable = table;
      w.__tauriListenerCount = (event: string) =>
        listeners.get(event)?.size ?? 0;
    },
    { table, platform, latencyMs },
  );
}

/** Changes what a command answers from now on, in a page already loaded. */
export async function setTauriCommand(
  page: Page,
  cmd: string,
  answer: unknown,
) {
  await page.evaluate(
    ({ cmd, answer }) => {
      const w = window as unknown as { __tauriTable: Record<string, unknown> };
      w.__tauriTable[cmd] = answer;
    },
    { cmd, answer },
  );
}

/** Emit a backend event into the page (it must have been loaded already). */
export async function emitTauriEvent(
  page: Page,
  event: string,
  payload: unknown = null,
) {
  await page.evaluate(
    ([e, p]) =>
      (
        window as unknown as {
          __emitTauriEvent: (e: string, p: unknown) => void;
        }
      ).__emitTauriEvent(e as string, p),
    [event, payload] as const,
  );
}

/** Wait until the page has registered a listener for an event. */
export async function waitForListener(page: Page, event: string) {
  await page.waitForFunction(
    (e) =>
      (
        window as unknown as { __tauriListenerCount: (e: string) => number }
      ).__tauriListenerCount(e) > 0,
    event,
  );
}

/** Commands the page invoked, in order. */
export async function tauriCalls(page: Page) {
  return page.evaluate(
    () =>
      (window as unknown as { __tauriCalls: { cmd: string; args: unknown }[] })
        .__tauriCalls,
  );
}

/** Collect console errors and uncaught page errors for a test to assert on. */
export function collectErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(msg.text());
  });
  page.on("pageerror", (err) => errors.push(err.message));
  return errors;
}
