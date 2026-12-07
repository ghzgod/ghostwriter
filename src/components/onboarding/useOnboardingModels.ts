import { useOnboardingStore } from "./onboardingStore";
import { useModelCatalog } from "@/hooks/useModelCatalog";
import { useModelStore } from "@/stores/modelStore";
import * as downloads from "@/lib/models/downloadState";
import type { CatalogModel } from "@/lib/models/catalog";

export type DownloadState = downloads.DownloadState;

/** Catalog models for the chosen languages, plus onboarding-specific download tracking. */
export const useOnboardingModels = (languages: string[]) => {
  const catalog = useModelCatalog(languages.length > 0 ? languages : ["en"]);
  const store = {
    downloadProgress: useModelStore((s) => s.downloadProgress),
    verifyingModels: useModelStore((s) => s.verifyingModels),
    downloadingModels: useModelStore((s) => s.downloadingModels),
    models: useModelStore((s) => s.models),
  };
  const fetchModel = useModelStore((s) => s.downloadModel);
  const stoppedId = useOnboardingStore((s) =>
    s.downloadFailed ? s.downloadId : null,
  );

  const downloadState = (model: CatalogModel | undefined): DownloadState => {
    const info = model ? catalog.infoFor(model) : undefined;
    if (!model || !info) return { state: "none" };
    const reported = downloads.downloadStateOf(store, info.id);
    const stopped = reported.state === "none" && model.id === stoppedId;
    return stopped ? { state: "failed" } : reported;
  };

  const startDownload = async (model: CatalogModel) => {
    const info = catalog.infoFor(model);
    if (!info) return;
    useOnboardingStore.getState().set({ downloadFailed: false });
    const succeeded = await fetchModel(info.id);
    const onDisk = useModelStore
      .getState()
      .models.some((m) => m.id === info.id && m.is_downloaded);
    const stillWanted = useOnboardingStore.getState().downloadId === model.id;
    if (!succeeded && !onDisk && stillWanted)
      useOnboardingStore.getState().set({ downloadFailed: true });
  };

  return { ...catalog, downloadState, startDownload };
};
