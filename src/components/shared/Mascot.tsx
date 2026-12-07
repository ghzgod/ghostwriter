import React from "react";
import { GhostIcon } from "../icons/GhostIcon";

interface MascotProps {
  /** Height in px. */
  size: number;
  /** Rise once on arrival, or pulse (re-key it to play again). */
  animation?: "wave" | "slap" | null;
}

/** Ghostwriter's ghost mark, optionally animated. */
export const Mascot: React.FC<MascotProps> = ({ size, animation = null }) => (
  <span
    style={{ width: size, height: size }}
    className={`relative block select-none ${animation === "wave" ? "animate-rise" : animation === "slap" ? "animate-fade" : ""}`}
  >
    <GhostIcon width={size} height={size} />
  </span>
);
