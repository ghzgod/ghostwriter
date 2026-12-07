import React, {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { AudioLines, Volume2, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import {
  commands,
  events,
  type UnsureAnswer,
  type UnsureQuestion as Question,
} from "@/bindings";
import { prefersReducedMotion } from "@/lib/utils/motion";
import { editShortcut } from "@/lib/utils/editShortcuts";
import { handleKey, type KeyEffect } from "./keys";
import "./UnsureQuestion.css";

/** The id the backend gives the "Show Sample" question (below 2^53). */
const SAMPLE_ID = 2 ** 52;
/** Used when the backend does not report how long the clip is. */
const DEFAULT_CLIP_MS = 1200;
const EXIT_MS = 120;
const CONTEXT_WORDS = 6;
/** The window's room around the card for its shadow (see the CSS). */
const WINDOW_PAD_Y = 36;

// Debug evidence for "the card ignored a key", written to the app log through
// tauri-plugin-log's own command (the JS package isn't a dependency). It shows
// as a `[webview]` line.
const LOG_LEVEL_DEBUG = 2;
const logDebug = (message: string) => {
  invoke("plugin:log|log", {
    level: LOG_LEVEL_DEBUG,
    message: `unsure card ui: ${message}`,
  }).catch(() => {});
};

const lastWords = (text: string) => {
  const words = text.trim().split(/\s+/).filter(Boolean);
  return {
    text: words.slice(-CONTEXT_WORDS).join(" "),
    cut: words.length > CONTEXT_WORDS,
  };
};
const firstWords = (text: string) => {
  const words = text.trim().split(/\s+/).filter(Boolean);
  return {
    text: words.slice(0, CONTEXT_WORDS).join(" "),
    cut: words.length > CONTEXT_WORDS,
  };
};

export default function UnsureQuestion() {
  const { t } = useTranslation();
  const [q, setQ] = useState<Question | null>(null);
  const [highlighted, setHighlighted] = useState(0);
  const [typed, setTyped] = useState("");
  const [playing, setPlaying] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const cardRef = useRef<HTMLDivElement>(null);
  const busy = useRef(false);
  const playTimer = useRef<number | undefined>(undefined);

  useEffect(() => {
    const offQuestion = events.unsureQuestion.listen((event) => {
      busy.current = false;
      window.clearTimeout(playTimer.current);
      setPlaying(false);
      setLeaving(false);
      setTyped("");
      setHighlighted(event.payload.preselected ?? 0);
      setQ(event.payload);
    });
    const offDismissed = events.unsureDismissed.listen((event) => {
      // The backend already hid the window; just drop the card.
      setQ((current) => (current?.id === event.payload.id ? null : current));
    });
    return () => {
      void offQuestion.then((off) => off());
      void offDismissed.then((off) => off());
    };
  }, []);

  // The page loads while the panel is hidden, so focus set then is lost. The
  // panel becoming key focuses the window; put the caret back in the input.
  useEffect(() => {
    if (!q) return;
    logDebug(
      `question ${q.id} rendered, window focused=${document.hasFocus()}, visibility=${document.visibilityState}`,
    );
    inputRef.current?.focus();
    const onFocus = () => {
      logDebug("window focused");
      inputRef.current?.focus();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [q]);

  // Tell the native window how tall the card is, so it fits its content.
  useLayoutEffect(() => {
    const card = cardRef.current;
    if (!q || !card) return;
    const report = () =>
      void commands.setUnsurePanelHeight(
        Math.ceil(card.offsetHeight + WINDOW_PAD_Y),
      );
    report();
    const observer = new ResizeObserver(report);
    observer.observe(card);
    return () => observer.disconnect();
  }, [q]);

  const finish = useCallback(
    async (answer: UnsureAnswer) => {
      if (!q || busy.current) return;
      busy.current = true;
      setLeaving(true);
      if (!prefersReducedMotion()) {
        await new Promise((resolve) => setTimeout(resolve, EXIT_MS));
      }
      // The backend pastes right after the answer, so the keyboard has to be
      // back with the app being dictated into before it is sent.
      await commands.hideUnsurePanel();
      await commands.answerUnsure(q.id, answer);
      setQ(null);
    },
    [q],
  );

  // A real question's timeout is the backend's call; the sample has no waiting
  // dictation behind it, so the page ends it when its time is up.
  useEffect(() => {
    if (!q || q.id !== SAMPLE_ID) return;
    const timer = window.setTimeout(() => void finish("Keep"), q.timeout_ms);
    return () => window.clearTimeout(timer);
  }, [q, finish]);

  const replay = useCallback(async () => {
    if (!q?.can_replay || playing) return;
    setPlaying(true);
    let ms = DEFAULT_CLIP_MS;
    try {
      const reported = await commands.replayUnsureClip(q.id);
      if (typeof reported === "number" && reported > 0) ms = reported;
    } catch {
      // Keep the default length.
    }
    window.clearTimeout(playTimer.current);
    playTimer.current = window.setTimeout(() => setPlaying(false), ms);
  }, [q, playing]);

  // A drag (or any click on the card's body) takes focus off the input; the
  // keyboard stays the card's way in, so the caret goes back.
  const keepCaret = useCallback(() => {
    requestAnimationFrame(() => {
      if (document.hasFocus()) inputRef.current?.focus();
    });
  }, []);

  const run = useCallback(
    (effect: KeyEffect) => {
      if (effect.kind === "guess")
        void finish({ Guess: { index: effect.index } });
      else if (effect.kind === "typed")
        void finish({ Typed: { text: effect.text } });
      else if (effect.kind === "keep") void finish("Keep");
      else void replay();
    },
    [finish, replay],
  );

  useEffect(() => {
    if (!q) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") logDebug("Escape received");
      const result = handleKey(
        {
          guessCount: q.guesses.length,
          highlighted,
          typed,
          canReplay: q.can_replay,
        },
        {
          key: e.key,
          isComposing: e.isComposing,
          ctrlKey: e.ctrlKey,
          metaKey: e.metaKey,
          altKey: e.altKey,
        },
      );
      if (result.preventDefault) e.preventDefault();
      setHighlighted(result.highlighted);
      if (result.effect) run(result.effect);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [q, highlighted, typed, run]);

  if (!q) return <div className="uq-stage" data-tauri-drag-region />;

  const before = lastWords(q.context_before);
  const after = firstWords(q.context_after);
  const hasGuesses = q.guesses.length > 0;
  // Return uses typed text or the highlighted guess; with neither it only
  // keeps what was heard, which the esc hint already says.
  const canUse = typed.trim() !== "" || hasGuesses;
  // While something is typed, Return uses the typed text, so no guess may
  // look chosen.
  const shownHighlight = typed.trim() === "" ? highlighted : -1;

  return (
    <div className="uq-stage" data-tauri-drag-region>
      <div
        key={q.id}
        ref={cardRef}
        className={`uq-card${leaving ? " leaving" : ""}`}
        role="dialog"
        aria-modal="true"
        aria-label={t("unsure.dialogLabel")}
        data-tauri-drag-region
      >
        <button
          type="button"
          className="uq-close"
          aria-label={t("unsure.close")}
          title={t("unsure.close")}
          tabIndex={-1}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => void finish("Keep")}
        >
          <X size={14} strokeWidth={1.75} aria-hidden="true" />
        </button>
        <div className="uq-label uq-first" data-tauri-drag-region>
          {t("unsure.youSaid")}
        </div>
        <div className="uq-top" data-tauri-drag-region>
          <div className="uq-context" data-tauri-drag-region>
            {before.cut ? "…" : ""}
            {before.text ? `${before.text} ` : ""}
            <span className="uq-span" data-tauri-drag-region>
              {q.heard}
            </span>
            {after.text ? ` ${after.text}` : ""}
            {after.cut ? "…" : ""}
          </div>
          {q.can_replay && (
            <button
              type="button"
              className={`uq-replay${playing ? " playing" : ""}`}
              aria-label={t(playing ? "unsure.playing" : "unsure.replay")}
              title={t("unsure.replay")}
              tabIndex={-1}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => void replay()}
            >
              {playing ? (
                <AudioLines size={16} strokeWidth={1.75} aria-hidden="true" />
              ) : (
                <Volume2 size={16} strokeWidth={1.75} aria-hidden="true" />
              )}
            </button>
          )}
        </div>

        {hasGuesses && (
          <>
            <div className="uq-sep" data-tauri-drag-region />
            <div className="uq-label" data-tauri-drag-region>
              {t("unsure.didYouMean")}
            </div>
            <div
              id="uq-list"
              role="listbox"
              className="uq-list"
              aria-label={t("unsure.guessesLabel")}
            >
              {q.guesses.map((guess, i) => (
                <div
                  key={`${i}-${guess}`}
                  id={`uq-opt-${i}`}
                  role="option"
                  aria-selected={i === shownHighlight}
                  className="uq-row"
                  onMouseDown={(e) => e.preventDefault()}
                  onMouseMove={() => i !== highlighted && setHighlighted(i)}
                  onClick={() => void finish({ Guess: { index: i } })}
                >
                  <span className="uq-chip" aria-hidden="true">
                    {i + 1}
                  </span>
                  <span className="uq-guess">{guess}</span>
                  {q.preselected === i && (
                    <span className="uq-usual">{t("unsure.usual")}</span>
                  )}
                </div>
              ))}
            </div>
          </>
        )}

        <input
          ref={inputRef}
          type="text"
          className="uq-input"
          role="combobox"
          aria-expanded={hasGuesses}
          aria-controls={hasGuesses ? "uq-list" : undefined}
          aria-activedescendant={
            hasGuesses && shownHighlight >= 0
              ? `uq-opt-${shownHighlight}`
              : undefined
          }
          aria-label={t("unsure.placeholder")}
          placeholder={t("unsure.placeholder")}
          value={typed}
          autoFocus
          autoComplete="off"
          autoCorrect="off"
          spellCheck={false}
          onChange={(e) => setTyped(e.target.value)}
          onKeyDown={(e) => {
            const field = e.currentTarget;
            if (editShortcut(e, field, () => field.select())) {
              e.preventDefault();
            }
          }}
          onBlur={keepCaret}
        />

        <div className="uq-foot" data-tauri-drag-region>
          <span className="uq-hint" data-tauri-drag-region>
            <kbd className="uq-chip" data-tauri-drag-region>
              {t("unsure.keyEsc")}
            </kbd>
            {t("unsure.keep", { heard: q.heard })}
          </span>
          {q.can_replay && (
            <span className="uq-hint" data-tauri-drag-region>
              <kbd className="uq-chip" data-tauri-drag-region>
                {t("unsure.keySpace")}
              </kbd>
              {t("unsure.hearIt")}
            </span>
          )}
          {canUse && (
            <span className="uq-hint" data-tauri-drag-region>
              <kbd className="uq-chip" data-tauri-drag-region>
                {t("unsure.keyReturn")}
              </kbd>
              {t("unsure.use")}
            </span>
          )}
        </div>

        <div
          key={`bar-${q.id}`}
          className="uq-bar"
          style={{ animationDuration: `${q.timeout_ms}ms` }}
          aria-hidden="true"
        />
      </div>
    </div>
  );
}
