import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { platform } from "@tauri-apps/plugin-os";
import React, {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";
import "./RecordingOverlay.css";
import { commands, events } from "@/bindings";
import type {
  Notice,
  StreamPhase,
  StreamPhaseEvent,
  StreamTextEvent,
  StreamWorkKind,
} from "@/bindings";
import { overlayLook, type OverlayLook } from "./overlayLook";
import { GHOST, WAVE } from "@/components/icons/GhostIcon";
import { NoticeBadgeIcon } from "@/components/icons/NoticeBadgeIcon";
import i18n, { syncLanguageFromSettings } from "@/i18n";
import { noticeDetail, noticeDisplay, noticeTitleText } from "@/lib/notices";
import type { ModelStateEvent } from "@/lib/types/events";
import { getLanguageDirection } from "@/lib/utils/rtl";
import { editShortcut } from "@/lib/utils/editShortcuts";
import {
  type CaretSpot,
  arrowMove,
  moveCaret,
  placeCaret,
  focusInPlace,
  showCaret,
  hasSign,
  joinPreview,
  marksFor,
  marksLeft,
  meetUnspaced,
  newSpeech,
  settleNumber,
  withoutGuess,
  offsetInText,
} from "./overlayEdit";
import {
  FLUSH_MS,
  QUIET_SETTLE_MS,
  WordPacer,
  domHost,
  firstWordDue,
  firstWordWait,
  swapFadeWait,
  makeRealClock,
  wordsOf,
} from "./wordPacer";

type OverlayState =
  | "recording"
  | "streaming"
  | "transcribing"
  | "processing"
  | "cancelling"
  | "notice"
  | "live_notice";

const prefersReducedMotion = () =>
  window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Seconds for the live text to ease most of the way to the newest line. */
const SCROLL_TAU_S = 0.14;

/** How far a text is scrolled, and how far it could be. */
interface ScrollSpot {
  top: number;
  max: number;
}

const scrollSpot = (el: HTMLElement): ScrollSpot => ({
  top: el.scrollTop,
  max: el.scrollHeight - el.clientHeight,
});

/**
 * Moves `el` toward its bottom by one frame of `dt` seconds. Returns true
 * while it has not arrived. `last` remembers where it left the scroll, so the
 * scroll handler can tell this from the user scrolling.
 */
function followBottom(
  el: HTMLElement,
  dt: number,
  last: { current: ScrollSpot },
): boolean {
  const target = el.scrollHeight - el.clientHeight;
  const gap = target - el.scrollTop;
  if (prefersReducedMotion() || Math.abs(gap) < 1) {
    el.scrollTop = el.scrollHeight;
    last.current = scrollSpot(el);
    return false;
  }
  if (dt > 0) {
    const step = gap * (1 - Math.exp(-dt / SCROLL_TAU_S));
    // A step under a pixel would round away and never arrive.
    el.scrollTop +=
      Math.sign(gap) * Math.min(Math.abs(gap), Math.max(1, Math.abs(step)));
    last.current = scrollSpot(el);
  }
  return true;
}

const isNoticeState = (state: OverlayState) =>
  state === "notice" || state === "live_notice";

// Number of reactive bars in the waveform (the simple, smoothed style shared by
// every overlay form). Mic levels arrive as 16 FFT buckets; we take the first N.
const WAVE_BARS = 9;

// Only call out a model load in the Live preview once it has run this long.
// Warm loads finish in well under this (~0.2s on Apple Silicon, ~1.5s on a
// Windows CPU backend), so the common case never flashes a loading notice while
// the user is speaking; cold loads can take 40s+.
const SLOW_MODEL_LOAD_MS = 2000;

// Matches the delay in `hide_recording_overlay`, so a notice can fade out.
const OVERLAY_FADE_MS = 300;

// 8px padding on each side, the 24px icon and cancel columns, and two 8px gaps.
const NOTICE_PILL_CHROME = 80;
// The same, and the dimmed dots with their gap to the label.
const WORK_PILL_CHROME = NOTICE_PILL_CHROME + 29;
// The Live panel's control row is inset 14px a side instead of 8px.
const LIVE_ROW_EXTRA = 12;

// The one-line Live panel's text inset: 14px on each side (.scard.short .ov).
const LIVE_TEXT_INSET = 28;

/** The width `el` is laid out at, rounded up. The panel is scaled while it pops
 * in, and a bounding box would be that much too narrow. */
const layoutWidth = (el: Element) =>
  Math.ceil(parseFloat(getComputedStyle(el).width) || 0);

// Debug evidence for "the overlay vanished" reports, written to the app log
// through tauri-plugin-log's own command (the JS package isn't a dependency).
const LOG_LEVEL_DEBUG = 2;
const MIC_GAP_LOG_MS = 700;
// Bars never shrink below this, so the waveform stays visible when levels stop.
const BAR_MIN_PX = 4;
const logDebug = (message: string) => {
  invoke("plugin:log|log", {
    level: LOG_LEVEL_DEBUG,
    message: `overlay ui: ${message}`,
  }).catch(() => {});
};

// Frames that came late enough for the timer to run the live text instead,
// logged at most once per this long.
const LATE_FRAME_LOG_MS = 2000;
/** Longest a show waits for the settings that style the bar. */
const SETTINGS_WAIT_MS = 300;
let lateFrames = 0;
let lateLoggedAt = 0;
const pacerClock = makeRealClock(() => {
  lateFrames++;
  const now = performance.now();
  if (now - lateLoggedAt < LATE_FRAME_LOG_MS) return;
  lateLoggedAt = now;
  logDebug(`live text: ${lateFrames} frames late, timer ran them`);
  lateFrames = 0;
});

const CancelGlyph = (
  <svg viewBox="0 0 24 24" aria-hidden="true">
    <path
      d="M6 6l12 12M18 6L6 18"
      fill="none"
      stroke="currentColor"
      strokeWidth="3"
      strokeLinecap="round"
    />
  </svg>
);

const NO_TEXT: StreamTextEvent = { session: 0, committed: "", tentative: "" };

const RecordingOverlay: React.FC = () => {
  const { t } = useTranslation();
  const [isVisible, setIsVisible] = useState(false);
  const [state, setState] = useState<OverlayState>("recording");
  // `Stream::play()` returning does not mean hardware callbacks are flowing.
  // Stay visually in an arming state until the backend processes the first
  // actual microphone sample chunk.
  const [captureReady, setCaptureReady] = useState(false);
  // Recording starts while the model loads in the background. Say so, otherwise
  // a cold start looks like an empty Live preview that ignores speech, then a
  // hung "Transcribing..." spinner. Once recording stops, any in-flight load is
  // the wait, so the working label reflects it immediately; the Live notice
  // waits for the load to be slow so fast loads don't flash it mid-speech.
  const [modelLoading, setModelLoading] = useState(false);
  const [modelLoadSlow, setModelLoadSlow] = useState(false);
  const modelLoadTimerRef = useRef<ReturnType<typeof setTimeout>>();
  // Latched per Live session: once the loading notice has opened the panel, keep
  // it open after the load so it doesn't collapse and reopen when text arrives.
  const [loadNoticeShown, setLoadNoticeShown] = useState(false);
  const [levels, setLevels] = useState<number[]>(Array(WAVE_BARS).fill(0));
  const [streamText, setStreamText] = useState<StreamTextEvent>(NO_TEXT);
  // Clicking the live text edits it (macOS only: the other platforms' overlay
  // would take focus from the app being typed into). `editBase` is the text
  // shown at the click; once set, the span below holds the user's version and
  // later previews only add their new words after it.
  const canEdit = useMemo(() => platform() === "macos", []);
  const [editBase, setEditBase] = useState<string | null>(null);
  const editRef = useRef<HTMLSpanElement>(null);
  const editCaretRef = useRef<CaretSpot>(0);
  const editSessionRef = useRef<Promise<number>>();
  // What the editable span is filled with when an edit starts or grows: the
  // base on a first click, the user's text plus the newer words on a later one.
  // Null when it stands there already and the browser places the caret.
  const editFillRef = useRef<string | null>("");
  const tailRef = useRef<HTMLSpanElement>(null);
  // An arrow key that opened or grew the edit: applied once the caret is placed.
  const pendingArrowRef = useRef<string | null>(null);
  // Set each render to the live branch's handler, so the listeners below
  // (registered once) always see the current edit state.
  const arrowIntoEditRef = useRef<((key: string) => void) | null>(null);
  const lastTailRef = useRef("");
  // Whether the caret is in the edit; otherwise the end-of-line caret shows.
  const [editFocused, setEditFocused] = useState(false);
  // The text of the edit as it reads now: what already ends it, a space or a
  // mark, isn't drawn again before the new words.
  const [editText, setEditText] = useState("");
  const [phase, setPhase] = useState<StreamPhase>("listening");
  const [workKind, setWorkKind] = useState<StreamWorkKind>("transcribing");
  // Bumped on each new streaming session so the Live card remounts fresh (replays
  // the pop-in, and never animates in from the previous panel's open size).
  const [session, setSession] = useState(0);
  // Overlay placement (top vs bottom of the screen): which edge the card is
  // anchored to and grows away from.
  const [position, setPosition] = useState<"top" | "bottom">("bottom");
  // Hanging from the notch: only when the setting is on and a screen has one.
  const [notch, setNotch] = useState(false);
  // The chosen Ghost Bar color and opacity; null until settings are read, which
  // leaves the stylesheet's default dark card.
  const [look, setLook] = useState<OverlayLook | null>(null);
  // True once live text wraps onto a second line: the panel then puts the ghost
  // and cancel beside the text and the waveform alone underneath.
  const [multiline, setMultiline] = useState(false);
  // The one-line Live text's natural width, which the panel grows to.
  const [liveTextWidth, setLiveTextWidth] = useState(0);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [pillTextWidth, setPillTextWidth] = useState<number>();
  const pillProbeRef = useRef<HTMLSpanElement>(null);
  const fadeTimerRef = useRef<ReturnType<typeof setTimeout>>();
  /** Settles the last word once the previews go quiet (a pause). */
  const quietTimerRef = useRef<ReturnType<typeof setTimeout>>();
  const stopQuietTimer = useCallback(() => {
    clearTimeout(quietTimerRef.current);
    quietTimerRef.current = undefined;
  }, []);
  // When the last mic-level arrived, to spot a stalled feed while recording.
  const lastLevelAtRef = useRef(0);

  const smoothedLevelsRef = useRef<number[]>(Array(16).fill(0));
  // Live-text scroll-back: the text region "sticks" to the newest line while the
  // user is at the bottom; if they scroll up to read history, auto-follow pauses
  // until they scroll back down.
  const capRef = useRef<HTMLDivElement>(null);
  const pinnedRef = useRef(true);
  // Where the text was last scrolled to, to tell the user's scrolling apart.
  const lastScrollRef = useRef<ScrollSpot>({ top: 0, max: 0 });
  const direction = getLanguageDirection(i18n.language);
  // The notch placement stays solid black with light text, so it takes none of
  // the chosen look.
  const lookActive = look !== null && !notch;
  const lookClass = lookActive && look.light ? " ov-light" : "";
  const lookStyle = lookActive
    ? ({
        "--ov-bg": look.background,
        "--ov-solid": look.solid,
      } as React.CSSProperties)
    : undefined;
  // The live words appear one at a time (see wordPacer.ts). The pacer draws
  // straight into the `.paced` span, so a revealed word costs no re-render;
  // the scroll follows it while pinned.
  const pacerRef = useRef<WordPacer>();
  if (!pacerRef.current) {
    pacerRef.current = new WordPacer(
      pacerClock,
      (dt) => {
        const el = capRef.current;
        if (!el || !pinnedRef.current) return false;
        return followBottom(el, dt, lastScrollRef);
      },
      prefersReducedMotion,
    );
  }
  const pacer = pacerRef.current;
  const phaseRef = useRef<StreamPhase>("listening");
  // The dictation whose live words the open panel can show, 0 when none, and
  // the last one reported. The backend relies on words that were really seen.
  const showableRef = useRef(0);
  const reportedRef = useRef(0);
  const reportShown = useCallback((visible: boolean) => {
    const shown = showableRef.current;
    if (!visible || !shown || shown === reportedRef.current || document.hidden)
      return;
    reportedRef.current = shown;
    void commands.liveWordsShown(shown);
  }, []);
  // Reports once a whole word is on screen, not at its first letter.
  const shownTimerRef = useRef<ReturnType<typeof setTimeout>>();
  // The word that is first now, since when, and when its fade is due to end.
  const firstWordRef = useRef({ word: "", since: 0, due: 0 });
  const forgetFirstWord = useCallback(() => {
    clearTimeout(shownTimerRef.current);
    shownTimerRef.current = undefined;
    firstWordRef.current = { word: "", since: 0, due: 0 };
  }, []);
  const reportWhenShown = useCallback(() => {
    const session = showableRef.current;
    const word = pacer.visible[0] ?? "";
    // A first word that changed or went away is no longer the one waited for.
    if (firstWordRef.current.word !== word) {
      forgetFirstWord();
      firstWordRef.current = { word, since: performance.now(), due: 0 };
    }
    const revealWait = () =>
      firstWordWait(
        pacer.visible,
        pacer.head,
        pacer.length,
        prefersReducedMotion(),
      );
    const reveal = revealWait();
    const first = firstWordRef.current;
    const now = performance.now();
    first.due = firstWordDue(first.due, now, reveal);
    if (!session || reveal === null) return;
    // A word put in first place behind the reveal still fades in on its own.
    const wait = Math.max(
      reveal,
      first.due - now,
      swapFadeWait(now - first.since, prefersReducedMotion()),
    );
    if (wait <= 0) return reportShown(true);
    shownTimerRef.current ??= setTimeout(() => {
      shownTimerRef.current = undefined;
      if (
        showableRef.current === session &&
        pacer.visible[0] === word &&
        revealWait() !== null
      )
        reportShown(true);
    }, wait);
  }, [pacer, reportShown, forgetFirstWord]);
  const attachPaced = useCallback(
    (el: HTMLSpanElement | null) => {
      if (!el) return pacer.attach(null);
      const host = domHost(el, prefersReducedMotion);
      pacer.attach({
        ...host,
        set: (words) => {
          host.set(words);
          reportShown(words.length > 0);
        },
        reveal: (head, edge) => {
          host.reveal(head, edge);
          reportWhenShown();
        },
      });
    },
    [pacer, reportShown, reportWhenShown],
  );

  useEffect(() => {
    let cancelled = false;
    const unlisteners: Array<() => void> = [];
    // Registration is async. Once every listener is in, they are handed over as
    // one; if cleanup already ran (a remount, StrictMode in dev), they are
    // undone at once, so a second set never stays registered.
    const track = (unlisten: () => void) => {
      if (cancelled) unlisten();
      else unlisteners.push(unlisten);
    };
    const setupEventListeners = async () => {
      const unlistenNotice = await listen<Notice>("overlay-notice", (event) => {
        clearTimeout(fadeTimerRef.current);
        setNotice(event.payload);
      });

      // Counts shows and hides, so a show that waited can tell it is late.
      let latestShow = 0;
      const unlistenShow = await listen("show-overlay", async (event) => {
        const show = ++latestShow;
        const overlayState = event.payload as OverlayState;
        lastLevelAtRef.current = 0;
        clearTimeout(fadeTimerRef.current);
        if (!isNoticeState(overlayState)) setNotice(null);
        // Reset synchronously before settings I/O. A fast microphone can emit
        // recording-ready while the awaits below are in flight; resetting after
        // them would overwrite that event and leave the overlay stuck arming.
        if (overlayState === "recording" || overlayState === "streaming") {
          setCaptureReady(false);
          smoothedLevelsRef.current = Array(16).fill(0);
          setLevels(Array(WAVE_BARS).fill(0));
          setStreamText(NO_TEXT);
          stopQuietTimer();
          pacer.reset();
          phaseRef.current = "listening";
          setEditBase(null);
          forgetFirstWord();
          // Words and phases can arrive during the awaits below, so nothing
          // after them may set these.
          if (overlayState === "streaming") {
            setPhase("listening");
            setWorkKind("transcribing");
            setLoadNoticeShown(false);
            setSession((s) => s + 1); // remount the card for this session
          }
        } else {
          pacer.flushNow();
        }

        const styled = (async () => {
          await syncLanguageFromSettings();
          // The Live panel flows downward from a top overlay and upward from a
          // bottom one; read the placement so the layout can flip to match.
          try {
            const settings = await commands.getAppSettings();
            if (settings.status !== "ok") return;
            const saved = settings.data.overlay_position;
            const onNotch = saved === "notch" && (await commands.hasNotch());
            if (show !== latestShow) return;
            setNotch(onNotch);
            setLook(
              overlayLook(
                settings.data.overlay_color,
                settings.data.overlay_opacity,
              ),
            );
            setPosition(
              saved === "top" || saved === "notch" ? "top" : "bottom",
            );
          } catch {
            // Keep the previous/default placement if settings can't be read.
          }
        })();
        // A slow read never holds back the words: the bar shows as it last
        // looked, and the settings apply once they are in.
        await Promise.race([
          styled,
          new Promise((resolve) => setTimeout(resolve, SETTINGS_WAIT_MS)),
        ]);
        if (show !== latestShow) return;
        setState(overlayState);
        setIsVisible(true);
      });

      const unlistenHide = await listen("hide-overlay", () => {
        latestShow += 1;
        lastLevelAtRef.current = 0;
        // Whatever the pacing still holds shows now; nothing waits on it.
        pacer.flushNow();
        setIsVisible(false);
        setCaptureReady(false);
        // A notice keeps rendering while it fades. Dropping the transcript here
        // stops a later notice from showing an old session's text.
        clearTimeout(fadeTimerRef.current);
        fadeTimerRef.current = setTimeout(() => {
          setNotice(null);
          setStreamText(NO_TEXT);
          stopQuietTimer();
          pacer.reset();
          setEditBase(null);
        }, OVERLAY_FADE_MS);
      });

      const unlistenReady = await listen("recording-ready", () => {
        setCaptureReady(true);
      });

      const unlistenLevel = await listen<number[]>("mic-level", (event) => {
        const nowMs = performance.now();
        const gap = nowMs - lastLevelAtRef.current;
        if (lastLevelAtRef.current && gap > MIC_GAP_LOG_MS) {
          logDebug(`mic-level gap ${Math.round(gap)} ms`);
        }
        lastLevelAtRef.current = nowMs;
        const newLevels = event.payload as number[];
        // Exponential smoothing across the 16 buckets, then take the first N
        // bars for the shared waveform.
        const smoothed = smoothedLevelsRef.current.map((prev, i) => {
          const target = newLevels[i] || 0;
          return prev * 0.7 + target * 0.3;
        });
        smoothedLevelsRef.current = smoothed;
        setLevels(smoothed.slice(0, WAVE_BARS));
      });

      const unlistenStream = await events.streamTextEvent.listen((event) => {
        const { committed, tentative } = event.payload;
        setStreamText(event.payload);
        const words = wordsOf(
          committed ? `${committed} ${tentative}` : tentative,
        );
        pacer.update(
          words,
          wordsOf(committed).length,
          meetUnspaced(committed, tentative),
        );
        // Counts only, never the words: which side stalls when text stops.
        logDebug(
          `live text: words=${words.length} shown=${pacer.visible.length} waiting=${pacer.pending} head=${Math.round(pacer.head)}/${pacer.length}`,
        );
        // Until a word is on screen the first wait runs on: a language written
        // without spaces is one word that every preview changes.
        const firstWait =
          quietTimerRef.current !== undefined && pacer.visible.length === 0;
        if (!firstWait) stopQuietTimer();
        if (document.hidden) pacer.flushNow();
        // Once recording has stopped this is the final text: show it at once.
        else if (phaseRef.current === "working") pacer.flushWithin(FLUSH_MS);
        // A pause sends no more previews, so the last word would wait for
        // the next one; show it once the previews have been quiet a moment.
        else if (pacer.pending > 0 || pacer.visible.length < words.length)
          quietTimerRef.current ??= setTimeout(() => {
            quietTimerRef.current = undefined;
            pacer.settleTail();
          }, QUIET_SETTLE_MS);
      });

      const unlistenPhase = await events.streamPhaseEvent.listen((event) => {
        const payload: StreamPhaseEvent = event.payload;
        phaseRef.current = payload.phase;
        // Recording stopped: the words still waiting appear within 150 ms.
        if (payload.phase === "working") pacer.flushWithin(FLUSH_MS);
        setPhase(payload.phase);
        if (payload.kind) setWorkKind(payload.kind);
      });

      // The backend ends every `loading_started` with exactly one of completed
      // or failed, so only those end a load. Other events (e.g. `unloaded` from
      // the idle watcher) aren't ordered against an in-flight load and must not
      // clear it.
      const unlistenModel = await listen<ModelStateEvent>(
        "model-state-changed",
        (event) => {
          const type = event.payload.event_type;
          if (type === "loading_started") {
            clearTimeout(modelLoadTimerRef.current);
            setModelLoading(true);
            setModelLoadSlow(false);
            modelLoadTimerRef.current = setTimeout(
              () => setModelLoadSlow(true),
              SLOW_MODEL_LOAD_MS,
            );
          } else if (
            type === "loading_completed" ||
            type === "loading_failed"
          ) {
            clearTimeout(modelLoadTimerRef.current);
            setModelLoading(false);
            setModelLoadSlow(false);
          }
        },
      );

      track(() => {
        unlistenNotice();
        unlistenShow();
        unlistenHide();
        unlistenReady();
        unlistenLevel();
        unlistenStream();
        unlistenPhase();
        unlistenModel();
      });
      // A first dictation can start before this page has loaded; whatever was
      // sent until now comes again.
      if (!cancelled) void commands.overlayReady();
    };

    setupEventListeners();
    return () => {
      cancelled = true;
      unlisteners.forEach((unlisten) => unlisten());
      clearTimeout(modelLoadTimerRef.current);
      clearTimeout(fadeTimerRef.current);
      stopQuietTimer();
      forgetFirstWord();
    };
  }, [pacer, forgetFirstWord, stopQuietTimer]);

  useEffect(() => {
    showableRef.current =
      isVisible && state === "streaming" && phase !== "working"
        ? (streamText.session ?? 0)
        : 0;
    reportWhenShown();
  }, [isVisible, state, phase, streamText, reportWhenShown]);

  useEffect(() => {
    logDebug(`isVisible=${isVisible} state=${state}`);
  }, [isVisible, state]);

  useEffect(() => {
    const onVisibility = () => {
      logDebug(`document ${document.visibilityState}`);
      reportWhenShown();
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => document.removeEventListener("visibilitychange", onVisibility);
  }, [reportWhenShown]);

  // Stick to the bottom as text streams in, but only while pinned, so a user who
  // has scrolled up to read history isn't yanked back down by the next chunk.
  useLayoutEffect(() => {
    const el = capRef.current;
    if (!el) return;
    if (pinnedRef.current) pacer.follow();
  }, [streamText, multiline, pacer]);

  // The panel opening or the text wrapping anew moves the bottom without a new
  // word, so the scroll follows that too. A scroll the browser makes to fit is
  // not the user reading back.
  useEffect(() => {
    const el = capRef.current;
    const text = el?.firstElementChild;
    if (!el || !text) return;
    const observer = new ResizeObserver(() => {
      if (pinnedRef.current) pacer.follow();
    });
    observer.observe(el);
    observer.observe(text);
    return () => observer.disconnect();
  }, [state, isVisible, session, pacer]);

  // `session` re-runs this when a new Live session starts mid-load (e.g. a
  // retry during a cold load), since the reset doesn't change the other deps.
  useEffect(() => {
    if (modelLoadSlow && state === "streaming") setLoadNoticeShown(true);
  }, [modelLoadSlow, state, session]);

  // Entering edit mode swaps the preview spans for the editable one. It is
  // filled by hand (React must not own the text of a contentEditable) and the
  // caret goes where the click landed, or everything is selected.
  useLayoutEffect(() => {
    const el = editRef.current;
    if (editBase === null || !el) return;
    const fill = editFillRef.current;
    if (fill === null) return;
    el.textContent = fill;
    focusInPlace(el);
    placeCaret(el, editCaretRef.current);
    const arrow = pendingArrowRef.current;
    pendingArrowRef.current = null;
    if (arrow) moveCaret(arrow);
    if (capRef.current) showCaret(capRef.current);
  }, [editBase]);

  // Each fresh streaming session starts pinned to the bottom, on one line.
  useEffect(() => {
    pinnedRef.current = true;
    setMultiline(false);
    setLiveTextWidth(0);
  }, [session]);

  // On one line the paragraph doesn't wrap, so its width is the text's natural
  // width: the panel grows to the widest it has been, centered, and once it no longer fits the widest
  // panel the text wraps left-aligned for the rest of the session. Watching the
  // paragraph catches every change: new words, a notice explanation, the
  // loading line.
  useEffect(() => {
    const p = capRef.current?.firstElementChild;
    if (!p) return;
    const observer = new ResizeObserver(() => {
      const openWidth = parseFloat(
        getComputedStyle(p).getPropertyValue("--ov-open-w"),
      );
      const width = layoutWidth(p) + LIVE_TEXT_INSET;
      // The panel only grows within a session: a revised word that comes back
      // shorter must not make it shrink and spring back out.
      setLiveTextWidth((widest) => Math.max(widest, width));
      setMultiline((wrapped) => wrapped || width > openWidth);
    });
    observer.observe(p);
    return () => observer.disconnect();
  }, [state, isVisible, session]);

  const shownNotice = notice && isNoticeState(state) ? notice : null;
  const noticeTitle = shownNotice
    ? noticeTitleText(t, shownNotice.code, shownNotice.detail)
    : "";

  const transcribingLabel = modelLoading
    ? t("overlay.loadingModel")
    : t("overlay.transcribing");
  // Live has no state of its own for the work: `phase` says it is under way.
  const working =
    state === "streaming"
      ? phase === "working"
      : state === "transcribing" ||
        state === "processing" ||
        state === "cancelling";
  const polishing =
    state === "streaming" ? workKind === "polishing" : state === "processing";
  const workLabel = polishing
    ? t("overlay.processing")
    : state === "cancelling"
      ? t("overlay.cancelling")
      : transcribingLabel;

  // CSS can't animate to an intrinsic width, so a notice or working pill gets a
  // measured one.
  const pillText = shownNotice ? noticeTitle : working ? workLabel : "";
  useLayoutEffect(() => {
    const probe = pillProbeRef.current;
    if (probe) setPillTextWidth(layoutWidth(probe));
  }, [pillText, isVisible]);
  const noticeWidth =
    pillTextWidth === undefined
      ? undefined
      : pillTextWidth + NOTICE_PILL_CHROME;
  // A short label keeps the usual width.
  const workStyle =
    pillTextWidth === undefined
      ? undefined
      : {
          width: `max(var(--ov-work-w), ${pillTextWidth + WORK_PILL_CHROME}px)`,
        };

  // The text as the preview shows it, and what clicking it edits; while an
  // edit is open, the words said since it began.
  const previewText = joinPreview(streamText.committed, streamText.tentative);
  // Kept between microphone levels: comparing two long texts is slow.
  const {
    before: editBefore,
    tail: editTail,
    marks: editMarks,
    gap: editSpace,
    guess: editGuess,
  } = useMemo(
    () =>
      editBase !== null
        ? newSpeech(editBase, previewText)
        : { before: "", tail: "", marks: "", gap: " ", guess: "" },
    [editBase, previewText],
  );
  // What the final text will have between the edit and the words after it:
  // nothing once the edited text is all deleted.
  const gapAfter = (edited: string, marks: string) =>
    edited.trim() === "" ? "" : marksFor(edited, marks) + editSpace;
  // The number the edit began at may stand anywhere in it now.
  const settled = (edited: string) =>
    settleNumber(edited, (editBase ?? "").trimEnd(), editBefore, editMarks);
  // Not again for every microphone level: only when a text changed.
  const settledEdit = useMemo(
    () => settled(editText.trimEnd()),
    [editText, editBase, editBefore, editMarks],
  );
  // While the caret is elsewhere the edit reads as the final text will: "21"
  // typed over "20" is "21.5" once "20.5" was said. What was typed is kept, since
  // more can be said on to the number.
  const showsSettled =
    editBase !== null &&
    !editFocused &&
    settledEdit.head !== editText.trimEnd();
  const shownEdit = showsSettled ? settledEdit.head : editText;
  const editGap = gapAfter(
    shownEdit,
    showsSettled ? settledEdit.marks : settledEdit.drawn,
  );
  const endsInSpace = /\s$/u.test(shownEdit);
  // An edit that ends in a space needs no second one.
  const drawnGap = editGap === " " && endsInSpace ? "" : editGap;

  // The sign of the number the edit ends in shows with no word after it too.
  const endSign =
    editTail === "" && hasSign(drawnGap) ? drawnGap.trimEnd() : "";

  // A space the edit ends in goes once a mark or a new paragraph follows it, as
  // in the final text. So does the full stop that a symbol replaced ("a
  // function." is "a function/API" now, and "20." is "20%."). Not while the
  // caret is there.
  const strayEnd =
    (editTail !== "" || endSign !== "") &&
    ((endsInSpace && (drawnGap !== "" || editText.trim() === "")) ||
      withoutGuess(editText, editGuess) !== editText) &&
    !editFocused;
  useLayoutEffect(() => {
    const el = editRef.current;
    if (!strayEnd || !el) return;
    const kept = withoutGuess(editText.trimEnd(), editGuess);
    el.textContent = kept;
    setEditText(kept);
  }, [strayEnd]);
  useLayoutEffect(() => {
    const el = editRef.current;
    if (!el || editBase === null || el.textContent === shownEdit) return;
    // The browser may keep text as typed that reads the same: only a settled
    // number, or its end, is drawn over.
    if (!editFocused) el.textContent = shownEdit;
  }, [shownEdit, editFocused]);

  // A new paragraph takes the wrapped panel; on one line there is no room.
  const hasParagraphs =
    editBase !== null && (/\n/u.test(editText) || editSpace.includes("\n"));
  useLayoutEffect(() => {
    if (hasParagraphs) setMultiline(true);
  }, [hasParagraphs]);

  // New speech after an edit ends it, the rest of a number too: the caret goes
  // back to the end of the line, as while dictating. A click on the text edits
  // again.
  const lastSpeechRef = useRef({ base: editBase, before: editBefore });
  useEffect(() => {
    const last = lastSpeechRef.current;
    const saidOn =
      editBase === last.base &&
      editBefore !== last.before &&
      (settledEdit.head !== editText.trimEnd() || endSign !== "");
    const grew =
      saidOn || (editTail !== "" && editTail !== lastTailRef.current);
    lastTailRef.current = editTail;
    lastSpeechRef.current = { base: editBase, before: editBefore };
    const el = editRef.current;
    if (grew && el && document.activeElement === el) {
      el.blur();
      window.getSelection()?.removeAllRanges();
    }
  }, [editTail, editBase, editBefore]);

  // An arrow key pressed while the Ghost Bar is up moves a caret in its text:
  // the backend sends it (the app being dictated into never sees it), and once
  // the panel is key and the edit is blurred by new speech, the keys arrive
  // here directly.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    listen<string>("overlay-edit-key", (event) => {
      arrowIntoEditRef.current?.(event.payload);
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
      if (!e.key.startsWith("Arrow") || !arrowMove(e.key)) return;
      // In the edit itself the browser moves the caret.
      if (document.activeElement === editRef.current && editRef.current) return;
      if (!arrowIntoEditRef.current) return;
      e.preventDefault();
      arrowIntoEditRef.current(e.key);
    };
    document.addEventListener("keydown", onKeyDown);
    return () => {
      cancelled = true;
      unlisten?.();
      document.removeEventListener("keydown", onKeyDown);
    };
  }, []);

  if (!isVisible && !shownNotice) return null;

  // Re-pin when the user is within ~a line of the bottom; unpin otherwise.
  const handleStreamScroll = () => {
    const el = capRef.current;
    if (!el) return;
    const last = lastScrollRef.current;
    const now = scrollSpot(el);
    lastScrollRef.current = now;
    if (now.max - now.top <= 16) {
      pinnedRef.current = true;
    } else if (now.top <= last.top - 1 && now.max >= last.max) {
      // Only the user moves the text back up. The eased scroll only follows it
      // down, and the browser only moves it up when there is less to scroll.
      pinnedRef.current = false;
    }
  };

  // ---- Shared building blocks (one visual language for every overlay form) ----
  // Ghost left, content centered, cancel right: the same 3-column row in the pill
  // and in the panel, so the Live morph is a pure width change.
  const ghostIcon = (ready: boolean) => (
    <svg
      className={`appico ${ready ? "ready" : "arming"}`}
      viewBox="248 222 528 528"
      aria-hidden="true"
    >
      <path className="gbody" d={GHOST} />
      <path
        className="gwave"
        d={WAVE}
        fill="none"
        strokeWidth={46}
        strokeLinecap="round"
      />
    </svg>
  );
  const ghost = ghostIcon(captureReady);

  const waveform = (
    <div className={`wf ${captureReady ? "ready" : "arming"}`}>
      {levels.map((v, i) => (
        <i
          key={i}
          style={{
            height: `${Math.max(BAR_MIN_PX, Math.min(18, BAR_MIN_PX + Math.pow(v, 0.7) * 15))}px`,
          }}
        />
      ))}
    </div>
  );

  const cancelBtn = (
    <button
      className="xb"
      aria-label={t("tray.cancel")}
      onClick={() => commands.cancelOperation()}
    >
      {CancelGlyph}
    </button>
  );

  const listeningRow = (
    <div className="ov">
      {ghost}
      <span className="mid">{waveform}</span>
      {cancelBtn}
    </div>
  );

  const workingRow = (
    <div className="ov">
      {ghostIcon(true)}
      <span className="mid">
        <span className="wf dim">
          {Array.from({ length: 5 }, (_, i) => (
            <i key={i} />
          ))}
        </span>
        <span className="wlabel">{workLabel}</span>
      </span>
      {cancelBtn}
    </div>
  );

  // The whole notice is the dismiss target; the X only says so.
  const noticeRow = (
    <div className="ov">
      <NoticeBadgeIcon className="nglyph" />
      <span className="mid">
        <span className="nlabel">{noticeTitle}</span>
      </span>
      <span className="xb" aria-hidden="true">
        {CancelGlyph}
      </span>
    </div>
  );
  const pillProbe = pillText && (
    <span ref={pillProbeRef} className="nlabel nprobe" aria-hidden="true">
      {pillText}
    </span>
  );
  const noticeClass = shownNotice ? `cnotice level-${shownNotice.level}` : "";
  const dismissNotice = shownNotice
    ? () => commands.dismissOverlayNotice()
    : undefined;
  // The pill can be dragged aside during a dictation. "deep" makes every part
  // of the card a drag handle except controls: Tauri's drag script never
  // starts a drag from a button, a contenteditable or a tabindex element. A
  // notice is dismissed by clicking it, so it is not a handle.
  const dragRegion = shownNotice ? undefined : "deep";

  // ---- Live overlay: a pill that sculpts open into a panel ----
  const liveNotice = state === "live_notice" ? shownNotice : null;
  arrowIntoEditRef.current = null;
  if (state === "streaming" || liveNotice) {
    const hasText =
      streamText.committed.length > 0 || streamText.tentative.length > 0;
    // A notice keeps the transcript; with none, the panel explains the notice.
    const noticeText =
      liveNotice && !hasText
        ? (noticeDisplay(liveNotice.code).explanation?.(t) ??
          noticeDetail(liveNotice.code, liveNotice.detail))
        : null;
    // While listening, a slow model load opens the panel with a notice where the
    // text would be, so speech that isn't transcribing yet doesn't look ignored.
    const loadingNotice = !liveNotice && modelLoadSlow && !working && !hasText;
    // Once the button is pressed the live text is a step behind what was said,
    // and the final text is about to paste, so the panel folds back into the
    // small working pill rather than showing a transcript that misses the last
    // words.
    const open = liveNotice
      ? hasText || !!noticeText
      : !working && (hasText || loadingNotice || loadNoticeShown);
    const collapsed = working;

    const editable = canEdit && !working && !liveNotice && hasText;

    // The text of `container` before the point clicked, if it lies inside. A
    // word's old spelling is still drawn while it fades and doesn't count.
    const shownBefore = (container: Node, x: number, y: number) => {
      const hit = document.caretRangeFromPoint?.(x, y);
      if (!hit) return null;
      // The very start of the new words counts as the end of the edit.
      if (editRef.current?.contains(hit.startContainer)) return "";
      if (!container.contains(hit.startContainer)) return null;
      const before = document.createRange();
      before.setStart(container, 0);
      before.setEnd(hit.startContainer, hit.startOffset);
      const shown = before.cloneContents();
      shown.querySelectorAll(".wold").forEach((old) => old.remove());
      return shown.textContent ?? "";
    };

    // Where in the edit the point clicked is, if the edit is drawn there.
    const editSpotAt = (el: HTMLElement, x: number, y: number) => {
      const inside = [...el.getClientRects()].some(
        (r) => x >= r.left && x <= r.right && y >= r.top && y <= r.bottom,
      );
      const hit = inside ? document.caretRangeFromPoint?.(x, y) : null;
      return hit && hit.startContainer === el.firstChild
        ? hit.startOffset
        : null;
    };

    // The words said since the edit began join it, so they can be changed
    // too. The caret lands `fromEnd` characters before the end, or "all"
    // selects the whole joined line.
    const absorbTail = (fromEnd: CaretSpot) => {
      const from = withoutGuess((editBase ?? "").trimEnd(), editGuess);
      const typed = withoutGuess(editText.trimEnd(), editGuess);
      const { head: edited, marks } = settled(typed);
      const merged = `${edited}${gapAfter(edited, marks)}${editTail}`;
      // What the person saw: the text the edit began from plus the new words.
      // Not the preview as it reads now, which may since have revised words
      // inside the edit; that revision is the model's, not a fix to learn.
      const { head: begun, marks: said } = settled(from);
      const base =
        `${begun}${marksLeft(begun, said)}${editSpace}${editTail}`.trim();
      editCaretRef.current =
        fromEnd === "all" ? "all" : merged.length - fromEnd;
      editFillRef.current = merged;
      setEditText(merged);
      editSessionRef.current
        ?.then((id) => commands.setOverlayEdit(id, base, merged))
        .catch(() => {});
      setEditBase(base);
    };

    // The caret came into an edit that shows a settled number: the edit goes on
    // from the text as it is drawn. The sign drawn after it joins it, where it
    // stands, so the click still lands on the letter it was made on.
    const focusEdit = () => {
      setEditFocused(true);
      const el = editRef.current;
      const signed = hasSign(drawnGap);
      if (!el || (!showsSettled && !signed)) return;
      const from = withoutGuess((editBase ?? "").trimEnd(), editGuess);
      const { head, marks } = settled(from);
      const joined = signed ? drawnGap.trimEnd() : "";
      const edited = shownEdit + joined;
      const base = signed ? head + marksLeft(head, marks) : head;
      if (joined !== "") {
        el.append(joined);
        // One piece of text, as the caret counts it.
        el.normalize();
      }
      editFillRef.current = null;
      setEditText(edited);
      editSessionRef.current
        ?.then((id) => commands.setOverlayEdit(id, base, edited))
        .catch(() => {});
      setEditBase(base);
    };

    // A click while an edit is open. In the edited text the browser places the
    // caret. On the words said since, they join the edit. On the sign of its
    // number, the caret goes to the letter clicked. Anywhere else, the
    // caret goes back to the end of the edit.
    const continueEdit = (e: React.MouseEvent<HTMLParagraphElement>) => {
      const el = editRef.current;
      if (!el || editBase === null || el.contains(e.target as Node)) return;
      const tail = tailRef.current;
      let fromEnd = 0;
      if (tail?.contains(e.target as Node)) {
        const drawn = tail.textContent ?? "";
        const shown = shownBefore(tail, e.clientX, e.clientY) ?? drawn;
        fromEnd = drawn.length - shown.length;
        if (editTail) {
          absorbTail(fromEnd);
          return;
        }
      }
      // The sign drawn after the edit may have joined it when the button went
      // down. If not, it does now, which moves the text: so it is measured first.
      const spot = editSpotAt(el, e.clientX, e.clientY);
      focusInPlace(el);
      placeCaret(el, spot ?? (el.textContent?.length ?? 0) - fromEnd);
      if (capRef.current) showCaret(capRef.current);
    };

    // An arrow key: edit from the end of the whole text, or, with an edit
    // open, join the words said since and focus it, then step the caret.
    arrowIntoEditRef.current = (key: string) => {
      if (!editable) return;
      const el = editRef.current;
      if (editBase === null || !el) {
        pacer.flushNow();
        const base = previewText.trimEnd();
        editCaretRef.current = base.length;
        editFillRef.current = base;
        setEditText(base);
        editSessionRef.current = commands.getOverlaySession();
        pendingArrowRef.current = key;
        setEditBase(base);
        return;
      }
      if (editTail) {
        pendingArrowRef.current = key;
        absorbTail(0);
        return;
      }
      if (document.activeElement !== el) {
        focusInPlace(el);
        placeCaret(el, el.textContent?.length ?? 0);
      }
      moveCaret(key);
      if (capRef.current) showCaret(capRef.current);
    };

    // Select All covers the whole line, the words said since included.
    const selectAllEdit = () => {
      const el = editRef.current;
      if (!el) return;
      if (editTail || endSign) absorbTail("all");
      else placeCaret(el, "all");
    };

    const startEdit = (e: React.MouseEvent<HTMLParagraphElement>) => {
      if (!editable) return;
      if (editBase !== null) {
        continueEdit(e);
        return;
      }
      // Read first: the words the flush brings in can move the ones drawn.
      const shown = shownBefore(e.currentTarget, e.clientX, e.clientY);
      // The edit starts from the whole text, not the part paced in so far.
      pacer.flushNow();
      const base = previewText.trimEnd();
      editCaretRef.current =
        shown === null ? base.length : offsetInText(shown, base);
      editFillRef.current = base;
      setEditText(base);
      editSessionRef.current = commands.getOverlaySession();
      setEditBase(base);
    };

    // Every keystroke tells the backend what the text reads now, so a stop
    // from the hotkey sends it, plus whatever was said after it.
    const sendEdit = () => {
      const el = editRef.current;
      if (!el || editBase === null) return;
      const edited = el.textContent ?? "";
      setEditText(edited);
      editSessionRef.current
        ?.then((id) => commands.setOverlayEdit(id, editBase, edited))
        .catch(() => {});
    };

    return (
      <div
        dir={direction}
        className={`ov-stage ${position}${notch ? " notch" : ""}${lookClass}`}
        style={lookStyle}
      >
        {pillProbe}
        <div
          key={session}
          className={`scard ${open ? `open ${multiline ? "long" : "short"}` : ""} ${collapsed ? "working" : ""} ${
            isVisible ? "" : "leaving"
          } ${noticeClass}`}
          style={
            liveNotice && !open
              ? { width: noticeWidth }
              : open && !multiline
                ? {
                    // A live notice also needs room for its title row, which
                    // sits inside the panel's wider 14px inset.
                    width: `clamp(var(--ov-pill-w), ${
                      liveNotice && noticeWidth
                        ? Math.max(liveTextWidth, noticeWidth + LIVE_ROW_EXTRA)
                        : liveTextWidth
                    }px, var(--ov-open-w))`,
                  }
                : collapsed
                  ? workStyle
                  : undefined
          }
          onClick={dismissNotice}
          data-tauri-drag-region={dragRegion}
        >
          <div className="stext">
            <div className="stext-clip">
              <div
                className="stext-cap"
                ref={capRef}
                onScroll={handleStreamScroll}
              >
                <p
                  // What is said sets the direction, not the app language.
                  dir="auto"
                  className={editable ? "editable" : undefined}
                  onClick={startEdit}
                  // Clicking the text starts an edit, so it is a control.
                  data-tauri-drag-region={editable ? "false" : undefined}
                >
                  {loadingNotice && (
                    <span className="sloading">
                      {t("overlay.loadingModel")}
                    </span>
                  )}
                  {noticeText && <span className="ndetail">{noticeText}</span>}
                  {editBase !== null ? (
                    <>
                      <span
                        ref={editRef}
                        className="sedit"
                        contentEditable={editable ? "plaintext-only" : false}
                        suppressContentEditableWarning
                        spellCheck={false}
                        onInput={sendEdit}
                        onFocus={focusEdit}
                        onBlur={() => setEditFocused(false)}
                        onKeyDown={(e) => {
                          // One paragraph: Enter would paste a line break.
                          if (
                            e.key === "Enter" ||
                            editShortcut(e, e.currentTarget, selectAllEdit)
                          ) {
                            e.preventDefault();
                          }
                        }}
                      />
                      {(editTail || endSign) && (
                        <span ref={tailRef} className="stail">
                          {endSign || drawnGap}
                          {editTail}
                        </span>
                      )}
                    </>
                  ) : (
                    <span className="paced" ref={attachPaced} />
                  )}
                  {/* Drop the blinking caret once finalizing, it's no longer
                      capturing, and a static spinner conveys the work. While
                      editing it keeps its width (so nothing shifts) but the
                      real caret is the one to see. */}
                  {!working && !loadingNotice && !liveNotice && (
                    <span
                      className={`scaret ${editBase !== null && editFocused ? "hidden" : ""}`}
                    />
                  )}
                </p>
              </div>
            </div>
          </div>
          {liveNotice ? noticeRow : working ? workingRow : listeningRow}
        </div>
      </div>
    );
  }

  // ---- Minimal overlay: exactly one row at a time, waveform (recording), or
  // dimmed dots + label (transcribing / processing). Never both. The pill animates
  // its width between them; the ghost and cancel are in both rows so they stay put.
  return (
    <div
      dir={direction}
      className={`ov-stage ${position}${notch ? " notch" : ""}${lookClass} ov-fade ${isVisible ? "show" : ""}`}
      style={lookStyle}
    >
      {pillProbe}
      <div
        className={`scard compact ${working && isVisible ? "cworking" : ""} ${noticeClass}`}
        style={
          shownNotice
            ? { width: noticeWidth }
            : working && isVisible
              ? workStyle
              : undefined
        }
        onClick={dismissNotice}
        data-tauri-drag-region={dragRegion}
      >
        {shownNotice ? noticeRow : working ? workingRow : listeningRow}
      </div>
    </div>
  );
};

export default RecordingOverlay;
