import { beforeEach, describe, expect, mock, spyOn, test } from "bun:test";

type AnyFn = (...args: unknown[]) => unknown;

// Every command is a mock returning undefined until a test says otherwise.
const commandMocks: Record<string, ReturnType<typeof mock<AnyFn>>> = {};
const commands = new Proxy(commandMocks, {
  get(target, key: string) {
    return (target[key] ??= mock<AnyFn>(async () => undefined));
  },
});
const listen = mock(async (_name: string, _cb: unknown) => () => {});

mock.module("@/bindings", () => ({ commands, events: {} }));
mock.module("@/i18n", () => ({ default: { t: (key: string) => key } }));
mock.module("@tauri-apps/api/event", () => ({ listen }));

const { useSettingsStore } = await import("@/stores/settingsStore");
const { changedKeys } = await import("@/components/ui/settingsReset");
const { useNoticeStore } = await import("@/stores/noticeStore");

const noticeTitles = () => useNoticeStore.getState().local.map((n) => n.title);

const baseSettings = (patch: Record<string, unknown> = {}) =>
  ({
    always_on_microphone: false,
    selected_microphone: "Default",
    clipboard_handling: "dont_modify",
    history_retention: "last_5",
    airpods_mode: false,
    bindings: {
      transcribe: { id: "transcribe", current_binding: "ctrl+space" },
    },
    ...patch,
  }) as never;

const state = () => useSettingsStore.getState();
const cmd = (name: string) =>
  commands[name as never] as ReturnType<typeof mock<AnyFn>>;

beforeEach(() => {
  for (const fn of Object.values(commandMocks)) fn.mockReset();
  for (const fn of Object.values(commandMocks))
    fn.mockImplementation(async () => undefined);
  useNoticeStore.setState({ local: [], toasts: [], panelOpen: false });
  listen.mockClear();
  spyOn(console, "error").mockImplementation(() => {});
  spyOn(console, "warn").mockImplementation(() => {});
  useSettingsStore.setState({
    settings: baseSettings(),
    defaultSettings: null,
    isLoading: true,
    isUpdating: {},
    updateChecksLocked: null,
  });
});

describe("refreshSettings", () => {
  test("stores the backend settings and fills null microphone fields", async () => {
    cmd("getAppSettings").mockImplementation(async () => ({
      status: "ok",
      data: baseSettings({
        selected_microphone: null,
        always_on_microphone: undefined,
        selected_output_device: null,
      }),
    }));
    await state().refreshSettings();
    expect(state().isLoading).toBe(false);
    expect(state().settings?.selected_microphone).toBe("Default");
    expect(state().settings?.always_on_microphone).toBe(false);
    expect(state().settings?.selected_output_device).toBe("Default");
  });

  test("an error result stops loading and keeps the old settings", async () => {
    cmd("getAppSettings").mockImplementation(async () => ({
      status: "error",
      error: "nope",
    }));
    await state().refreshSettings();
    expect(state().isLoading).toBe(false);
    expect(state().settings?.history_retention).toBe("last_5");
  });

  test("a thrown command stops loading", async () => {
    cmd("getAppSettings").mockImplementation(async () => {
      throw new Error("ipc down");
    });
    await state().refreshSettings();
    expect(state().isLoading).toBe(false);
  });
});

describe("updateSetting", () => {
  test("applies the value, calls the matching command, clears the updating flag", async () => {
    let seenWhileUpdating: boolean | undefined;
    let seenValueWhileUpdating: unknown;
    cmd("updateHistoryRetention").mockImplementation(async () => {
      seenWhileUpdating = state().isUpdatingKey("history_retention");
      seenValueWhileUpdating = state().getSetting("history_retention");
    });
    await state().updateSetting("history_retention", "last_25");
    expect(cmd("updateHistoryRetention")).toHaveBeenCalledWith("last_25", null);
    expect(seenWhileUpdating).toBe(true);
    expect(seenValueWhileUpdating).toBe("last_25");
    expect(state().getSetting("history_retention")).toBe("last_25");
    expect(state().isUpdatingKey("history_retention")).toBe(false);
  });

  test("clipboard_handling sends the raw enum string to the backend", async () => {
    await state().updateSetting("clipboard_handling", "copy_to_clipboard");
    expect(cmd("changeClipboardHandlingSetting")).toHaveBeenCalledWith(
      "copy_to_clipboard",
    );
    expect(state().getSetting("clipboard_handling")).toBe("copy_to_clipboard");
  });

  test("a rejected command rolls the value back and clears the flag", async () => {
    cmd("updateHistoryRetention").mockImplementation(async () => {
      throw new Error("write failed");
    });
    await state().updateSetting("history_retention", "last_500");
    expect(state().getSetting("history_retention")).toBe("last_5");
    expect(state().isUpdatingKey("history_retention")).toBe(false);
  });

  test("an error result from airpods_mode notifies and rolls back", async () => {
    cmd("changeAirpodsModeSetting").mockImplementation(async () => ({
      status: "error",
      error: "Busy recording",
    }));
    await state().updateSetting("airpods_mode", true);
    expect(noticeTitles()).toEqual(["Busy recording"]);
    expect(state().getSetting("airpods_mode")).toBe(false);
    expect(state().isUpdatingKey("airpods_mode")).toBe(false);
  });

  test("a microphone that couldn't be opened shows the one in use, without a second notice", async () => {
    cmd("setSelectedMicrophone").mockImplementation(async () => ({
      status: "ok",
      data: false,
    }));
    cmd("getAppSettings").mockImplementation(async () => ({
      status: "ok",
      data: baseSettings({ selected_microphone: null }),
    }));
    useSettingsStore.setState({
      settings: baseSettings({ selected_microphone: "Desk" }),
    });
    expect(await state().updateSetting("selected_microphone", "Webcam")).toBe(
      false,
    );
    expect(noticeTitles()).toEqual([]);
    expect(state().getSetting("selected_microphone")).toBe("Default");
  });

  test("Restore Defaults puts the closed-lid microphone back to the default", async () => {
    useSettingsStore.setState({
      settings: baseSettings({ clamshell_microphone: "Dock" }),
      defaultSettings: baseSettings({ clamshell_microphone: null }),
    });
    await state().resetSetting("clamshell_microphone");
    expect(cmd("setClamshellMicrophone").mock.calls).toEqual([["default"]]);
  });

  test("updating one key leaves the others alone", async () => {
    await state().updateSetting("history_retention", "last_100");
    expect(state().getSetting("clipboard_handling")).toBe("dont_modify");
  });
});

describe("resetSetting", () => {
  test("writes the default value through updateSetting", async () => {
    useSettingsStore.setState({
      defaultSettings: baseSettings({ history_retention: "week_1" }),
    });
    await state().updateSetting("history_retention", "month_1");
    await state().resetSetting("history_retention");
    expect(state().getSetting("history_retention")).toBe("week_1");
    expect(cmd("updateHistoryRetention")).toHaveBeenLastCalledWith(
      "week_1",
      null,
    );
  });

  test("does nothing before defaults have loaded", async () => {
    await state().resetSetting("history_retention");
    expect(cmd("updateHistoryRetention")).not.toHaveBeenCalled();
    expect(state().getSetting("history_retention")).toBe("last_5");
  });
});

describe("updateBinding", () => {
  const binding = () => state().settings?.bindings?.transcribe?.current_binding;

  test("keeps the new binding when the backend accepts it", async () => {
    cmd("changeBinding").mockImplementation(async () => ({
      status: "ok",
      data: { success: true },
    }));
    await state().updateBinding("transcribe", "alt+space");
    expect(cmd("changeBinding")).toHaveBeenCalledWith(
      "transcribe",
      "alt+space",
    );
    expect(binding()).toBe("alt+space");
    expect(state().isUpdatingKey("binding_transcribe")).toBe(false);
  });

  test("rolls back and rethrows when the backend rejects it", async () => {
    cmd("changeBinding").mockImplementation(async () => ({
      status: "ok",
      data: { success: false, error: "in use" },
    }));
    await expect(
      state().updateBinding("transcribe", "alt+space"),
    ).rejects.toThrow("in use");
    expect(binding()).toBe("ctrl+space");
    expect(state().isUpdatingKey("binding_transcribe")).toBe(false);
  });

  test("rolls back on an error result", async () => {
    cmd("changeBinding").mockImplementation(async () => ({
      status: "error",
      error: "ipc",
    }));
    await expect(
      state().updateBinding("transcribe", "alt+space"),
    ).rejects.toThrow("ipc");
    expect(binding()).toBe("ctrl+space");
  });
});

describe("loading helpers", () => {
  test("loadUpdateChecksLocked stores the backend answer", async () => {
    cmd("isUpdateChecksLocked").mockImplementation(async () => true);
    await state().loadUpdateChecksLocked();
    expect(state().updateChecksLocked).toBe(true);
  });

  test("loadUpdateChecksLocked fails open when the command throws", async () => {
    cmd("isUpdateChecksLocked").mockImplementation(async () => {
      throw new Error("x");
    });
    await state().loadUpdateChecksLocked();
    expect(state().updateChecksLocked).toBe(false);
  });

  test("loadDefaultSettings keeps defaults on ok and ignores errors", async () => {
    cmd("getDefaultSettings").mockImplementation(async () => ({
      status: "ok",
      data: baseSettings({ history_retention: "day_1" }),
    }));
    await state().loadDefaultSettings();
    expect(state().defaultSettings?.history_retention).toBe("day_1");
    cmd("getDefaultSettings").mockImplementation(async () => ({
      status: "error",
      error: "x",
    }));
    await state().loadDefaultSettings();
    expect(state().defaultSettings?.history_retention).toBe("day_1");
  });

  test("settings and defaults name the system's own devices the same", async () => {
    const answer = async () => ({
      status: "ok",
      data: baseSettings({
        selected_microphone: null,
        clamshell_microphone: null,
        selected_output_device: null,
      }),
    });
    cmd("getAppSettings").mockImplementation(answer);
    cmd("getDefaultSettings").mockImplementation(answer);
    await state().refreshSettings();
    await state().loadDefaultSettings();
    expect(
      changedKeys(state().settings, state().defaultSettings, [
        "selected_microphone",
        "clamshell_microphone",
        "selected_output_device",
      ]),
    ).toEqual([]);
  });

  test("refreshAudioDevices puts Default first and drops duplicates", async () => {
    cmd("getAvailableMicrophones").mockImplementation(async () => ({
      status: "ok",
      data: [
        { index: "0", name: "default", is_default: true },
        { index: "1", name: "USB Mic", is_default: false },
      ],
    }));
    await state().refreshAudioDevices();
    expect(state().audioDevices.map((d) => d.name)).toEqual([
      "Default",
      "USB Mic",
    ]);
  });

  test("refreshAudioDevices falls back to Default alone on error", async () => {
    cmd("getAvailableMicrophones").mockImplementation(async () => ({
      status: "error",
      error: "x",
    }));
    await state().refreshAudioDevices();
    expect(state().audioDevices.map((d) => d.name)).toEqual(["Default"]);
  });

  test("initialize loads everything and subscribes to backend changes", async () => {
    cmd("getAppSettings").mockImplementation(async () => ({
      status: "ok",
      data: baseSettings(),
    }));
    cmd("getDefaultSettings").mockImplementation(async () => ({
      status: "ok",
      data: baseSettings(),
    }));
    cmd("isUpdateChecksLocked").mockImplementation(async () => false);
    await state().initialize();
    expect(state().isLoading).toBe(false);
    expect(state().defaultSettings).not.toBeNull();
    const names = listen.mock.calls.map((c) => c[0]);
    expect(names).toContain("model-state-changed");
    expect(names).toContain("settings-changed");
  });
});

/** A command answer the test settles when it chooses. */
const held = () => {
  let resolve!: (value: unknown) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<unknown>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
};

const holdCalls = (name: string) => {
  const calls: ReturnType<typeof held>[] = [];
  cmd(name).mockImplementation(() => {
    calls.push(held());
    return calls[calls.length - 1].promise;
  });
  return calls;
};

const ok = { status: "ok", data: null };
const failed = { status: "error", error: "refused" };

describe("updateSetting failures", () => {
  test("an error result rolls back, notifies once and resolves false", async () => {
    cmd("changeCleanupPowerSetting").mockImplementation(async () => failed);
    useSettingsStore.setState({
      settings: baseSettings({ cleanup_power: "low" }),
    });
    expect(await state().updateSetting("cleanup_power", "high" as never)).toBe(
      false,
    );
    expect(state().getSetting("cleanup_power") as string).toBe("low");
    expect(noticeTitles()).toEqual(["errors.settingNotSaved"]);
  });

  test("an error result from a plain updater is a failure too", async () => {
    cmd("changeAutoSubmitKeySetting").mockImplementation(async () => failed);
    expect(await state().updateSetting("auto_submit_key", "cmd_enter")).toBe(
      false,
    );
  });

  test("resolves true when saved", async () => {
    cmd("changeAutoSubmitSetting").mockImplementation(async () => ok);
    expect(await state().updateSetting("auto_submit", true)).toBe(true);
    expect(noticeTitles()).toEqual([]);
  });

  test("a failure restores only its own key", async () => {
    const channel = holdCalls("setSelectedChannel");
    useSettingsStore.setState({
      settings: baseSettings({
        selected_channel: 1,
        audio_feedback: false,
      }),
    });
    const first = state().updateSetting("selected_channel", 2);
    await state().updateSetting("audio_feedback", true);
    channel[0].resolve(failed);
    await first;
    expect(state().getSetting("selected_channel")).toBe(1);
    expect(state().getSetting("audio_feedback")).toBe(true);
  });

  test("an older failure leaves the newer value and its busy state", async () => {
    const calls = holdCalls("changeThemeSetting");
    useSettingsStore.setState({ settings: baseSettings({ theme: "system" }) });
    const first = state().updateSetting("theme", "light" as never);
    const second = state().updateSetting("theme", "dark" as never);
    calls[0].reject(new Error("bridge down"));
    expect(await first).toBe(false);
    expect(state().getSetting("theme") as string).toBe("dark");
    expect(state().isUpdatingKey("theme")).toBe(true);
    calls[1].resolve(ok);
    expect(await second).toBe(true);
    expect(state().getSetting("theme") as string).toBe("dark");
    expect(state().isUpdatingKey("theme")).toBe(false);
  });

  test("answers out of order: the newest request keeps its value", async () => {
    const calls = holdCalls("changeThemeSetting");
    useSettingsStore.setState({ settings: baseSettings({ theme: "system" }) });
    const first = state().updateSetting("theme", "light" as never);
    const second = state().updateSetting("theme", "dark" as never);
    calls[1].resolve(ok);
    await second;
    expect(state().isUpdatingKey("theme")).toBe(true);
    calls[0].resolve(failed);
    await first;
    expect(state().getSetting("theme") as string).toBe("dark");
    expect(state().isUpdatingKey("theme")).toBe(false);
  });

  test("a newer failure falls back to what an older write then saved", async () => {
    const calls = holdCalls("changeThemeSetting");
    useSettingsStore.setState({ settings: baseSettings({ theme: "system" }) });
    const first = state().updateSetting("theme", "light" as never);
    const second = state().updateSetting("theme", "dark" as never);
    calls[1].resolve(failed);
    await second;
    expect(state().getSetting("theme") as string).toBe("system");
    calls[0].resolve(ok);
    await first;
    expect(state().getSetting("theme") as string).toBe("light");
  });

  test("two failures restore the last accepted value", async () => {
    const calls = holdCalls("changeThemeSetting");
    useSettingsStore.setState({ settings: baseSettings({ theme: "system" }) });
    const first = state().updateSetting("theme", "light" as never);
    const second = state().updateSetting("theme", "dark" as never);
    calls[0].resolve(failed);
    calls[1].resolve(failed);
    await Promise.all([first, second]);
    expect(state().getSetting("theme") as string).toBe("system");
  });
});

describe("retention updates", () => {
  const cleanup = (count: number) => ({
    status: "ok",
    data: { removed_entries: 1, removed_recordings: 1, failed: count },
  });
  const backendHolds = (value: string) =>
    cmd("getAppSettings").mockImplementation(async () => ({
      status: "ok",
      data: baseSettings({ recording_retention: value }),
    }));
  const update = () =>
    state().updateSetting("recording_retention", "off" as never);
  const shown = () => state().getSetting("recording_retention") as string;

  beforeEach(() => {
    useSettingsStore.setState({
      settings: baseSettings({ recording_retention: "last_5" }),
    });
  });

  test("a clean run says nothing", async () => {
    cmd("updateRecordingRetention").mockImplementation(async () => cleanup(0));
    expect(await update()).toBe(true);
    expect(noticeTitles()).toEqual([]);
  });

  test("recordings left behind keep the setting and say so", async () => {
    cmd("updateRecordingRetention").mockImplementation(async () => cleanup(2));
    expect(await update()).toBe(true);
    expect(shown()).toBe("off");
    expect(noticeTitles()).toEqual(["settings.history.cleanupIncomplete"]);
  });

  test("an error after the backend saved shows the saved value", async () => {
    cmd("updateRecordingRetention").mockImplementation(async () => failed);
    backendHolds("off");
    expect(await update()).toBe(true);
    expect(shown()).toBe("off");
    expect(noticeTitles()).toEqual(["settings.history.cleanupIncomplete"]);
  });

  test("an error before saving shows what the backend holds", async () => {
    cmd("updateRecordingRetention").mockImplementation(async () => failed);
    backendHolds("week_1");
    expect(await update()).toBe(false);
    expect(shown()).toBe("week_1");
    expect(noticeTitles()).toEqual(["errors.settingNotSaved"]);
  });
});

describe("restoring Open at Login", () => {
  test("goes through the one autostart command", async () => {
    const { restoreKeys } = await import("@/components/ui/settingsReset");
    useSettingsStore.setState({
      settings: baseSettings({ autostart_enabled: true, start_hidden: true }),
      defaultSettings: baseSettings({
        autostart_enabled: false,
        start_hidden: false,
      }),
    });
    cmd("changeAutostartSetting").mockImplementation(async () => {
      throw new Error("refused");
    });
    await restoreKeys(["autostart_enabled", "start_hidden"]);
    expect(cmd("changeAutostartSetting")).toHaveBeenCalledTimes(1);
    expect(cmd("changeStartHiddenSetting")).not.toHaveBeenCalled();
    expect(state().getSetting("start_hidden")).toBe(true);
  });
});
