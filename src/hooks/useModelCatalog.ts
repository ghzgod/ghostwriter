import { useMemo } from "react";
import type { ModelInfo } from "@/bindings";
import { useModelStore } from "@/stores/modelStore";
import {
  ALL_ASR,
  groupModels,
  picksFor,
  type CatalogModel,
} from "@/lib/models/catalog";
import { makeGrading } from "@/lib/models/grading";
import { repoIdOf } from "@/lib/models/retired";
import { useMachineTier } from "./useMachineTier";

/**
 * The app's models joined to the catalog by repo, with the picks, groups and
 * grades for these languages on this machine. Shared by onboarding and the
 * Models page. The curated models are `offered`; the rest of what the app can
 * download is `untested`.
 */
export const useModelCatalog = (languages: string[]) => {
  const tier = useMachineTier();
  const infos = useModelStore((s) => s.models);

  const infoByRepo = useMemo(() => {
    const map = new Map<string, ModelInfo>();
    for (const info of infos) {
      const repo = repoIdOf(info);
      if (repo && !info.is_custom && !map.has(repo)) map.set(repo, info);
    }
    return map;
  }, [infos]);

  const infoFor = (model: CatalogModel) => infoByRepo.get(model.repository);

  const known = useMemo(
    () => ALL_ASR.filter((m) => infoByRepo.has(m.repository)),
    [infoByRepo],
  );

  // Keyed by the codes: callers may pass a new array every render.
  const langsKey = languages.join();
  const langs = useMemo(
    () => (langsKey ? langsKey.split(",") : []),
    [langsKey],
  );

  const picks = useMemo(
    () => picksFor(langs, (m) => infoByRepo.has(m.repository), tier),
    [langs, infoByRepo, tier],
  );

  // Curated, and the pick for a language that no curated model hears well.
  const offered = useMemo(
    () => known.filter((m) => m.curated || picks.some((p) => p.model === m)),
    [known, picks],
  );

  const groups = useMemo(
    () => groupModels(langs, tier, offered, picks),
    [langs, tier, offered, picks],
  );

  // Everything else the app can download, for the full list.
  const untested = useMemo(() => {
    const rest = known.filter((m) => !offered.includes(m));
    const { others, partial } = groupModels(langs, tier, rest, []);
    return [...others, ...partial];
  }, [langs, tier, known, offered]);

  const grading = useMemo(
    () => makeGrading(langs, tier, picks),
    [langs, tier, picks],
  );

  /** A catalog model for a ModelInfo id (the backend's), if there is one. */
  const catalogFor = (infoId: string): CatalogModel | undefined =>
    known.find((m) => infoByRepo.get(m.repository)?.id === infoId);

  /** The model with a catalog id, offered for these languages or not. */
  const modelFor = (id: string | null): CatalogModel | undefined =>
    known.find((m) => m.id === id);

  return {
    tier,
    known,
    offered,
    untested,
    picks,
    groups,
    grading,
    infoFor,
    catalogFor,
    modelFor,
  };
};
