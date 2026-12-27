import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import i18n from "@/i18n";
import { notify } from "@/stores/noticeStore";
import { commands } from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import {
  DOUBLE_TAP_PREFIX,
  getKeyName,
  MODIFIERS,
  normalizeKey,
  type OSType,
} from "@/lib/utils/keyboard";

/** How long after a first press a second one makes a double tap. */
const DOUBLE_TAP_MS = 400;

interface NativeKeysEvent {
  modifiers: string[];
  key: string | null;
  is_key_down: boolean;
  hotkey_string: string;
}

/** Says why a shortcut could not be set or reset. */
export const notifyBindingError = (error: unknown) => {
  // The backend names the shortcut that already has these keys.
  const inUse = String(error).match(/in-use:(\w+)/)?.[1];
  notify({
    title: inUse
      ? i18n.t("settings.general.shortcut.errors.inUse", {
          name: i18n.t(`settings.general.shortcut.bindings.${inUse}.name`),
        })
      : i18n.t("settings.general.shortcut.errors.set", {
          error: String(error),
        }),
  });
};

/**
 * Records a new binding via native-keys events, or this window's key events
 * with all bindings suspended. `inert` records without saving;
 * `escapeCancels` makes Escape exit instead of recording; `doubleTap` waits
 * a moment after the keys come up, and the same keys again make a double tap.
 */
export const useShortcutCapture = (
  bindingId: string,
  osType: OSType,
  {
    onDone,
    inert = false,
    escapeCancels = false,
    doubleTap = false,
  }: {
    onDone?: () => void;
    inert?: boolean;
    escapeCancels?: boolean;
    doubleTap?: boolean;
  } = {},
) => {
  const { t } = useTranslation();
  const { getSetting, updateBinding } = useSettings();
  const ghostwriterKeys =
    !inert && getSetting("keyboard_implementation") === "native_keys";
  const [capturing, setCapturing] = useState(false);
  const [partial, setPartial] = useState("");
  const onDoneRef = useRef(onDone);
  onDoneRef.current = onDone;

  // What the capture holds in the backend, released on end or unmount.
  const held = useRef<"ghostwriterKeys" | "bindings" | null>(null);
  const release = useCallback(async () => {
    const was = held.current;
    held.current = null;
    if (was === "ghostwriterKeys")
      await commands.stopNativeKeysRecording().catch(console.error);
    else if (was === "bindings")
      await commands.resumeAllBindings().catch(console.error);
  }, []);
  useEffect(
    () => () => {
      release();
    },
    [release],
  );

  // The first press of a possible double tap, until a second or the wait ends.
  const firstTap = useRef<{ binding: string; timer: number } | null>(null);
  const dropFirstTap = useCallback(() => {
    if (firstTap.current) window.clearTimeout(firstTap.current.timer);
    firstTap.current = null;
  }, []);

  const finish = useCallback(async () => {
    dropFirstTap();
    setCapturing(false);
    setPartial("");
    await release();
    onDoneRef.current?.();
  }, [dropFirstTap, release]);

  const commit = useCallback(
    async (binding: string) => {
      try {
        if (!inert) await updateBinding(bindingId, binding);
      } catch (error) {
        console.error("Failed to change binding:", error);
        notifyBindingError(error);
      }
      await finish();
    },
    [bindingId, finish, inert, updateBinding],
  );

  /**
   * Keys pressed and let go. Returns whether capture is over; while a double
   * tap can still follow it isn't, and the listener starts the keys afresh.
   */
  const settle = useCallback(
    (binding: string) => {
      if (!doubleTap) {
        commit(binding);
        return true;
      }
      const first = firstTap.current;
      if (first) {
        dropFirstTap();
        commit(
          first.binding === binding ? DOUBLE_TAP_PREFIX + binding : binding,
        );
        return true;
      }
      firstTap.current = {
        binding,
        timer: window.setTimeout(() => {
          firstTap.current = null;
          commit(binding);
        }, DOUBLE_TAP_MS),
      };
      return false;
    },
    [commit, doubleTap, dropFirstTap],
  );

  /** Resolves to whether capture began. */
  const start = useCallback(async () => {
    if (held.current) return false;
    if (ghostwriterKeys) {
      // Refused while macOS Secure Input is on (no key events would arrive);
      // the backend also shows the warning banner the notice points at.
      const result = await commands
        .startNativeKeysRecording(bindingId)
        .catch((error) => ({ status: "error" as const, error: String(error) }));
      if (result.status === "error") {
        if (String(result.error).includes("secure-input-active")) {
          notify({ title: t("secureInput.recorderBlocked") });
        } else {
          notify({
            title: t("settings.general.shortcut.errors.set", {
              error: result.error,
            }),
          });
        }
        return false;
      }
      held.current = "ghostwriterKeys";
    } else if (!inert) {
      await commands.suspendAllBindings().catch(console.error);
      held.current = "bindings";
    }
    setPartial("");
    setCapturing(true);
    return true;
  }, [bindingId, ghostwriterKeys, inert, t]);

  const cancel = useCallback(() => {
    if (capturing) finish();
  }, [capturing, finish]);

  useEffect(() => dropFirstTap, [dropFirstTap]);

  useEffect(() => {
    if (!capturing || !escapeCancels) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      finish();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [capturing, escapeCancels, finish]);

  // native-keys: the backend reports keys while recording.
  useEffect(() => {
    if (!capturing || !ghostwriterKeys) return;
    let keyed = "";
    let modifierOnly = "";
    let stopped = false;
    const pending = listen<NativeKeysEvent>("native-keys-event", (event) => {
      if (stopped) return;
      const { hotkey_string, is_key_down, key, modifiers } = event.payload;
      if (is_key_down && hotkey_string) {
        if (key) keyed = hotkey_string;
        else modifierOnly = hotkey_string;
        setPartial(hotkey_string);
      } else if (!is_key_down && key) {
        // Commit the keyed combo, never bare modifiers (that overwrote bindings).
        const binding = keyed || hotkey_string;
        if (binding) {
          stopped = settle(binding);
          keyed = modifierOnly = "";
        }
      } else if (!is_key_down && !key && !modifiers.length && !keyed) {
        if (modifierOnly) {
          stopped = settle(modifierOnly);
          modifierOnly = "";
        }
      }
    });
    return () => {
      stopped = true;
      pending.then((unlisten) => unlisten());
    };
  }, [capturing, ghostwriterKeys, settle]);

  // Tauri shortcuts: this window's own key events.
  useEffect(() => {
    if (!capturing || ghostwriterKeys) return;
    const pressed = new Set<string>();
    const recorded: string[] = [];
    const onDown = (e: KeyboardEvent) => {
      if (escapeCancels && e.key === "Escape") return;
      e.preventDefault();
      const key = normalizeKey(getKeyName(e, osType));
      pressed.add(key);
      if (!recorded.includes(key)) recorded.push(key);
      setPartial(recorded.join("+"));
    };
    const onUp = (e: KeyboardEvent) => {
      e.preventDefault();
      pressed.delete(normalizeKey(getKeyName(e, osType)));
      if (pressed.size || !recorded.length) return;
      const sorted = [...recorded].sort(
        (a, b) => +!MODIFIERS.includes(a) - +!MODIFIERS.includes(b),
      );
      if (!settle(sorted.join("+"))) recorded.length = 0;
    };
    window.addEventListener("keydown", onDown);
    window.addEventListener("keyup", onUp);
    return () => {
      window.removeEventListener("keydown", onDown);
      window.removeEventListener("keyup", onUp);
    };
  }, [capturing, ghostwriterKeys, settle, escapeCancels, osType]);

  return { capturing, partial, start, cancel };
};
