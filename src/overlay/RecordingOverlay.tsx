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
  tailAfter,
} from "./overlayEdit";
import {
  FLUSH_MS,
  QUIET_SETTLE_MS,
  WordPacer,
  domHost,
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

/**
 * Moves `el` toward its bottom by one frame of `dt` seconds. Returns true
 * while it has not arrived. `lastSet` remembers where it left the scroll, so
 * the scroll handler can tell this from the user scrolling.
 */
function followBottom(
  el: HTMLElement,
  dt: number,
  lastSet: { current: number },
): boolean {
  const target = el.scrollHeight - el.clientHeight;
  const gap = target - el.scrollTop;
  if (prefersReducedMotion() || Math.abs(gap) < 1) {
    el.scrollTop = el.scrollHeight;
    lastSet.current = el.scrollTop;
    return false;
  }
  if (dt > 0) {
    const step = gap * (1 - Math.exp(-dt / SCROLL_TAU_S));
    // A step under a pixel would round away and never arrive.
    el.scrollTop +=
      Math.sign(gap) * Math.min(Math.abs(gap), Math.max(1, Math.abs(step)));
    lastSet.current = el.scrollTop;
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
// The Live panel's control row is inset 14px a side instead of 8px.
const LIVE_ROW_EXTRA = 12;

// The one-line Live panel's text inset: 14px on each side (.scard.short .ov).
const LIVE_TEXT_INSET = 28;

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
  const [streamText, setStreamText] = useState<StreamTextEvent>({
    committed: "",
    tentative: "",
  });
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
  const editFillRef = useRef("");
  const tailRef = useRef<HTMLSpanElement>(null);
  // An arrow key that opened or grew the edit: applied once the caret is placed.
  const pendingArrowRef = useRef<string | null>(null);
  // Set each render to the live branch's handler, so the listeners below
  // (registered once) always see the current edit state.
  const arrowIntoEditRef = useRef<((key: string) => void) | null>(null);
  const lastTailRef = useRef("");
  // Whether the caret is in the edit; otherwise the end-of-line caret shows.
  const [editFocused, setEditFocused] = useState(false);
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
  const [noticeWidth, setNoticeWidth] = useState<number>();
  const noticeProbeRef = useRef<HTMLSpanElement>(null);
  const fadeTimerRef = useRef<ReturnType<typeof setTimeout>>();
  /** Settles the last word once the previews go quiet (a pause). */
  const quietTimerRef = useRef<ReturnType<typeof setTimeout>>();
  // When the last mic-level arrived, to spot a stalled feed while recording.
  const lastLevelAtRef = useRef(0);

  const smoothedLevelsRef = useRef<number[]>(Array(16).fill(0));
  // Live-text scroll-back: the text region "sticks" to the newest line while the
  // user is at the bottom; if they scroll up to read history, auto-follow pauses
  // until they scroll back down.
  const capRef = useRef<HTMLDivElement>(null);
  const pinnedRef = useRef(true);
  // The scrollTop the last programmatic scroll left, to tell it from the user's.
  const lastScrollRef = useRef(-1);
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
  const attachPaced = useCallback(
    (el: HTMLSpanElement | null) => {
      pacer.attach(el ? domHost(el, prefersReducedMotion) : null);
    },
    [pacer],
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

      const unlistenShow = await listen("show-overlay", async (event) => {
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
          setStreamText({ committed: "", tentative: "" });
          pacer.reset();
          phaseRef.current = "listening";
          setEditBase(null);
        } else {
          pacer.flushNow();
        }

        await syncLanguageFromSettings();
        // The Live panel flows downward from a top overlay and upward from a
        // bottom one; read the placement so the layout can flip to match.
        try {
          const settings = await commands.getAppSettings();
          if (settings.status === "ok") {
            const saved = settings.data.overlay_position;
            const onNotch = saved === "notch" && (await commands.hasNotch());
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
          }
        } catch {
          // Keep the previous/default placement if settings can't be read.
        }
        setState(overlayState);
        if (overlayState === "streaming") {
          setPhase("listening");
          setWorkKind("transcribing");
          setLoadNoticeShown(false);
          setSession((s) => s + 1); // remount the card fresh for this session
        }
        setIsVisible(true);
      });

      const unlistenHide = await listen("hide-overlay", () => {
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
          setStreamText({ committed: "", tentative: "" });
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
        pacer.update(words, wordsOf(committed).length);
        // Counts only, never the words: which side stalls when text stops.
        logDebug(
          `live text: words=${words.length} shown=${pacer.visible.length} waiting=${pacer.pending} head=${Math.round(pacer.head)}/${pacer.length}`,
        );
        clearTimeout(quietTimerRef.current);
        if (document.hidden) pacer.flushNow();
        // Once recording has stopped this is the final text: show it at once.
        else if (phaseRef.current === "working") pacer.flushWithin(FLUSH_MS);
        // A pause sends no more previews, so the last word would wait for
        // the next one; show it once the previews have been quiet a moment.
        else if (pacer.pending > 0 || pacer.visible.length < words.length)
          quietTimerRef.current = setTimeout(
            () => pacer.settleTail(),
            QUIET_SETTLE_MS,
          );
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
    };

    setupEventListeners();
    return () => {
      cancelled = true;
      unlisteners.forEach((unlisten) => unlisten());
      clearTimeout(modelLoadTimerRef.current);
      clearTimeout(fadeTimerRef.current);
      clearTimeout(quietTimerRef.current);
    };
  }, [pacer]);

  useEffect(() => {
    logDebug(`isVisible=${isVisible} state=${state}`);
  }, [isVisible, state]);

  useEffect(() => {
    const onVisibility = () => logDebug(`document ${document.visibilityState}`);
    document.addEventListener("visibilitychange", onVisibility);
    return () => document.removeEventListener("visibilitychange", onVisibility);
  }, []);

  // Stick to the bottom as text streams in, but only while pinned, so a user who
  // has scrolled up to read history isn't yanked back down by the next chunk.
  useLayoutEffect(() => {
    const el = capRef.current;
    if (!el) return;
    if (pinnedRef.current) pacer.follow();
  }, [streamText, multiline, pacer]);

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
    el.textContent = editFillRef.current;
    el.focus();
    placeCaret(el, editCaretRef.current);
    const arrow = pendingArrowRef.current;
    pendingArrowRef.current = null;
    if (arrow) moveCaret(arrow);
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
      const width =
        Math.ceil(p.getBoundingClientRect().width) + LIVE_TEXT_INSET;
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

  // CSS can't animate to an intrinsic width, so a notice pill gets a measured one.
  useLayoutEffect(() => {
    const probe = noticeProbeRef.current;
    if (!probe) return;
    setNoticeWidth(
      Math.ceil(probe.getBoundingClientRect().width) + NOTICE_PILL_CHROME,
    );
  }, [noticeTitle, isVisible]);

  // The text as the preview shows it, and what clicking it edits; while an
  // edit is open, the words said since it began.
  const previewText = streamText.committed
    ? `${streamText.committed} ${streamText.tentative}`
    : streamText.tentative;
  const editTail = editBase !== null ? tailAfter(editBase, previewText) : "";

  // New speech after an edit ends it: the caret goes back to the end of the
  // line, as while dictating. A click on the text edits again.
  useEffect(() => {
    const grew = editTail !== "" && editTail !== lastTailRef.current;
    lastTailRef.current = editTail;
    const el = editRef.current;
    if (grew && el && document.activeElement === el) {
      el.blur();
      window.getSelection()?.removeAllRanges();
    }
  }, [editTail]);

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
    // Our own eased scrolling is not the user reading back.
    if (Math.abs(el.scrollTop - lastScrollRef.current) < 1) return;
    pinnedRef.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 16;
  };

  const transcribingLabel = modelLoading
    ? t("overlay.loadingModel")
    : t("overlay.transcribing");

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

  const workingRow = (label: string) => (
    <div className="ov">
      {ghostIcon(true)}
      <span className="mid">
        <span className="wf dim">
          {Array.from({ length: 5 }, (_, i) => (
            <i key={i} />
          ))}
        </span>
        <span className="wlabel">{label}</span>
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
  const noticeProbe = shownNotice && (
    <span ref={noticeProbeRef} className="nlabel nprobe" aria-hidden="true">
      {noticeTitle}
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
    const working = !liveNotice && phase === "working";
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

    // Characters of `container` before the point clicked, if it lies inside.
    const offsetAt = (container: Node, x: number, y: number) => {
      const hit = document.caretRangeFromPoint?.(x, y);
      if (!hit || !container.contains(hit.startContainer)) return null;
      const before = document.createRange();
      before.setStart(container, 0);
      before.setEnd(hit.startContainer, hit.startOffset);
      return before.toString().length;
    };

    // The words said since the edit began join it, so they can be changed
    // too. `inTail` is where the caret lands within them, or "all" to select
    // the whole joined line.
    const absorbTail = (el: HTMLSpanElement, inTail: CaretSpot) => {
      const edited = (el.textContent ?? "").trimEnd();
      const merged = `${edited} ${editTail}`;
      // What the person saw: the text the edit began from plus the new words.
      // Not the preview as it reads now, which may since have revised words
      // inside the edit; that revision is the model's, not a fix to learn.
      const base = `${(editBase ?? "").trimEnd()} ${editTail}`.trim();
      editCaretRef.current = inTail === "all" ? "all" : edited.length + inTail;
      editFillRef.current = merged;
      editSessionRef.current
        ?.then((id) => commands.setOverlayEdit(id, base, merged))
        .catch(() => {});
      setEditBase(base);
    };

    // A click while an edit is open. In the edited text the browser places the
    // caret. On the words said since, they join the edit. Anywhere else, the
    // caret goes back to the end of the edit.
    const continueEdit = (e: React.MouseEvent<HTMLParagraphElement>) => {
      const el = editRef.current;
      if (!el || editBase === null || el.contains(e.target as Node)) return;
      const tail = tailRef.current;
      if (editTail && tail?.contains(e.target as Node)) {
        absorbTail(
          el,
          offsetAt(tail, e.clientX, e.clientY) ?? tail.textContent?.length ?? 0,
        );
        return;
      }
      el.focus();
      placeCaret(el, el.textContent?.length ?? 0);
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
        editSessionRef.current = commands.getOverlaySession();
        pendingArrowRef.current = key;
        setEditBase(base);
        return;
      }
      if (editTail) {
        pendingArrowRef.current = key;
        absorbTail(el, editTail.length + 1);
        return;
      }
      if (document.activeElement !== el) {
        el.focus();
        placeCaret(el, el.textContent?.length ?? 0);
      }
      moveCaret(key);
    };

    // Select All covers the whole line, the words said since included.
    const selectAllEdit = () => {
      const el = editRef.current;
      if (!el) return;
      if (editTail) absorbTail(el, "all");
      else placeCaret(el, "all");
    };

    const startEdit = (e: React.MouseEvent<HTMLParagraphElement>) => {
      if (!editable) return;
      if (editBase !== null) {
        continueEdit(e);
        return;
      }
      // The edit starts from the whole text, not the part paced in so far.
      pacer.flushNow();
      const base = previewText.trimEnd();
      const clicked = offsetAt(e.currentTarget, e.clientX, e.clientY);
      editCaretRef.current = Math.min(clicked ?? base.length, base.length);
      editFillRef.current = base;
      editSessionRef.current = commands.getOverlaySession();
      setEditBase(base);
    };

    // Every keystroke tells the backend what the text reads now, so a stop
    // from the hotkey sends it, plus whatever was said after it.
    const sendEdit = () => {
      const el = editRef.current;
      if (!el || editBase === null) return;
      const edited = el.textContent ?? "";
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
        {noticeProbe}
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
                        onFocus={() => setEditFocused(true)}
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
                      {editTail && (
                        <span ref={tailRef} className="stail">
                          {" "}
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
          {liveNotice
            ? noticeRow
            : working
              ? workingRow(
                  workKind === "polishing"
                    ? t("overlay.processing")
                    : transcribingLabel,
                )
              : listeningRow}
        </div>
      </div>
    );
  }

  // ---- Minimal overlay: exactly one row at a time, waveform (recording), or
  // dimmed dots + label (transcribing / processing). Never both. The pill animates
  // its width between them; the ghost and cancel are in both rows so they stay put.
  const working =
    state === "transcribing" ||
    state === "processing" ||
    state === "cancelling";
  const workLabel =
    state === "processing"
      ? t("overlay.processing")
      : state === "cancelling"
        ? t("overlay.cancelling")
        : transcribingLabel;

  return (
    <div
      dir={direction}
      className={`ov-stage ${position}${notch ? " notch" : ""}${lookClass} ov-fade ${isVisible ? "show" : ""}`}
      style={lookStyle}
    >
      {noticeProbe}
      <div
        className={`scard compact ${working && isVisible ? "cworking" : ""} ${noticeClass}`}
        style={shownNotice ? { width: noticeWidth } : undefined}
        onClick={dismissNotice}
        data-tauri-drag-region={dragRegion}
      >
        {shownNotice
          ? noticeRow
          : working
            ? workingRow(workLabel)
            : listeningRow}
      </div>
    </div>
  );
};

export default RecordingOverlay;
