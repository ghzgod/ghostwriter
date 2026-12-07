import { useCallback, useEffect, useReducer, useRef } from "react";
import { demoLine } from "../data/samples";
import type { ChineseScriptChoice } from "@/lib/utils/languageSuggestions";

export type Mode = "hold" | "tap";
export type PillState = "hidden" | "rec" | "work";
/** The drawn pointer: parked at the side, on the text field, or hidden. */
export type Pointer = "rest" | "field" | "gone";
/** Which phrase of the instruction is lit: click, press and talk, words appear. */
export type Phrase = 0 | 1 | 2;
/** "lift" is a tap's first key-up, while Ghostwriter keeps listening. */
type Beat = "reset" | "point" | "click" | "press" | "lift" | "release" | "land";

interface Chapter {
  /** Beats as [ms from the chapter's start, beat]. */
  beats: [number, Beat][];
  /** The chapter's whole length; then the other one plays. */
  length: number;
  /** The moment shown as a still picture under reduced motion. */
  stillAt: number;
}

const CHAPTERS: Record<Mode, Chapter> = {
  hold: {
    beats: [
      [0, "reset"],
      [300, "point"],
      [1200, "click"],
      [2400, "press"],
      [4400, "release"],
      [5200, "land"],
    ],
    length: 7200,
    stillAt: 3400,
  },
  tap: {
    beats: [
      [0, "reset"],
      [300, "point"],
      [1200, "click"],
      [2400, "press"],
      [2580, "lift"],
      [5400, "press"],
      [5580, "release"],
      [6180, "land"],
    ],
    length: 8180,
    stillAt: 4000,
  },
};

/** Under reduced motion each chapter's still picture holds this long. */
const STILL_HOLD_MS = 5000;

export interface DemoScene {
  chapter: Mode;
  phrase: Phrase;
  pointer: Pointer;
  /** Counts clicks so each one replays its ring. */
  clicks: number;
  /** The field has the caret: clicked, or the keys were pressed. */
  focused: boolean;
  keyDown: boolean;
  pill: PillState;
  typed: { value: string; lang: string; landed: boolean; key: number };
}

const blank: DemoScene = {
  chapter: "hold",
  phrase: 0,
  pointer: "rest",
  clicks: 0,
  focused: false,
  keyDown: false,
  pill: "hidden",
  typed: { value: "", lang: "en", landed: false, key: 0 },
};

interface BeatAction {
  beat: Beat;
  mode: Mode;
  animate: boolean;
  line: { text: string; language: string };
}

const step = (scene: DemoScene, a: BeatAction): DemoScene => {
  switch (a.beat) {
    case "reset":
      return {
        ...scene,
        chapter: a.mode,
        phrase: 0,
        typed: { ...scene.typed, value: "", landed: false },
        pill: "hidden",
        keyDown: false,
        pointer: "rest",
        focused: false,
      };
    case "point":
      return { ...scene, pointer: "field" };
    case "click":
      return {
        ...scene,
        pointer: "field",
        focused: true,
        clicks: a.animate ? scene.clicks + 1 : scene.clicks,
      };
    case "press":
      return {
        ...scene,
        keyDown: true,
        // Hidden while listening; the still frame keeps it to show the click.
        pointer: a.animate ? "gone" : "field",
        pill: scene.pill === "hidden" ? "rec" : scene.pill,
        phrase: 1,
      };
    case "lift":
      return { ...scene, keyDown: false };
    case "release":
      return { ...scene, keyDown: false, pill: "work", phrase: 2 };
    case "land":
      return {
        ...scene,
        pill: "hidden",
        typed: {
          value: a.line.text,
          lang: a.line.language,
          landed: a.animate,
          key: scene.typed.key + 1,
        },
      };
  }
};

interface LoopOptions {
  languages: string[];
  script: ChineseScriptChoice;
  still: boolean;
}

/** Drives the looping hold-then-tap animation and exposes the scene it draws. */
export const useDemoLoop = ({ languages, script, still }: LoopOptions) => {
  const [scene, dispatch] = useReducer(step, blank);
  const pending = useRef<ReturnType<typeof setTimeout>[]>([]);
  const upNext = useRef<Mode>("hold");

  const halt = useCallback(() => {
    pending.current.forEach(clearTimeout);
    pending.current = [];
  }, []);

  const perform = useCallback(
    (mode: Mode, beat: Beat, animate = true) =>
      dispatch({
        beat,
        mode,
        animate,
        line: demoLine(languages, script, mode),
      }),
    [languages, script],
  );

  const play = useCallback(
    (mode: Mode = upNext.current) => {
      halt();
      upNext.current = mode === "hold" ? "tap" : "hold";
      const { beats, length, stillAt } = CHAPTERS[mode];
      const schedule = (fn: () => void, ms: number) =>
        pending.current.push(setTimeout(fn, ms));
      if (still) {
        for (const [at, beat] of beats)
          if (at <= stillAt) perform(mode, beat, false);
        schedule(() => play(), STILL_HOLD_MS);
        return;
      }
      for (const [at, beat] of beats) schedule(() => perform(mode, beat), at);
      schedule(() => play(), length);
    },
    [halt, perform, still],
  );

  useEffect(() => {
    upNext.current = "hold";
    play();
    return halt;
    // Starts once; the loop reschedules itself.
  }, []);

  const clearStage = (mode: Mode) => perform(mode, "reset");

  return { scene, play, halt, clearStage };
};
