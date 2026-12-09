import React, { useId } from "react";

export const GHOST =
  "M268 486C268 337 369 239 512 239C655 239 756 337 756 486L756 687C756 735 715 754 680 723L632 681Q608 659 584 681L543 719Q512 748 481 719L440 681Q416 659 392 681L344 723C309 754 268 735 268 687Z";
export const WAVE =
  "M372 482v60M442 446v132M512 406v212M582 446v132M652 482v60";

interface GhostProps {
  className?: string;
  width?: number | string;
  height?: number | string;
}

/**
 * The app icon: a sheet ghost whose face is a five-bar voice waveform, on a
 * tile. Tile and ghost follow the App Icon setting, the wave the accent
 * (`--icon-*` in theme.css). `appIcon.ts` draws the same icon for the Dock.
 */
export const GhostIcon: React.FC<GhostProps> = ({
  className,
  width = 24,
  height = 24,
}) => {
  const id = useId();
  return (
    <svg
      width={width}
      height={height}
      viewBox="0 0 1024 1024"
      className={className}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={`${id}-sheen`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#fff" stopOpacity=".22" />
          <stop offset="1" stopColor="#fff" stopOpacity="0" />
        </linearGradient>
        <linearGradient id={`${id}-shade`} x1="0" y1="0" x2="0" y2="1">
          <stop offset=".55" stopColor="#000" stopOpacity="0" />
          <stop offset="1" stopColor="#000" stopOpacity=".1" />
        </linearGradient>
      </defs>
      <rect width="1024" height="1024" rx="230" fill="var(--icon-tile)" />
      <rect width="1024" height="1024" rx="230" fill={`url(#${id}-sheen)`} />
      <rect
        x="2"
        y="2"
        width="1020"
        height="1020"
        rx="228"
        fill="none"
        stroke="#fff"
        strokeOpacity=".14"
        strokeWidth="4"
      />
      <g transform="translate(512 520) scale(1.22) translate(-512 -494)">
        <path d={GHOST} transform="translate(0 24)" fill="#000" opacity=".18" />
        <path d={GHOST} fill="var(--icon-ghost)" />
        <path d={GHOST} fill={`url(#${id}-shade)`} />
        <path
          d={WAVE}
          stroke="var(--icon-wave)"
          strokeWidth="42"
          strokeLinecap="round"
          fill="none"
        />
      </g>
    </svg>
  );
};

/** One-colour ghost with the waveform knocked out: follows `currentColor`. */
export const GhostGlyph: React.FC<GhostProps> = ({
  className,
  width = 24,
  height = 24,
}) => {
  const id = useId();
  return (
    <svg
      width={width}
      height={height}
      viewBox="248 222 528 528"
      className={className}
      fill="currentColor"
      aria-hidden="true"
    >
      <mask
        id={`${id}-cut`}
        maskUnits="userSpaceOnUse"
        x="0"
        y="0"
        width="1024"
        height="1024"
      >
        <rect width="1024" height="1024" fill="#fff" />
        <path d={WAVE} stroke="#000" strokeWidth="46" strokeLinecap="round" />
      </mask>
      <path d={GHOST} mask={`url(#${id}-cut)`} />
    </svg>
  );
};
