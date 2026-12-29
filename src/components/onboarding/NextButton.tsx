import { useEffect, useRef, useState, type FC } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "../ui/Button";

interface NextButtonProps {
  label: string;
  ready: boolean;
  /** What went wrong with the model; the button then tries that again. */
  downloadFailed: boolean;
  loadFailed: boolean;
  onNext: () => void;
  onRetry: () => void;
}

/** The way on from a screen that needs the model, or the retry in its place. A
 * load can fail with no click, so a slot that waits has room for "Try Again". */
export const NextButton: FC<NextButtonProps> = (props) => {
  const { t } = useTranslation();
  const again = t("common.tryAgain");
  const [waited] = useState(!props.ready);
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
          {props.loadFailed ? again : t("onboarding.download.retryDownload")}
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
      {waited && (
        <div aria-hidden="true" className="invisible h-0 overflow-hidden">
          <Button variant="primary" size="lg" disabled>
            {again}
          </Button>
        </div>
      )}
    </div>
  );
};
