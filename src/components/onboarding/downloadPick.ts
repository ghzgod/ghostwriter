import { useModelStore } from "@/stores/modelStore";
import type { useOnboardingModels } from "./useOnboardingModels";

type Models = ReturnType<typeof useOnboardingModels>;

/**
 * Switch the download to `id`: stop the previous pick if it is mid-download,
 * then start this one unless its files are already there (or it failed and
 * this is a retry). Returns false for a model the app does not offer.
 */
export const downloadPick = (
  models: Models,
  id: string,
  previousId: string | null,
): boolean => {
  const find = (wanted: string | null) =>
    models.offered.find((m) => m.id === wanted);
  const chosen = find(id);
  const chosenInfo = chosen && models.infoFor(chosen);
  if (!chosen || !chosenInfo) return false;

  const before = find(previousId);
  const beforeInfo = before && models.infoFor(before);
  const supersedes = beforeInfo && beforeInfo.id !== chosenInfo.id;
  if (supersedes && models.downloadState(before).state === "downloading")
    useModelStore.getState().cancelDownload(beforeInfo.id);

  const isRetry = models.downloadState(chosen).state === "failed";
  const needsFiles = !chosenInfo.is_downloaded;
  if (needsFiles && (previousId !== id || isRetry))
    models.startDownload(chosen);
  return true;
};
