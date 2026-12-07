import { accuracyScore, speedScore } from "@/lib/models/score";
import type { CleanupModelInfo } from "@/bindings";

/**
 * The two 0-10 scores a cleanup model row shows. Accuracy maps the catalog's
 * percent error and speed maps the seconds it takes to clean 30 words, both
 * through the same curves the speech-model scores use, so a 8 means the same
 * thing on both pages.
 */
export const cleanupScores = (
  m: Pick<CleanupModelInfo, "accuracy_error_pct" | "ms_30_words">,
): { accuracy: number; speed: number } => ({
  accuracy: accuracyScore(m.accuracy_error_pct),
  speed: speedScore(m.ms_30_words / 1000),
});
