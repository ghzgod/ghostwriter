import type { FC, ReactNode } from "react";
import type { TFunction } from "i18next";
import { Trans } from "react-i18next";
import { keycapLabel, type OSType } from "@/lib/utils/keyboard";
import { Button } from "../../ui/Button";
import { TextLink } from "../../ui/TextLink";
import { CapturedKeys, captureHintKey } from "../../shared/Keycaps";
import TrayIcon from "../../icons/TrayIcon";
import { MicrophoneDropdown } from "../../settings/MicrophoneSelector";
import type { useTryEngine } from "../useTryEngine";
import { LineKeys } from "./LineKeys";
import type { How, Stage } from "./useHighFive";

export type Mood = "point" | "listen" | "cheer" | "oops" | "ready" | "windup";

/** What the bubble shows. A new `id` fades in; the same `id` stays mounted. */
export type Say =
  | { shape: "instruction"; id: string; line: ReactNode; mood: Mood }
  | {
      shape: "outcome" | "problem";
      id: string;
      line: string;
      sub: ReactNode;
      mood: Mood;
    };

type Engine = ReturnType<typeof useTryEngine>;

export interface GuideContext {
  t: TFunction;
  engine: Engine;
  os: OSType;
  stage: Stage;
  how: How;
  moving: boolean;
  start: (by: How) => void;
  placeTip: (el: HTMLElement | null) => void;
}

const MicPicker: FC<{ engine: Engine }> = ({ engine }) => (
  <div
    className="tm-mic"
    aria-live="off"
    onMouseDown={(ev) => ev.preventDefault()}
  >
    <MicrophoneDropdown
      tone="neutral"
      onPicked={() => {
        engine.dismiss();
        engine.field.current?.focus({ preventScroll: true });
      }}
    />
  </div>
);

/** The bubble's content for the current moment of the screen. */
export const guideLine = (ctx: GuideContext): Say => {
  const { t, engine: e, os } = ctx;
  const { capturing, partial } = e.capture;

  const instruct = (key: string): Say => ({
    shape: "instruction",
    id: key,
    // Only used while idle (see data-mood on the glove).
    mood: "point",
    line: (
      <Trans
        i18nKey={key}
        components={{
          keys: (
            <LineKeys
              os={os}
              binding={e.shortcut}
              pressed={e.keysDown}
              onTip={ctx.placeTip}
              onChange={e.phase === "idle" ? e.capture.start : undefined}
              label={t("onboarding.try.changeKeys", {
                keys: keycapLabel(e.shortcut, os),
              })}
            />
          ),
        }}
      />
    ),
  });

  if (ctx.moving && ctx.how === "auto")
    return {
      shape: "instruction",
      id: "giveFive",
      line: t("onboarding.try.giveFive"),
      mood: "cheer",
    };

  if (capturing) {
    const hint = captureHintKey(partial);
    return {
      shape: "instruction",
      id: hint,
      mood: "point",
      line: (
        <>
          {t(hint)}{" "}
          <CapturedKeys
            partial={partial}
            osType={os}
            size="line"
            className="tm-keys"
            slotClassName="tm-slot"
          />
          <TextLink className="tm-cancel" onClick={e.capture.cancel}>
            {t("onboarding.demo.cancel")}
          </TextLink>
        </>
      ),
    };
  }

  // Only a noticeable wait replaces the (dimmed) line.
  if (e.phase === "typing" && e.waiting)
    return instruct("onboarding.try.watch");
  // Keys down: hold or tap must be known first, so the bubble changes once.
  if (e.phase !== "idle" && e.take)
    return instruct(
      e.take === "tap" ? "onboarding.try.tapAgain" : "onboarding.try.letGo",
    );

  const { result } = e;
  if (result.kind === "done") {
    const held = result.way === "hold";
    return {
      shape: "outcome",
      id: held ? "doneHold" : "doneTap",
      line: held ? t("onboarding.try.doneHold") : t("onboarding.try.doneTap"),
      sub: held
        ? t("onboarding.try.doneHoldNext")
        : t("onboarding.try.doneTapNext"),
      mood: "cheer",
    };
  }
  if (result.kind === "silent")
    return {
      shape: "problem",
      id: "silent",
      line: t("onboarding.try.silent"),
      sub: (
        <>
          {t("onboarding.try.silentSub")}
          <MicPicker engine={e} />
        </>
      ),
      mood: "oops",
    };
  if (result.kind === "nothingTyped" || result.kind === "noWords") {
    // "Click into the note first" is no help when it already had the focus.
    const inNote = result.kind === "nothingTyped" && result.focused;
    return {
      shape: "problem",
      id: result.kind,
      line: t(`onboarding.try.${result.kind}`),
      sub: inNote ? undefined : t(`onboarding.try.${result.kind}Sub`),
      mood: "oops",
    };
  }

  // Both done already (back from All set, or a relaunch).
  if (!e.todo)
    return {
      shape: "outcome",
      id: "ask",
      line: t("onboarding.try.giveFive"),
      mood: "ready",
      sub: (
        <Button
          variant="primary"
          size="md"
          className="tm-five"
          disabled={ctx.stage !== "try"}
          onMouseDown={(ev) => ev.preventDefault()}
          onClick={() => ctx.start("five")}
        >
          <TrayIcon state="idle" size={16} />
          {t("onboarding.try.highFive")}
        </Button>
      ),
    };
  return instruct(
    e.todo === "hold" ? "onboarding.try.hold" : "onboarding.try.tapNext",
  );
};
