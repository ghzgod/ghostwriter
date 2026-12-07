import React from "react";
import { LanguageSelector } from "../LanguageSelector";
import { TranslateToEnglish } from "../TranslateToEnglish";
import { useModelStore } from "../../../stores/modelStore";
import type { ModelInfo } from "@/bindings";

/** The rows a model adds to Speech: its language and translation settings. */
export const ModelSettingsCard: React.FC = () => {
  const { currentModel, models } = useModelStore();

  const currentModelInfo = models.find((m: ModelInfo) => m.id === currentModel);

  const showLanguageSelector =
    currentModelInfo?.supports_language_selection ?? false;
  const supportsTranslation = currentModelInfo?.supports_translation ?? false;

  if (!currentModel || !currentModelInfo) return null;

  return (
    <>
      {showLanguageSelector && (
        <LanguageSelector
          descriptionMode="tooltip"
          grouped={true}
          modelId={currentModelInfo.id}
          supportedLanguages={currentModelInfo.supported_languages}
        />
      )}
      {supportsTranslation && (
        <TranslateToEnglish descriptionMode="tooltip" grouped={true} />
      )}
    </>
  );
};

/** The name of the model in use, or empty when none is picked. */
export const useCurrentModelName = (): string => {
  const { currentModel, models } = useModelStore();
  return models.find((m: ModelInfo) => m.id === currentModel)?.name ?? "";
};
