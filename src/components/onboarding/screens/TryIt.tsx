import { useEffect, useRef, useState, type FC, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { useSettings } from "@/hooks/useSettings";
import type { CatalogModel } from "@/lib/models/catalog";
import type { OSType } from "@/lib/utils/keyboard";
import { Keycaps } from "../../shared/Keycaps";
import { TextLink } from "../../ui/TextLink";
import { Button } from "../../ui/Button";
import { useTryEngine } from "../useTryEngine";
import { useOnboardingStore } from "../onboardingStore";
import { TrayPanel, type TrayPanelStatus } from "../TrayPanel";
import { NextButton } from "../NextButton";
import { WindowBar } from "../WindowBar";
import { DesktopBar } from "../DesktopBar";
import { OnboardingShell, ScreenSub, ScreenTitle } from "../OnboardingShell";
import { useHighFive } from "./useHighFive";
import { guideLine } from "./tryGuideLine";
import { TryGlove } from "./TryGlove";
import { TryBubble } from "./TryBubble";
import "./tryit.css";

/** Where the flow goes from here; every callback belongs to the parent. */
interface Exits {
  onBack: () => void;
  onDone: () => void;
  onArrive: () => void;
  onUnfinish: () => void;
  /** Start a stopped download, or a load that failed, again. */
  onRetry: () => void;
  /** A take was too slow: go pick a faster model. */
  onChangeModel: () => void;
  /** Edit from All set's panel, then return here. */
  onEdit: (to: "welcome" | "model") => void;
}

interface TryItProps extends Exits {
  /** Open directly on All set. */
  finished: boolean;
  model: CatalogModel | undefined;
  os: OSType;
  progress: { index: number; count: number };
  /** The model is on disk and the one in use. */
  ready: boolean;
  /** Whether it is isn't known yet, for a moment. */
  checking: boolean;
  /** The model isn't on disk yet. */
  needsDownload: boolean;
  downloadFailed: boolean;
  /** It is on disk but couldn't be loaded. */
  loadFailed: boolean;
  /** Download status, shown in All set's panel while in progress. */
  download: ReactNode;
}

const BAR_STATE = {
  idle: "idle",
  listening: "recording",
  typing: "transcribing",
} as const;

/** Screen 5: the first real dictation into a note, ended by one hold and one tap. */
export const TryIt: FC<TryItProps> = (props) => {
  const { os, progress, finished, model, ready, download } = props;
  const { t, i18n } = useTranslation();
  const engine = useTryEngine({ os });
  const { languages, atLogin, set } = useOnboardingStore();
  const { refreshAudioDevices } = useSettings();
  const modelName = model?.name ?? "";

  const flow = useHighFive({
    os,
    finished,
    finale: engine.result.kind === "finale",
    dismissResult: engine.dismiss,
    onArrive: props.onArrive,
  });
  const { stage, how, after } = flow;
  const isMac = os === "macos";

  // The mic list is not loaded until onboarding ends; load it for the picker.
  const silent = engine.result.kind === "silent";
  useEffect(() => {
    if (silent) refreshAudioDevices();
  }, [silent, refreshAudioDevices]);

  const bubble = useRef<HTMLDivElement>(null);
  const [tip, setTip] = useState<{ x: number; y: number } | null>(null);
  const placeTip = (el: HTMLElement | null) => {
    const outer = bubble.current?.getBoundingClientRect();
    if (!el || !outer) return setTip(null);
    const keys = el.getBoundingClientRect();
    setTip({
      x: keys.left + keys.width / 2 - outer.left,
      y: keys.top - outer.top,
    });
  };

  const say = guideLine({
    t,
    os,
    engine,
    stage,
    how,
    moving: flow.moving,
    start: flow.start,
    placeTip,
  });
  const { capturing } = engine.capture;
  useEffect(() => setTip(null), [say.id, engine.phase, capturing]);

  const gloveMood = (() => {
    if (stage === "windup") return "windup";
    if (flow.moving) return "cheer";
    return engine.phase === "idle" ? say.mood : "listen";
  })();

  const seconds = (s: number) => {
    const digits = s < 10 ? 1 : 0;
    const value = new Intl.NumberFormat(i18n.language, {
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
    }).format(s);
    return t("onboarding.try.seconds", { value });
  };

  const { lessons } = engine;
  const finish = lessons.hold || lessons.tap ? "five" : "skip";
  let primary: ReactNode = null;
  // A model changed from here may still be on its way, as on the demo screen.
  if (after)
    primary = (
      <NextButton
        label={t("onboarding.done.finish")}
        ready={ready}
        needsDownload={props.needsDownload}
        downloadFailed={props.downloadFailed}
        loadFailed={props.loadFailed}
        onNext={props.onDone}
        onRetry={props.onRetry}
      />
    );
  else if (stage === "try" && engine.todo)
    primary = (
      <Button variant="outline" size="lg" onClick={() => flow.start(finish)}>
        {t(finish === "five" ? "onboarding.try.finish" : "onboarding.try.skip")}
      </Button>
    );

  const goBack = () => {
    if (stage === "set") {
      flow.reopen();
      props.onUnfinish();
    } else if (stage === "try") props.onBack();
  };

  // Short enough for one line; the pop-up about it says more.
  const modelStatus: TrayPanelStatus = props.loadFailed
    ? { tone: "warning", label: t("modelSelector.modelError") }
    : { tone: "busy", label: t("modelSelector.loadingGeneric") };

  const fade = flow.swapped ? "tm-swap" : "";

  return (
    <OnboardingShell
      progress={progress}
      primary={primary}
      hint={after ? t("onboarding.done.hint") : ""}
      onBack={stage === "set" || stage === "try" ? goBack : undefined}
    >
      <div className="tm-stage" data-stage={stage}>
        <ScreenTitle key={after ? "done" : "try"} className={fade}>
          {t(after ? "onboarding.done.title" : "onboarding.try.title")}
        </ScreenTitle>
        <ScreenSub key={after ? "done-sub" : "try-sub"} className={fade}>
          {after ? (
            <Trans
              i18nKey={
                isMac ? "onboarding.done.subMac" : "onboarding.done.subTray"
              }
              components={{
                keys: (
                  <Keycaps
                    size="line"
                    osType={os}
                    binding={engine.shortcut}
                    pressed={engine.keysDown}
                    className="tm-sub-keys"
                  />
                ),
              }}
            />
          ) : (
            t("onboarding.try.subtitle")
          )}
        </ScreenSub>
        <div
          ref={flow.screen}
          className="tm-screen"
          data-os={isMac ? "mac" : "win"}
        >
          <DesktopBar
            os={os}
            size="try"
            state={BAR_STATE[engine.phase]}
            trayRef={flow.tray}
            caught={flow.caught}
          />
          <div
            className="tm-window"
            onMouseDown={(ev) => {
              // A click anywhere in the window puts the cursor in the note.
              if (ev.target === engine.field.current) return;
              ev.preventDefault();
              engine.field.current?.focus();
            }}
          >
            <WindowBar size="lg" title={t("onboarding.demo.apps.notes")} />
            <div className="tm-sheet">
              <p className="tm-sheet-title">{t("onboarding.demo.noteTitle")}</p>
              <textarea
                ref={engine.field}
                className="tm-page"
                spellCheck={false}
                aria-label={t("onboarding.try.noteLabel")}
                placeholder={t("onboarding.try.placeholder")}
              />
            </div>
          </div>

          {stage !== "set" && (
            <div className="tm-guide">
              <TryGlove
                glove={flow.glove}
                mood={gloveMood}
                how={how}
                fived={flow.fived}
                fives={engine.fives}
                onPress={() =>
                  stage === "try" && !engine.todo
                    ? flow.start("five")
                    : engine.slap()
                }
              />
              <TryBubble
                say={say}
                bubble={bubble}
                tip={tip}
                leaving={stage === "five" || stage === "fly"}
                dimmed={engine.phase === "typing" && !engine.waiting}
              />
            </div>
          )}

          {stage === "set" && flow.tail != null && (
            <TrayPanel
              os={os}
              tailAt={flow.tail}
              ready={ready}
              atLogin={atLogin}
              download={download}
              checking={props.checking}
              status={ready || props.checking ? undefined : modelStatus}
              modelName={modelName}
              languages={languages}
              capture={engine.capture}
              shortcut={engine.shortcut}
              keysDown={engine.keysDown}
              onAtLogin={(on) => set({ atLogin: on })}
              onChangeModel={() => props.onEdit("model")}
              onChangeLanguages={() => props.onEdit("welcome")}
            />
          )}
        </div>
        {/* Always holds its height so the screen never jumps. */}
        <div className="tm-aside">
          {engine.slowWait != null && (
            <span>
              <Trans
                i18nKey="onboarding.try.slowLine"
                values={{ name: modelName, wait: seconds(engine.slowWait) }}
                components={{
                  faster: (
                    <TextLink
                      onClick={
                        after
                          ? () => props.onEdit("model")
                          : props.onChangeModel
                      }
                    />
                  ),
                }}
              />
            </span>
          )}
        </div>
      </div>
    </OnboardingShell>
  );
};
