import { useEffect, useRef, useState, type FC } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "../ui/Button";

interface NextButtonProps {
  label: string;
  ready: boolean;
  /** The model isn't on disk yet. */
  needsDownload: boolean;
  /** What went wrong with the model; the button then tries that again. */
  downloadFailed: boolean;
  loadFailed: boolean;
  onNext: () => void;
  onRetry: () => void;
}

/** The way on from a screen that needs the model, or the retry in its place. A
 * load can fail and a download can stop with no click, so there is room for
 * those buttons all along. */
export const NextButton: FC<NextButtonProps> = (props) => {
  const { t } = useTranslation();
  const again = t("common.tryAgain");
  const downloadAgain = t("onboarding.download.retryDownload");
  // The room stays once the model is there, or the page would move then.
  const [hadDownload] = useState(props.needsDownload);
  const isRetry = props.downloadFailed || props.loadFailed;

  // A press on "Try Again" ends with that button gone. Whoever used the keyboard
  // goes on from the button that takes its place.
  const slot = useRef<HTMLDivElement>(null);
  const tookFocus = useRef(false);
  const canPress = isRetry || props.ready;
  useEffect(() => {
    if (!canPress || !tookFocus.current) return;
    tookFocus.current = false;
    if (document.activeElement === document.body)
      slot.current?.querySelector("button")?.focus();
  }, [canPress]);
  const retry = () => {
    tookFocus.current = !!slot.current?.contains(document.activeElement);
    props.onRetry();
  };

  return (
    <div ref={slot} className="grid justify-items-end">
      {isRetry ? (
        <Button key="retry" variant="primary" size="lg" onClick={retry}>
          {props.loadFailed ? again : downloadAgain}
        </Button>
      ) : (
        <Button
          key="next"
          variant="primary"
          size="lg"
          disabled={!props.ready}
          onClick={props.onNext}
        >
          {props.label}
        </Button>
      )}
      {(hadDownload ? [again, downloadAgain] : [again]).map((text) => (
        <div
          key={text}
          aria-hidden="true"
          className="invisible h-0 overflow-hidden"
        >
          <Button variant="primary" size="lg" disabled>
            {text}
          </Button>
        </div>
      ))}
    </div>
  );
};
