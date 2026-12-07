/**
 * The menu bar icon, drawn from src-tauri/resources/tray/*_on_*.png: the ghost
 * with its waveform face (idle), a red recording dot biting into its shoulder
 * (recording) or three dots in place of the waveform (transcribing). The body
 * follows currentColor like a macOS template image.
 */
type TrayIconState = "idle" | "recording" | "transcribing";

/** Everything below the head: straight sides, three feet on a wavy hem. */
const HEM =
  "V56.4C55.9 58.6 54.2 59.8 52 59.8C47.6 59.8 45.4 52.3 40.4 52.3C35.4 52.3 33.2 59.8 29.9 59.8C26.6 59.8 24.4 52.3 19.4 52.3C14.4 52.3 12.2 59.8 7.8 59.8C5.6 59.8 3.9 58.6 3.9 56.4Z";

/** Half-dome head. */
const BODY = `M3.9 28A26 21 0 0 1 55.9 28${HEM}`;

/** The same head with a 12.8 radius bite out of the right shoulder, where the recording dot sits. */
const BITTEN_BODY = `M3.9 28A26 21 0 0 1 41.3 9.13A12.8 12.8 0 0 0 55.28 23.44A26 21 0 0 1 55.9 28${HEM}`;

/** One vertical pill, 5 wide: x centre, top and bottom edge. */
const bar = (cx: number, top: number, bottom: number) =>
  `M${cx - 2.5} ${top + 2.5}a2.5 2.5 0 0 1 5 0V${bottom - 2.5}a2.5 2.5 0 0 1-5 0Z`;

const WAVE = [
  bar(14.7, 31, 42),
  bar(22.3, 27, 46),
  bar(29.9, 23, 50),
  bar(37.5, 27, 46),
  bar(45.1, 31, 42),
].join("");

/** A dot of radius 3.2 centred on (cx, 36.5). */
const dot = (cx: number) =>
  `M${cx - 3.2} 36.5a3.2 3.2 0 1 0 6.4 0a3.2 3.2 0 1 0-6.4 0Z`;

const DOTS = [dot(21.4), dot(29.9), dot(38.4)].join("");

const PATHS: Record<TrayIconState, string> = {
  idle: BODY + WAVE,
  recording: BITTEN_BODY + WAVE,
  transcribing: BODY + DOTS,
};

const TrayIcon = ({
  state,
  size,
}: {
  state: TrayIconState;
  size: number | string;
}) => (
  <svg
    width={size}
    height={size}
    viewBox="0 0 64 64"
    className="fill-current"
    xmlns="http://www.w3.org/2000/svg"
  >
    <path fillRule="evenodd" d={PATHS[state]} />
    {state === "recording" && (
      <circle cx="54" cy="10.7" r="8.5" fill="#ff3b30" />
    )}
  </svg>
);

export default TrayIcon;
