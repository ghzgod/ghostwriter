import React, { useEffect, useState, type FC, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useShortcutCapture } from "@/hooks/useShortcutCapture";
import { useSettings } from "@/hooks/useSettings";
import { commands } from "@/bindings";
import { prefersReducedMotion } from "@/lib/utils/motion";
import { spaceDoesNotClick, type OSType } from "@/lib/utils/keyboard";
import { CapturedKeys, captureHintKey, Keycaps } from "../../shared/Keycaps";
import { useOnboardingStore } from "../onboardingStore";
import { OnboardingShell, ScreenHeader, ScreenMain } from "../OnboardingShell";
import { useDemoLoop } from "./useDemoLoop";
import { DemoSentence } from "./DemoSentence";
import { NextButton } from "../NextButton";
import { DemoLaptop } from "./DemoLaptop";

interface DemoProps {
  onBack: () => void;
  onContinue: () => void;
  onRetry: () => void;
  os: OSType;
  progress: { index: number; count: number };
  /** The model is ready, so Try it can start. */
  ready: boolean;
  /** Its download stopped: the button retries it. */
  /** The model isn't on disk yet. */
  needsDownload: boolean;
  downloadFailed: boolean;
  /** It is on disk but couldn't be loaded: the button tries again. */
  loadFailed: boolean;
  /** The download's status, beside the button it is holding back. */
  download: ReactNode;
}

const STACKED = "col-start-1 row-start-1";
const SIDE = "whitespace-nowrap";

type MouseEvent_ = React.MouseEvent<HTMLButtonElement>;
type Partial_ = Parameters<typeof CapturedKeys>[0]["partial"];

/** Keys at rest, or the ones being pressed, stacked in the same cell. */
const KeysCell: FC<{
  os: OSType;
  binding: string;
  partial: Partial_;
  capturing: boolean;
}> = ({ os, binding, partial, capturing }) => (
  <span className="grid rounded-[9px] ring-offset-[6px] ring-offset-background group-focus-visible/keycaps:ring-2 group-focus-visible/keycaps:ring-logo-primary">
    <Keycaps
      lift
      osType={os}
      binding={binding}
      className={`${STACKED} justify-self-center ${capturing ? "invisible" : ""}`}
    />
    {capturing ? (
      <CapturedKeys
        osType={os}
        partial={partial}
        className={STACKED}
        keysClassName="justify-self-center"
      />
    ) : null}
  </span>
);

/** The shortcut and "Change" as one button; keys are captured in place. */
const ShortcutButton: FC<{
  os: OSType;
  shortcut: string;
  capturing: boolean;
  partial: Partial_;
  onPress: () => void;
}> = ({ os, shortcut, capturing, partial, onPress }) => {
  const { t } = useTranslation();
  const press = (e: MouseEvent_) => {
    if (e.detail) e.currentTarget.blur();
    onPress();
  };
  return (
    <button
      type="button"
      className="group/keycaps mt-[26px] inline-grid cursor-pointer grid-cols-[1fr_auto_1fr] items-center gap-[14px] text-small focus-visible:outline-none"
      onClick={press}
      {...spaceDoesNotClick}
    >
      <span className={`justify-self-end ${SIDE} text-ink-3`}>
        {t("onboarding.demo.yourShortcut")}
      </span>
      <KeysCell
        os={os}
        binding={shortcut}
        partial={partial}
        capturing={capturing}
      />
      <span
        className={`justify-self-start ${SIDE} text-ink-2 underline decoration-line underline-offset-[3px] transition-colors group-hover/keycaps:text-text group-hover/keycaps:decoration-current`}
      >
        {t(capturing ? "onboarding.demo.cancel" : "onboarding.demo.change")}
      </span>
    </button>
  );
};

/** Screen 4: an animated demo of hold and tap while the model downloads. */
export const Demo: FC<DemoProps> = ({
  progress,
  os,
  ready,
  needsDownload,
  downloadFailed,
  loadFailed,
  download,
  onRetry,
  onBack,
  onContinue,
}) => {
  const { t } = useTranslation();
  const { getSetting } = useSettings();
  const { languages, script, preview } = useOnboardingStore();
  const shortcut = getSetting("bindings")?.transcribe?.current_binding ?? "";
  const [still] = useState(prefersReducedMotion);
  const { scene, play, halt, clearStage } = useDemoLoop({
    languages,
    script,
    still,
  });

  // Normally on since Permissions; this covers a skipped screen (Windows,
  // Linux), so Change has shortcuts to change.
  useEffect(() => {
    if (!preview) commands.initializeShortcuts().catch(console.error);
  }, [preview]);

  const capture = useShortcutCapture("transcribe", os, {
    escapeCancels: true,
    inert: preview,
    onDone: () => play("hold"),
  });

  const pressShortcut = () => {
    if (capture.capturing) return capture.cancel();
    halt();
    clearStage(scene.chapter);
    capture.start().then((began) => began || play(scene.chapter));
  };

  const say = capture.capturing ? t(captureHintKey(capture.partial)) : null;

  const action = (
    <NextButton
      label={t("onboarding.demo.tryIt")}
      ready={ready}
      needsDownload={needsDownload}
      downloadFailed={downloadFailed}
      loadFailed={loadFailed}
      onNext={onContinue}
      onRetry={onRetry}
    />
  );

  return (
    <OnboardingShell
      progress={progress}
      onBack={onBack}
      hint={download}
      primary={action}
    >
      <ScreenMain
        header={
          <ScreenHeader
            title={t("onboarding.demo.title")}
            sub={
              <DemoSentence
                mode={scene.chapter}
                phrase={scene.phrase}
                say={say}
              />
            }
            subClassName="mt-[8px]! grid items-center justify-items-center"
          />
        }
      >
        <DemoLaptop
          scene={scene}
          os={os}
          shortcut={shortcut}
          still={still}
          dimmed={capture.capturing}
        />
        <ShortcutButton
          os={os}
          shortcut={shortcut}
          capturing={capture.capturing}
          partial={capture.partial}
          onPress={pressShortcut}
        />
      </ScreenMain>
    </OnboardingShell>
  );
};
