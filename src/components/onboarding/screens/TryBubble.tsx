import type { FC, ReactNode, RefObject } from "react";
import { useTranslation } from "react-i18next";
import { EasedSize } from "./EasedSize";
import type { Say } from "./tryGuideLine";

interface Props {
  bubble: RefObject<HTMLDivElement>;
  say: Say;
  tip: { x: number; y: number } | null;
  /** Typing without a noticeable wait: the line shows dimmed. */
  dimmed: boolean;
  leaving: boolean;
}

/** The second line under a bubble's headline, when it has one. */
const SubLine: FC<{ say: Say }> = ({ say }) => {
  if (say.shape === "instruction") return null;
  const className = say.id === "ask" ? "tm-say-sub tm-ask" : "tm-say-sub";
  const node: ReactNode = say.sub;
  return (
    <div key={`sub:${say.id}`} className={className}>
      {node}
    </div>
  );
};

/** The speech bubble beside the glove. */
export const TryBubble: FC<Props> = ({ bubble, say, tip, dimmed, leaving }) => {
  const { t } = useTranslation();
  return (
    <div
      ref={bubble}
      data-shape={say.shape}
      role="status"
      aria-live="polite"
      className={`tm-bubble${leaving ? " tm-leaving" : ""}`}
    >
      <EasedSize>
        <div data-dim={dimmed || undefined} className="tm-say">
          <p className="tm-say-line" key={`line:${say.id}`}>
            {say.line}
          </p>
          <SubLine say={say} />
        </div>
      </EasedSize>
      {tip ? (
        <span
          className="tm-tip"
          style={{ left: tip.x, top: tip.y }}
          aria-hidden="true"
        >
          {t("onboarding.demo.change")}
        </span>
      ) : null}
    </div>
  );
};
