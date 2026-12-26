/** Drives the Try it screen: recording events become a phase, a way and a result. */
import { useEffect, useRef, useState, type RefObject } from "react";
import { events, commands } from "@/bindings";
import { isTooSlow } from "@/lib/models/catalog";
import { useShortcutCapture } from "@/hooks/useShortcutCapture";
import { useSettings } from "@/hooks/useSettings";
import type { OSType } from "@/lib/utils/keyboard";
import { useOnboardingStore } from "./onboardingStore";

type Way = "hold" | "tap";
type Phase = "idle" | "listening" | "typing";
type Outcome = "failed" | "silent" | "empty" | string;
export type TakeResult =
  | { kind: "none" }
  /** First time for this way; the other is still to do. */
  | { kind: "done"; way: Way }
  /** Both ways done. */
  | { kind: "finale" }
  /** It transcribed, but the cursor was not in the note. */
  | { kind: "nothingTyped"; focused: boolean }
  /** The microphone sent only digital silence. */
  | { kind: "silent" }
  /** Sound, but no words in it. */
  | { kind: "noWords" };

const NO_RESULT: TakeResult = { kind: "none" };
const LESSON_ORDER: Way[] = ["hold", "tap"];

const RESULT_LINGER_MS = 2000;
const NO_WORDS_LINGER_MS = 5000;
/** A tap just under the hold threshold reports "locked" a little late. */
const HOLD_SLACK_MS = 150;
/** Typing for longer than this shows "Watch the note". */
const WATCH_AFTER_MS = 400;
/** Once up, "Watch the note" stays at least this long. */
const WATCH_MIN_MS = 500;
// Match the native reliable paste deadline.
const PASTE_WAIT_MS = 8000;

type TimerName = "hold" | "result" | "watch" | "settle";

/** Named one-shot timers; arming one replaces whatever it was waiting for. */
const useTimers = () => {
  const live = useRef<Partial<Record<TimerName, number>>>({});
  const api = useRef({
    drop(name: TimerName) {
      window.clearTimeout(live.current[name]);
      delete live.current[name];
    },
    arm(name: TimerName, run: () => void, ms: number) {
      api.current.drop(name);
      live.current[name] = window.setTimeout(run, ms);
    },
    dropAll() {
      (Object.keys(live.current) as TimerName[]).forEach(api.current.drop);
    },
  });
  return api.current;
};

/** Normally done on Permissions; repeated in case that screen was skipped. */
const bringUpInput = () => {
  for (const start of [commands.initializeEnigo, commands.initializeShortcuts])
    start().catch(console.error);
};

/** Puts the caret in the note, and clears "nothing typed" when it returns. */
const useNoteFocus = (
  note: RefObject<HTMLTextAreaElement | null>,
  forgive: () => void,
) => {
  useEffect(() => {
    const el = note.current;
    el?.focus({ preventScroll: true });
    const onReturn = () => {
      if (document.activeElement === el) forgive();
    };
    el?.addEventListener("focus", onReturn);
    window.addEventListener("focus", onReturn);
    return () => {
      el?.removeEventListener("focus", onReturn);
      window.removeEventListener("focus", onReturn);
    };
  }, []);
};

export const useTryEngine = ({ os }: { os: OSType }) => {
  const { getSetting } = useSettings();
  const { preview, lessons, setLessons } = useOnboardingStore();
  const shortcut = getSetting("bindings")?.transcribe?.current_binding ?? "";
  const holdThreshold = getSetting("hold_threshold_ms") ?? 300;
  const todo = LESSON_ORDER.find((w) => !lessons[w]);

  const [take, setTakeState] = useState<Way | null>(null);
  const [phase, setPhase] = useState<Phase>("idle");
  const [keysDown, setKeysDown] = useState(false);
  const [result, setResult] = useState<TakeResult>(NO_RESULT);
  const [fives, setFives] = useState(0);
  /** The wait of the last take that was too slow for this model. */
  const [slowWait, setSlowWait] = useState<number | null>(null);
  const [waiting, setWaiting] = useState(false);

  const field = useRef<HTMLTextAreaElement>(null);
  const way = useRef<Way | null>(null);
  const locked = useRef(false);
  const watchSince = useRef<number | null>(null);
  const deferred = useRef<(() => void) | null>(null);
  const timers = useTimers();

  const setWay = (next: Way | null) => {
    way.current = next;
    setTakeState(next);
  };

  useNoteFocus(field, () =>
    setResult((r) => (r.kind === "nothingTyped" ? NO_RESULT : r)),
  );

  useEffect(() => {
    if (!preview) bringUpInput();
  }, [preview]);

  useEffect(() => {
    const stopWatching = () => {
      timers.drop("watch");
      watchSince.current = null;
      setWaiting(false);
    };
    const runDeferred = () => {
      timers.drop("settle");
      const run = deferred.current;
      deferred.current = null;
      run?.();
    };

    /** What a finished take shows, given how it went. */
    const conclude = (
      outcome: Outcome,
      thisWay: Way,
      landed: boolean,
      timing: { audio: number; wait: number },
    ) => {
      stopWatching();
      setPhase("idle");
      setWay(null);
      if (outcome === "failed") return setResult(NO_RESULT);
      if (outcome === "silent") return setResult({ kind: "silent" });
      if (outcome === "empty") {
        setResult({ kind: "noWords" });
        timers.arm(
          "result",
          () => setResult((r) => (r.kind === "noWords" ? NO_RESULT : r)),
          NO_WORDS_LINGER_MS,
        );
        return;
      }
      // Text that was copied, saved or discarded never reached the note either.
      if (!landed || outcome !== "typed") {
        setResult({ kind: "nothingTyped", focused: landed });
        // With the note in focus there is nothing to put right first, so the
        // guide goes back to asking for another try.
        if (landed)
          timers.arm(
            "result",
            () => setResult((r) => (r.kind === "nothingTyped" ? NO_RESULT : r)),
            NO_WORDS_LINGER_MS,
          );
        return;
      }

      // Read fresh: this listener outlives the render that made it.
      const before = useOnboardingStore.getState().lessons;
      const isNew = !before[thisWay];
      if (isNew) setLessons({ [thisWay]: true });
      if (isTooSlow(timing.audio, timing.wait)) setSlowWait(timing.wait);
      if (!isNew) return setResult(NO_RESULT);
      if (LESSON_ORDER.every((w) => w === thisWay || before[w]))
        return setResult({ kind: "finale" });
      setFives((n) => n + 1);
      setResult({ kind: "done", way: thisWay });
      timers.arm("result", () => setResult(NO_RESULT), RESULT_LINGER_MS);
    };

    // The chord may reach the practice note before the completion event,
    // or later. Typing in the note by hand never completes the lesson.
    const note = field.current;
    let observing = false;
    let pasted = false;
    let onDelivery: (() => void) | null = null;
    const observeInput = (event: Event) => {
      if (!observing || (event as InputEvent).inputType !== "insertFromPaste")
        return;
      pasted = true;
      onDelivery?.();
    };
    note?.addEventListener("input", observeInput);
    const resetDelivery = () => {
      observing = false;
      pasted = false;
      onDelivery = null;
      deferred.current = null;
      timers.drop("settle");
    };
    const offState = events.recordingStateEvent.listen(({ payload }) => {
      const stage = payload.phase;
      if (stage === "locked") {
        locked.current = true;
        timers.drop("hold");
        setKeysDown(false);
        setWay("tap");
        return;
      }
      if (stage === "started") {
        if (!onDelivery) runDeferred();
        resetDelivery();
        stopWatching();
        timers.drop("result");
        locked.current = false;
        setKeysDown(true);
        setPhase("listening");
        timers.arm(
          "hold",
          () => !locked.current && setWay("hold"),
          holdThreshold + HOLD_SLACK_MS,
        );
        return;
      }
      timers.drop("hold");
      setKeysDown(false);
      if (stage === "cancelled") {
        resetDelivery();
        stopWatching();
        setPhase("idle");
        setWay(null);
        setResult(NO_RESULT);
        return;
      }
      observing = true;
      setPhase("typing");
      timers.arm(
        "watch",
        () => {
          watchSince.current = performance.now();
          setWaiting(true);
        },
        WATCH_AFTER_MS,
      );
    });

    const offDone = events.transcriptionCompleteEvent.listen(({ payload }) => {
      timers.drop("watch");
      const thisWay = way.current ?? (locked.current ? "tap" : "hold");
      // Focus is read now, not when the result is shown.
      const landed =
        document.activeElement === field.current && document.hasFocus();
      const dispatched = payload.outcome === "dispatched";
      const finish = () => {
        const confirmed = dispatched && pasted;
        resetDelivery();
        conclude(
          confirmed ? "typed" : payload.outcome,
          thisWay,
          confirmed || landed,
          {
            audio: payload.audio_seconds,
            wait: payload.wait_seconds,
          },
        );
      };
      const settle = () => {
        onDelivery = null;
        timers.drop("settle");
        const visibleFor =
          watchSince.current === null
            ? Infinity
            : performance.now() - watchSince.current;
        if (visibleFor >= WATCH_MIN_MS) return finish();
        deferred.current = finish;
        timers.arm("settle", runDeferred, WATCH_MIN_MS - visibleFor);
      };
      if (dispatched && !pasted && landed && observing) {
        onDelivery = settle;
        timers.arm("settle", settle, PASTE_WAIT_MS);
      } else {
        settle();
      }
    });

    return () => {
      note?.removeEventListener("input", observeInput);
      resetDelivery();
      timers.dropAll();
      offState.then((off) => off());
      offDone.then((off) => off());
    };
  }, [setLessons, holdThreshold]);

  const refocus = () => field.current?.focus({ preventScroll: true });
  const capture = useShortcutCapture("transcribe", os, {
    onDone: refocus,
    escapeCancels: true,
    inert: preview,
  });

  return {
    capture,
    dismiss: () => setResult(NO_RESULT),
    field,
    fives,
    keysDown,
    lessons,
    phase,
    result,
    shortcut,
    slap: () => setFives((n) => n + 1),
    slowWait,
    take,
    todo,
    waiting,
  };
};
