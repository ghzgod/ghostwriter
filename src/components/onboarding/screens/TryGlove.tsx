import type { FC, RefObject } from "react";
import { useTranslation } from "react-i18next";
import { Mascot } from "../../shared/Mascot";
import type { How } from "./useHighFive";
import type { Mood } from "./tryGuideLine";

interface Props {
  glove: RefObject<HTMLButtonElement>;
  mood: Mood;
  how: How;
  /** The glove is mid high five, so it slaps as the finale. */
  fived: boolean;
  fives: number;
  onPress: () => void;
}

const SPARKS = ["M30 22V6", "M40 26l10-10", "M20 26 10 16"];
const BURST_BOX =
  "pointer-events-none absolute start-1/2 -top-[22px] -ms-[20px] animate-burst opacity-0";

/** Three short strokes fanning out of the glove's top edge. */
const Burst: FC = () => (
  <span className={BURST_BOX} aria-hidden="true">
    <svg
      width={40}
      height={40}
      viewBox="0 0 60 60"
      fill="none"
      strokeLinecap="round"
      strokeWidth={4}
      className="block stroke-background-ui"
    >
      {SPARKS.map((d) => (
        <path key={d} d={d} />
      ))}
    </svg>
  </span>
);

/** Ghostwriter's glove: a slap on click, a high five at the end. */
export const TryGlove: FC<Props> = ({
  glove,
  mood,
  how,
  fived,
  fives,
  onPress,
}) => {
  const { t } = useTranslation();
  const slapped = fived || fives > 0;
  return (
    <button
      ref={glove}
      type="button"
      className="tm-glove"
      data-mood={mood}
      data-how={how}
      aria-label={t("onboarding.done.highFiveLabel")}
      onMouseDown={(ev) => ev.preventDefault()}
      onClick={onPress}
    >
      <span className="tm-pose">
        <Mascot
          key={fived ? "finale" : fives}
          size={88}
          animation={slapped ? "slap" : "wave"}
        />
      </span>
      {slapped && <Burst key={fived ? "burst-finale" : `burst-${fives}`} />}
    </button>
  );
};
