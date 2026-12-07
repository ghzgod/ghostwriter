import React from "react";
import { useTranslation } from "react-i18next";
import { band, dots, type Band } from "@/lib/models/score";

const BAND_TEXT: Record<Band, string> = {
  good: "text-score-good",
  fair: "text-score-fair",
  weak: "text-score-weak",
  poor: "text-score-poor",
};

const BAND_DOT: Record<Band, string> = {
  good: "bg-score-good",
  fair: "bg-score-fair",
  weak: "bg-score-weak",
  poor: "bg-score-poor",
};

interface ScoreProps {
  /** Out of 10; null when unmeasured ("Not Rated"). */
  score: number | null;
  /** The model doesn't hear the language: "-" instead of a number. */
  unsupported?: boolean;
  /** Smaller dots, for table rows. */
  compact?: boolean;
  /** On the accent-filled (selected or default) row: white instead of the band color. */
  onAccent?: boolean;
  /** Just the number, in the score's band color (green 8+, orange 4 to 7.9, red under 4). */
  plain?: boolean;
  className?: string;
}

/** Five dots and a number, dots in the score's band color, number in the text color. */
export const Score: React.FC<ScoreProps> = ({
  score,
  unsupported = false,
  compact = false,
  onAccent = false,
  plain = false,
  className = "",
}) => {
  const { t, i18n } = useTranslation();
  const known = score != null && !unsupported;
  const filled = known ? dots(score) : 0;
  const tone = known ? band(score) : null;
  const text = unsupported
    ? "-"
    : score == null
      ? t("settings.models.notRated")
      : score.toLocaleString(i18n.language, {
          minimumFractionDigits: 1,
          maximumFractionDigits: 1,
        });
  const fill = onAccent ? "bg-on-accent" : tone ? BAND_DOT[tone] : "";
  const empty = onAccent ? "bg-on-accent/35" : "bg-score-empty";
  const numberTone = onAccent
    ? "text-on-accent"
    : tone
      ? "text-text"
      : "text-muted";
  // No measurement: say so in words, never a bare mark.
  if (score == null && !unsupported) {
    return (
      <span
        className={`inline-block flex-none whitespace-nowrap text-center text-[11px] leading-[14px] text-muted ${className}`}
      >
        {text}
      </span>
    );
  }
  if (plain) {
    return (
      <b
        className={`inline-block flex-none text-center text-[12px] leading-[16px] tabular-nums ${known ? "font-[650]" : "font-normal"} ${
          known && tone ? BAND_TEXT[tone] : "text-muted"
        } ${className}`}
      >
        {text}
      </b>
    );
  }
  return (
    <span
      className={`inline-flex flex-none items-center ${compact ? "gap-[6px]" : "gap-[8px]"} ${className}`}
    >
      <span
        aria-hidden="true"
        className={`inline-flex ${compact ? "gap-[2px]" : "gap-[3px]"}`}
      >
        {[0, 1, 2, 3, 4].map((i) => (
          <i
            key={i}
            className={`rounded-full ${compact ? "size-[6px]" : "size-[7px]"} ${i < filled ? fill : empty}`}
          />
        ))}
      </span>
      <b
        className={`${compact ? "w-[24px]" : "w-[28px]"} text-end text-[12px] leading-[16px] tabular-nums ${known || onAccent ? "font-[650]" : "font-normal"} ${numberTone}`}
      >
        {text}
      </b>
    </span>
  );
};
