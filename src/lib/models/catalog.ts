/**
 * Errors, speeds and picks from the bundled model catalog (the same catalog as
 * src-tauri/src/catalog/catalog.json).
 */
import {
  catalog,
  languageIdentity,
  modelMatchesLanguage,
  type CatalogModel,
  type MachineTier,
} from "@/lib/models/core";

export type { CatalogModel, MachineTier };

const M = catalog.methodology;

/** Every speech model, curated or not. */
export const ALL_ASR: CatalogModel[] = catalog.models.filter(
  (m) => m.role === "asr",
);

/** Measured word (or character) error for one language, in percent. */
export const errorFor = (
  model: CatalogModel,
  language: string,
): number | undefined =>
  catalog.data.results[model.id]?.accuracy[languageIdentity(language)]?.error;

/**
 * Max error % per grade (F beyond D). Keep in sync with the package's
 * ACCURACY_CEILINGS, which it doesn't export.
 */
export const GRADE_CEILINGS = { A: 5, B: 10, C: 20, D: 30 } as const;

/** Seconds after a 30-second dictation, on this machine's tier. */
const waitFor = (model: CatalogModel, tier: MachineTier): number | undefined =>
  catalog.modelWaitSeconds(model, tier);

/** Several languages: the geometric mean of their errors. */
export const geoMean = (xs: number[]) =>
  Math.exp(xs.reduce((a, x) => a + Math.log(x), 0) / xs.length);

/** No model hears this language well (under 20% errors). */
export const isWeakLanguage = (language: string): boolean => {
  const errors = ALL_ASR.filter((m) => modelMatchesLanguage(m, language))
    .map((m) => errorFor(m, language))
    .filter((e): e is number => e != null);
  return !errors.length || Math.min(...errors) >= M.maxLanguageErrorPercent;
};

/** This model hears the language, but gets 20% of its words wrong or more. */
export const isWeakIn = (model: CatalogModel, language: string): boolean =>
  modelMatchesLanguage(model, language) &&
  (errorFor(model, language) ?? NaN) >= M.maxLanguageErrorPercent;

/* ---------------- the picks ---------------- */

/** Recommended, Faster, More accurate: always in this order. */
export type PickRole = "pick" | "faster" | "accurate";
const ROLE_ORDER: PickRole[] = ["pick", "faster", "accurate"];

interface ModelPick {
  model: CatalogModel;
  role: PickRole;
}

// A model the package gives several roles shows the strongest: Recommended,
// then Faster (true against Recommended), then More accurate.
const PACKAGE_ROLES = [
  ["best", "pick"],
  ["fast", "faster"],
  ["accurate", "accurate"],
] as const;

/** Points of error a faster model may add and still count as nearly as accurate. */
const NEARLY_AS_ACCURATE = 1.5;

/** The average error over these languages; NaN when one is unmeasured. */
const meanError = (model: CatalogModel, languages: string[]): number =>
  geoMean(languages.map((l) => errorFor(model, l) ?? NaN));

type Recommended = ReturnType<typeof catalog.recommendModels>;

/** How good a recommendation is: under 20% errors, under 30%, worse, none. */
const standing = (found: Recommended): number =>
  ["eligible", "experimental"].indexOf(found[0]?.status ?? "") + 1 ||
  (found.length ? 3 : 4);

/**
 * The package's picks from the curated models, or from all of them where the
 * curated ones hear these languages badly or not at all. When no model hears
 * every language, the one that the fewest models hear is left out.
 */
const recommendFor = (
  languages: string[],
  models: CatalogModel[],
): Recommended => {
  const curated = catalog.recommendModels(
    models.filter((m) => m.curated),
    languages,
  );
  if (standing(curated) === 1) return curated;
  const all = catalog.recommendModels(models, languages);
  const found = standing(all) < standing(curated) ? all : curated;
  if (found.length || languages.length < 2) return found;
  const hearing = (l: string) =>
    models.filter((m) => modelMatchesLanguage(m, l)).length;
  const rarest = languages.reduce((a, b) => (hearing(b) < hearing(a) ? b : a));
  return recommendFor(
    languages.filter((l) => l !== rarest),
    models,
  );
};

/**
 * The picks for these languages, one per model, limited to `offered`.
 * The package puts accuracy first; here the faster model is the recommended
 * one when it is nearly as accurate, for computers without a strong GPU, and
 * a more accurate one comes second. The package judges speed without a GPU,
 * so what is no faster on this `tier` is not offered as faster.
 */
export const picksFor = (
  languages: string[],
  offered: (model: CatalogModel) => boolean,
  tier: MachineTier = "accelerated",
): ModelPick[] => {
  const picks = recommendFor(languages, ALL_ASR.filter(offered))
    .map((r) => {
      const role = PACKAGE_ROLES.find(([p]) => r.roles.includes(p))?.[1];
      return role ? { model: r.model, role } : null;
    })
    .filter((p): p is ModelPick => p !== null)
    .sort((a, b) => ROLE_ORDER.indexOf(a.role) - ROLE_ORDER.indexOf(b.role));
  const of = (role: PickRole) => picks.find((p) => p.role === role)?.model;
  const best = of("pick");
  const faster = of("faster");
  if (!best || !faster) return picks;
  const wait = (m: CatalogModel) => waitFor(m, tier) ?? NaN;
  if (wait(faster) >= wait(best))
    return picks.filter((p) => p.role !== "faster");
  const heard = languages.filter((l) => modelMatchesLanguage(best, l));
  const added = meanError(faster, heard) - meanError(best, heard);
  // Unmeasured (NaN) compares as false, and nothing changes.
  if (!(added <= NEARLY_AS_ACCURATE)) return picks;
  const accurate = [best, of("accurate")].find(
    (m) => m && meanError(m, heard) < meanError(faster, heard),
  );
  return [
    { model: faster, role: "pick" },
    ...(accurate ? [{ model: accurate, role: "accurate" as const }] : []),
  ];
};

/** Usable models for these languages, ordered by the package's overall cost on this tier. */
const rankFor = (
  languages: string[],
  tier: MachineTier,
  models: CatalogModel[],
): Map<string, number> => {
  const scored = models
    .map((model) => {
      if (!languages.every((l) => modelMatchesLanguage(model, l))) return null;
      const errors = languages.map((l) => errorFor(model, l));
      if (errors.some((e) => e == null)) return null;
      const wait = waitFor(model, tier);
      if (wait == null) return null;
      const error = geoMean(errors as number[]);
      return {
        model,
        worst: Math.max(...(errors as number[])),
        cost: error + M.waitWeight * Math.max(0, wait - M.freeWaitSeconds),
      };
    })
    .filter((s) => s !== null);
  const eligible = scored.filter((s) => s.worst <= M.maxLanguageErrorPercent);
  const pool = (eligible.length ? eligible : scored).sort(
    (a, b) => a.cost - b.cost,
  );
  return new Map(pool.map((s, i) => [s.model.id, i]));
};

/* ---------------- the full list ---------------- */

export interface ModelRow {
  model: CatalogModel;
  /** Its role when it's one of the picks. */
  role: PickRole | null;
  /** Your languages it doesn't speak. */
  missing: string[];
  /** Average error over your languages, when every one is measured. */
  error: number | null;
  wait: number | undefined;
}

interface ModelGroups {
  /** The picks, in order. */
  picks: ModelRow[];
  /** The rest that speak every one of your languages, best value first. */
  others: ModelRow[];
  /** Models missing one of your languages: fewest missing, then accuracy. */
  partial: ModelRow[];
}

export const groupModels = (
  languages: string[],
  tier: MachineTier,
  models: CatalogModel[],
  picks: ModelPick[],
): ModelGroups => {
  const roles = new Map(picks.map((p) => [p.model.id, p.role]));
  const rank = rankFor(languages, tier, models);
  const rows: ModelRow[] = models.map((model) => {
    const errors = languages.map((l) => errorFor(model, l));
    return {
      model,
      role: roles.get(model.id) ?? null,
      missing: languages.filter((l) => !modelMatchesLanguage(model, l)),
      error: errors.every((e) => e != null)
        ? geoMean(errors as number[])
        : null,
      wait: waitFor(model, tier),
    };
  });
  const score = (r: ModelRow) => rank.get(r.model.id) ?? 100 + (r.error ?? 99);
  return {
    picks: picks
      .map((p) => rows.find((r) => r.model.id === p.model.id))
      .filter((r): r is ModelRow => !!r),
    others: rows
      .filter((r) => !r.role && !r.missing.length)
      .sort((a, b) => score(a) - score(b)),
    partial: rows
      .filter((r) => !r.role && r.missing.length)
      .sort(
        (a, b) =>
          a.missing.length - b.missing.length ||
          (a.error ?? 99) - (b.error ?? 99),
      ),
  };
};

/* ---------------- speed on this computer (Try it) ---------------- */

/** Slower than the overall pick's budget; takes under 5 s aren't judged. */
export const isTooSlow = (speechSeconds: number, waitSeconds: number) =>
  speechSeconds >= 5 &&
  speechSeconds / Math.max(waitSeconds, 0.05) <
    M.dictationSeconds / M.overallMaxWaitSeconds;
