import {
  catalog,
  languageIdentity,
  modelMatchesLanguage,
  type CatalogModel,
} from "@/lib/models/core";
import { GRADE_CEILINGS } from "./catalog";

/** What the measurements can't tell: who a model was made for. */
export type Purpose = "medical" | "meetings" | "taiwan";
const PURPOSES: Record<string, Purpose> = {
  medasr: "medical",
  "multitalker-parakeet-streaming-0.6b-v1": "meetings",
  "Breeze-ASR-25": "taiwan",
};

/** How it runs with no graphics card; null in between, or when untimed. */
export type WithoutGpu = "fast" | "slow" | null;

export interface Strengths {
  /** The languages it hears best (under 10% errors), the user's own first. */
  goodFor: string[];
  /** The one language it hears, when there's only one. */
  only: string | null;
  purpose: Purpose | null;
  withoutGpu: WithoutGpu;
  /** Its license rules out commercial use. */
  nonCommercial: boolean;
}

/** How many languages a row names: with a third, the line is cut short. */
const NAMED = 2;

/**
 * What a model is good at, worked out from its test results, so every model in
 * the catalog can say so and a new one needs no text written for it.
 */
export const strengthsOf = (
  model: CatalogModel,
  langs: string[],
): Strengths => {
  const mine = new Set(langs.map(languageIdentity));
  const heard = new Set(model.languages.map(languageIdentity));
  const measured = Object.entries(
    catalog.data.results[model.id]?.accuracy ?? {},
  );
  const goodFor = measured
    .filter(
      ([l, cell]) =>
        cell.error < GRADE_CEILINGS.B && modelMatchesLanguage(model, l),
    )
    .sort(
      ([a, x], [b, y]) =>
        Number(mine.has(b)) - Number(mine.has(a)) || x.error - y.error,
    )
    .slice(0, NAMED)
    .map(([l]) => l);
  const wait = catalog.modelWaitSeconds(model, "cpu");
  const { fastCpuMaxWaitSeconds, accurateMaxWaitSeconds } = catalog.methodology;
  return {
    goodFor,
    only: heard.size === 1 ? [...heard][0] : null,
    purpose: PURPOSES[model.id] ?? null,
    withoutGpu:
      wait == null
        ? null
        : wait <= fastCpuMaxWaitSeconds
          ? "fast"
          : wait > accurateMaxWaitSeconds
            ? "slow"
            : null,
    nonCommercial: /-nc(-|$)/i.test(model.license),
  };
};
