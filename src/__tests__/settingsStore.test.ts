import { beforeEach, describe, expect, mock, spyOn, test } from "bun:test";

type AnyFn = (...args: unknown[]) => unknown;

// Every command is a mock returning undefined until a test says otherwise.
const commandMocks: Record<string, ReturnType<typeof mock<AnyFn>>> = {};
const commands = new Proxy(commandMocks, {
  get(target, key: string) {
    return (target[key] ??= mock<AnyFn>(async () => undefined));
  },
});
const notify = mock((_opts: unknown) => {});
const listen = mock(async (_name: string, _cb: unknown) => () => {});

mock.module("@/bindings", () => ({ commands, events: {} }));
mock.module("@/stores/noticeStore", () => ({ notify }));
mock.module("@tauri-apps/api/event", () => ({ listen }));

const { useSettingsStore } = await import("@/stores/settingsStore");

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
  notify.mockReset();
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
    expect(cmd("updateHistoryRetention")).toHaveBeenCalledWith("last_25");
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
    expect(notify).toHaveBeenCalledWith({ title: "Busy recording" });
    expect(state().getSetting("airpods_mode")).toBe(false);
    expect(state().isUpdatingKey("airpods_mode")).toBe(false);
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
    expect(cmd("updateHistoryRetention")).toHaveBeenLastCalledWith("week_1");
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
