import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { platform } from "@tauri-apps/plugin-os";
import { getCurrentWindow } from "@tauri-apps/api/window";
import * as macPermissions from "tauri-plugin-macos-permissions-api";
import { notify } from "@/stores/noticeStore";
import { commands } from "@/bindings";
import { useSettingsStore } from "@/stores/settingsStore";

type Status = "checking" | "needed" | "waiting" | "granted";
type Family = "macos" | "windows" | "other";

export interface Permissions {
  requestAccessibility: () => Promise<void>;
  requestMicrophone: () => Promise<void>;
  platform: Family;
  accessibility: Status;
  microphone: Status;
  /** Already prompted once: asking again opens the OS settings. */
  microphoneAsked: boolean;
  allGranted: boolean;
  /** The first check found something still to allow. */
  needed: boolean;
  /** The first check has answered. */
  checked: boolean;
}

const POLL_EVERY_MS = 1000;
const POLL_FAILURES_ALLOWED = 3;
// Still no answer after this long: offer the button again.
const WAITING_GIVE_UP_MS = 15_000;
const PROMPT_SETTLE_MS = 1000;

const detectFamily = (): Family => {
  const name = platform();
  if (name === "macos" || name === "windows") return name;
  return "other";
};

/** Accessibility first, then microphone, as the plugin reports them on macOS. */
const askMac = async () => {
  const [accessibility, microphone] = await Promise.all([
    macPermissions.checkAccessibilityPermission(),
    macPermissions.checkMicrophonePermission(),
  ]);
  return { accessibility, microphone };
};

const windowsMicOpen = async () => {
  const state = await commands.getWindowsMicrophonePermissionStatus();
  return !state.supported || state.overall_access !== "denied";
};

interface Snapshot {
  microphone: Status;
  accessibility: Status;
  needed: boolean;
  asked: boolean;
}

type Action =
  | { type: "seed"; microphone: Status; accessibility: Status; needed: boolean }
  | { type: "grant"; microphone?: boolean; accessibility?: boolean }
  | { type: "settleWaiting"; microphone?: boolean; accessibility?: boolean }
  | { type: "wait"; field: "microphone" | "accessibility" }
  | { type: "asked" };

const initial: Snapshot = {
  microphone: "checking",
  accessibility: "checking",
  needed: false,
  asked: false,
};

const reduce = (state: Snapshot, action: Action): Snapshot => {
  switch (action.type) {
    case "seed":
      return {
        ...state,
        microphone: action.microphone,
        accessibility: action.accessibility,
        needed: action.needed,
      };
    case "grant":
      return {
        ...state,
        microphone: action.microphone ? "granted" : state.microphone,
        accessibility: action.accessibility ? "granted" : state.accessibility,
      };
    case "settleWaiting": {
      const settle = (now: Status, answer: boolean | undefined): Status =>
        now === "waiting" && answer !== undefined
          ? answer
            ? "granted"
            : "needed"
          : now;
      return {
        ...state,
        microphone: settle(state.microphone, action.microphone),
        accessibility: settle(state.accessibility, action.accessibility),
      };
    }
    case "wait":
      return { ...state, [action.field]: "waiting" };
    case "asked":
      return { ...state, asked: true };
  }
};

/**
 * Microphone (macOS, Windows) and Accessibility (macOS): checks once, asks on
 * request, then polls until granted. Granting Accessibility brings input up
 * without a relaunch.
 */
export const usePermissions = (preview: boolean): Permissions => {
  const { t } = useTranslation();
  const refreshInputs = useSettingsStore((s) => s.refreshAudioDevices);
  const refreshOutputs = useSettingsStore((s) => s.refreshOutputDevices);
  const [family] = useState(detectFamily);
  const [state, dispatch] = useReducer(reduce, initial);
  const latest = useRef(state);
  latest.current = state;
  const timer = useRef<ReturnType<typeof setInterval> | null>(null);
  const failures = useRef(0);

  const onMac = family === "macos";
  const onWindows = family === "windows";

  const warnUser = (key: string) => notify({ title: t(key) });

  const bringUpInput = () =>
    Promise.all([commands.initializeEnigo(), commands.initializeShortcuts()])
      .then(() => undefined)
      .catch((e) =>
        console.warn("Failed to initialize after permission grant:", e),
      );

  const refreshDevices = useCallback(
    async () => void (await Promise.all([refreshInputs(), refreshOutputs()])),
    [refreshInputs, refreshOutputs],
  );

  const stopPolling = () => {
    if (timer.current !== null) clearInterval(timer.current);
    timer.current = null;
  };

  useEffect(() => {
    if (preview) {
      dispatch({
        type: "seed",
        accessibility: onMac ? "needed" : "granted",
        microphone: family === "other" ? "granted" : "needed",
        needed: family !== "other",
      });
      return;
    }
    if (family === "other") {
      dispatch({
        type: "seed",
        accessibility: "granted",
        microphone: "granted",
        needed: false,
      });
      return;
    }
    const firstLook = async () => {
      if (!onMac) {
        try {
          const open = await windowsMicOpen();
          dispatch({
            type: "seed",
            accessibility: "granted",
            microphone: open ? "granted" : "needed",
            needed: !open,
          });
          if (open) await refreshDevices();
        } catch (error) {
          console.warn(
            "Failed to check Windows microphone permissions:",
            error,
          );
          dispatch({
            type: "seed",
            accessibility: "granted",
            microphone: "granted",
            needed: false,
          });
          await refreshDevices();
        }
        return;
      }
      try {
        const answer = await askMac();
        if (answer.accessibility) await bringUpInput();
        const both = answer.accessibility && answer.microphone;
        dispatch({
          type: "seed",
          accessibility: answer.accessibility ? "granted" : "needed",
          microphone: answer.microphone ? "granted" : "needed",
          needed: !both,
        });
        if (both) await refreshDevices();
      } catch (error) {
        console.error("Failed to check macOS permissions:", error);
        warnUser("onboarding.permissions.errors.checkFailed");
        dispatch({
          type: "seed",
          accessibility: "needed",
          microphone: "needed",
          needed: true,
        });
      }
    };
    void firstLook();
    // Looks once, when the screen mounts.
  }, []);

  const pollOnce = async () => {
    try {
      if (onWindows) {
        if (await windowsMicOpen()) {
          dispatch({ type: "grant", microphone: true });
          stopPolling();
          await refreshDevices();
        }
      } else {
        const answer = await askMac();
        if (answer.accessibility && latest.current.accessibility !== "granted")
          void bringUpInput();
        dispatch({ type: "grant", ...answer });
        if (answer.accessibility && answer.microphone) {
          stopPolling();
          await refreshDevices();
        }
      }
      failures.current = 0;
    } catch (error) {
      console.error("Error checking permissions:", error);
      failures.current += 1;
      if (failures.current >= POLL_FAILURES_ALLOWED) {
        stopPolling();
        warnUser("onboarding.permissions.errors.checkFailed");
      }
    }
  };

  const startPolling = () => {
    if (timer.current === null)
      timer.current = setInterval(() => void pollOnce(), POLL_EVERY_MS);
  };

  useEffect(() => stopPolling, []);

  /** Rows stuck on "waiting" go back to asking if the OS says no (or nothing). */
  const settleWaiting = async () => {
    try {
      if (onWindows)
        dispatch({ type: "settleWaiting", microphone: await windowsMicOpen() });
      else if (onMac) dispatch({ type: "settleWaiting", ...(await askMac()) });
    } catch (error) {
      console.warn("Failed to recheck permissions:", error);
    }
  };

  const anyWaiting =
    state.microphone === "waiting" || state.accessibility === "waiting";
  useEffect(() => {
    if (preview || !anyWaiting) return;
    const unlisten = getCurrentWindow().onFocusChanged(({ payload }) => {
      if (payload) void settleWaiting();
    });
    // Counted only while Ghostwriter is frontmost; away in Settings, it keeps waiting.
    const giveUp = setTimeout(() => {
      if (document.hasFocus()) void settleWaiting();
    }, WAITING_GIVE_UP_MS);
    return () => {
      clearTimeout(giveUp);
      void unlisten.then((off) => off());
    };
  }, [preview, anyWaiting]);

  const requestAccessibility = async () => {
    if (preview) return;
    try {
      await macPermissions.requestAccessibilityPermission();
      dispatch({ type: "wait", field: "accessibility" });
      startPolling();
    } catch (error) {
      console.error("Failed to request accessibility permission:", error);
      warnUser("onboarding.permissions.errors.requestFailed");
    }
  };

  const requestMicrophone = async () => {
    if (preview) return;
    try {
      // The macOS prompt appears once; afterwards only System Settings can allow it.
      if (onWindows || state.asked)
        await commands.openMicrophonePrivacySettings();
      else {
        await macPermissions.requestMicrophonePermission();
        // A real prompt pulls focus away. Still focused shortly after means
        // no prompt came up (denied earlier), so ask again.
        setTimeout(() => {
          if (document.hasFocus()) void settleWaiting();
        }, PROMPT_SETTLE_MS);
      }
      dispatch({ type: "asked" });
      dispatch({ type: "wait", field: "microphone" });
      startPolling();
    } catch (error) {
      console.error("Failed to request microphone permission:", error);
      warnUser("onboarding.permissions.errors.requestFailed");
    }
  };

  const everyone: Record<Family, boolean> = {
    macos: state.accessibility === "granted" && state.microphone === "granted",
    windows: state.microphone === "granted",
    other: true,
  };

  return {
    platform: family,
    microphone: state.microphone,
    accessibility: state.accessibility,
    checked:
      state.microphone !== "checking" && state.accessibility !== "checking",
    needed: state.needed,
    allGranted: everyone[family],
    microphoneAsked: state.asked,
    requestMicrophone,
    requestAccessibility,
  };
};
