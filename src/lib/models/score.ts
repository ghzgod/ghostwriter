/**
 * Scores out of 10 for accuracy and speed. The four bands share their edges
 * with the old letter grades (A under 5% error, B under 10, C under 20) and the
 * speed cutoffs (2, 3.5, 7.5, 20 s), so the tooltips' meaning texts still
 * describe each band.
 */

export type GradeLetter = "A" | "B" | "C" | "D" | "F" | "none";

/** The wait cutoffs, in seconds: four steps under 2s, three under 3.5s, ... */
export const SPEED_CUTOFFS = [2, 3.5, 7.5, 20];

export type Band = "good" | "fair" | "weak" | "poor";

/** [input, score] points, input ascending, score descending. */
type Curve = readonly (readonly [number, number])[];

const ACCURACY_CURVE: Curve = [
  [0, 10],
  [5, 8],
  [10, 6],
  [20, 4],
  [30, 2],
  [50, 0],
];

const SPEED_CURVE: Curve = [
  [0, 10],
  [2, 8],
  [3.5, 6],
  [7.5, 4],
  [20, 2],
  [40, 0],
];

const oneDecimal = (x: number) => Math.round(x * 10) / 10;

const along = (curve: Curve, x: number): number => {
  if (!(x > curve[0][0])) return curve[0][1];
  for (let i = 1; i < curve.length; i++) {
    const [x1, y1] = curve[i];
    if (x <= x1) {
      const [x0, y0] = curve[i - 1];
      return oneDecimal(y0 + ((y1 - y0) * (x - x0)) / (x1 - x0));
    }
  }
  return curve[curve.length - 1][1];
};

/** The score for an error in percent. */
export const accuracyScore = (errorPercent: number): number =>
  along(ACCURACY_CURVE, errorPercent);

/** The score for a wait in seconds after a 30-second dictation. */
export const speedScore = (waitSeconds: number): number =>
  along(SPEED_CURVE, waitSeconds);

export const band = (score: number): Band =>
  score >= 8 ? "good" : score >= 6 ? "fair" : score >= 4 ? "weak" : "poor";

/** Filled dots out of five. */
export const dots = (score: number): number => Math.round(score / 2);

/** The old letter this accuracy score sits in, for the meaning texts. */
export const letterFor = (score: number): Exclude<GradeLetter, "none"> =>
  score >= 8
    ? "A"
    : score >= 6
      ? "B"
      : score >= 4
        ? "C"
        : score >= 2
          ? "D"
          : "F";

/** The old speed level (0 to 4) this speed score sits in. */
export const speedLevelFor = (score: number): number =>
  score >= 8 ? 4 : score >= 6 ? 3 : score >= 4 ? 2 : score >= 2 ? 1 : 0;
