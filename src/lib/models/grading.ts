import {
  catalog,
  modelMatchesLanguage,
  type CatalogModel,
  type MachineTier,
} from "@/lib/models/core";
import { errorFor, geoMean, isWeakIn, type PickRole } from "./catalog";
import { accuracyScore, speedScore } from "./score";

/**
 * Scores models for the user's languages on this machine's tier. Shared by
 * onboarding and the Models page; models without a catalog entry are unscored.
 */
export interface Grading {
  langs: string[];
  tier: MachineTier;
  roleOf: (m: CatalogModel | undefined) => PickRole | null;
  /** Accuracy out of 10 in one language; null when unmeasured. */
  accuracy: (m: CatalogModel | undefined, language: string) => number | null;
  /** Accuracy out of 10 over all your languages; null when any is unmeasured. */
  overallAccuracy: (m: CatalogModel | undefined) => number | null;
  /** Average error in percent over your languages; null when any is unmeasured. */
  error: (m: CatalogModel | undefined) => number | null;
  /** Speed out of 10 on this tier; null when untimed. */
  speed: (m: CatalogModel | undefined) => number | null;
  /** Seconds after a 30-second dictation on this tier. */
  wait: (m: CatalogModel | undefined) => number | undefined;
  /** Your languages it doesn't hear. */
  missing: (m: CatalogModel | undefined) => string[];
  /** Your languages it hears but often gets wrong. */
  weak: (m: CatalogModel | undefined) => string[];
}

export const makeGrading = (
  langs: string[],
  tier: MachineTier,
  picks: { model: CatalogModel; role: PickRole }[],
): Grading => {
  const roles = new Map(picks.map((p) => [p.model.id, p.role]));
  const missing = (m: CatalogModel | undefined) =>
    m ? langs.filter((l) => !modelMatchesLanguage(m, l)) : [];
  return {
    langs,
    tier,
    roleOf: (m) => (m && roles.get(m.id)) ?? null,
    accuracy: (m, l) => {
      const error = m ? errorFor(m, l) : undefined;
      return error == null ? null : accuracyScore(error);
    },
    overallAccuracy: (m) => {
      const error = m ? averageError(m, langs) : null;
      return error == null ? null : accuracyScore(error);
    },
    error: (m) => (m ? averageError(m, langs) : null),
    speed: (m) => {
      const wait = m ? catalog.modelWaitSeconds(m, tier) : undefined;
      return wait == null ? null : speedScore(wait);
    },
    wait: (m) => (m ? catalog.modelWaitSeconds(m, tier) : undefined),
    missing,
    weak: (m) => (m ? langs.filter((l) => isWeakIn(m, l)) : []),
  };
};

/** The average error over these languages, when every one is measured. */
export const averageError = (
  m: CatalogModel,
  langs: string[],
): number | null => {
  const errors = langs.map((l) => errorFor(m, l));
  return errors.every((e) => e != null) ? geoMean(errors as number[]) : null;
};
