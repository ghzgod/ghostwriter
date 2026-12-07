import React, { useEffect, useRef, useState } from "react";
import { useSettings } from "@/hooks/useSettings";
import { useModelStore } from "@/stores/modelStore";
import { Model } from "./screens/Model";
import { Permissions } from "./screens/Permissions";
import { downloadPick } from "./downloadPick";
import { clearOnboardingProgress, useOnboardingStore } from "./onboardingStore";
import { useOnboardingModels } from "./useOnboardingModels";
import { usePermissions } from "./usePermissions";

/** Onboarding screens that come back later: a revoked permission, a retired model. */

export const ReturningPermissions: React.FC<{ onComplete: () => void }> = ({
  onComplete,
}) => {
  const permissions = usePermissions(false);
  return permissions.checked ? (
    <Permissions permissions={permissions} onContinue={onComplete} />
  ) : null;
};

interface ReplaceModelProps {
  onBack: () => void;
  /** Runs once the replacement is downloaded and selected. */
  onComplete: () => void;
}

/** Starts the replacement flow from the languages saved in settings. */
const useSeedFromSettings = () => {
  const { settings } = useSettings();
  useEffect(() => {
    const { reset, set } = useOnboardingStore.getState();
    reset(false);
    const saved = settings?.spoken_languages;
    set({
      downloadId: null,
      extraModelId: null,
      modelId: null,
      ...(saved?.length ? { languages: saved } : null),
    });
    // Arrival only: later settings changes must not restart the pick.
  }, []);
};

/** Selects the downloaded model once, and again only after a new pick. */
const useAdoptWhenReady = (
  info: { id: string } | undefined,
  ready: boolean,
  onAdopted: () => void,
) => {
  const adopt = useModelStore((s) => s.selectModel);
  const spent = useRef(false);
  const [pickCount, setPickCount] = useState(0);

  useEffect(() => {
    if (spent.current || !info || !ready) return;
    spent.current = true;
    void adopt(info.id).then((ok) => {
      if (!ok) return;
      clearOnboardingProgress();
      onAdopted();
    });
  }, [info, ready, pickCount, adopt, onAdopted]);

  return () => {
    spent.current = false;
    setPickCount((n) => n + 1);
  };
};

export const ReplaceModel: React.FC<ReplaceModelProps> = ({
  onBack,
  onComplete,
}) => {
  useSeedFromSettings();
  const flow = useOnboardingStore();
  const models = useOnboardingModels(flow.languages);
  const target = models.offered.find((m) => m.id === flow.downloadId);
  const rearm = useAdoptWhenReady(
    target && models.infoFor(target),
    models.downloadState(target).state === "ready",
    onComplete,
  );

  const choose = (id: string) => {
    if (!downloadPick(models, id, flow.downloadId)) return;
    rearm();
    flow.set({ downloadId: id, modelId: id });
  };

  return <Model models={models} onBack={onBack} onChoose={choose} />;
};
