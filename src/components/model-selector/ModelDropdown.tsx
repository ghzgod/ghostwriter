import React from "react";
import { useTranslation } from "react-i18next";
import type { ModelInfo } from "@/bindings";
import {
  getTranslatedModelName,
  getTranslatedModelDescription,
} from "../../lib/utils/modelTranslation";

interface ModelDropdownProps {
  models: ModelInfo[];
  currentModelId: string;
  // A file is transcribing: show the models, but don't let them be picked.
  locked?: boolean;
  onModelSelect: (modelId: string) => void;
}

const ModelDropdown: React.FC<ModelDropdownProps> = ({
  models,
  currentModelId,
  locked = false,
  onModelSelect,
}) => {
  const { t } = useTranslation();
  const downloadedModels = models.filter((m) => m.is_downloaded);

  const handleModelClick = (modelId: string) => {
    if (locked) return;
    onModelSelect(modelId);
  };

  return (
    <div className="absolute bottom-full start-0 mb-2 w-64 max-h-[60vh] overflow-y-auto bg-group border border-line rounded-lg shadow-lg py-2 z-50">
      {locked && (
        <div className="px-3 pb-2 mb-1 text-xs text-text2 border-b border-line">
          {t("modelSelector.lockedWhileTranscribing")}
        </div>
      )}
      {downloadedModels.length > 0 ? (
        <div>
          {downloadedModels.map((model) => (
            <div
              key={model.id}
              onClick={() => handleModelClick(model.id)}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  handleModelClick(model.id);
                }
              }}
              tabIndex={locked ? -1 : 0}
              role="button"
              aria-disabled={locked}
              className={`w-full px-3 py-2 text-start transition-colors focus:outline-hidden ${
                locked
                  ? "opacity-50 cursor-not-allowed"
                  : "hover:bg-wash cursor-pointer"
              } ${
                currentModelId === model.id
                  ? "bg-logo-primary/10 text-accent-text"
                  : ""
              }`}
            >
              <div className="flex items-baseline justify-between gap-2">
                <div className="min-w-0">
                  <div className="text-sm text-text">
                    {getTranslatedModelName(model, t)}
                    {model.is_custom && (
                      <span
                        className={`ms-1.5 text-[11px] font-medium ${currentModelId === model.id ? "text-text" : "text-text2"}`}
                      >
                        {t("modelSelector.custom")}
                      </span>
                    )}
                    {model.supports_streaming && (
                      <span className="ms-1.5 text-[11px] font-medium text-accent-text">
                        {t("modelSelector.streaming")}
                      </span>
                    )}
                  </div>
                  <div
                    className={`text-xs italic pe-4 ${currentModelId === model.id ? "text-text" : "text-text2"}`}
                  >
                    {getTranslatedModelDescription(model, t)}
                  </div>
                </div>
                {currentModelId === model.id && (
                  <div
                    data-model-active
                    className="shrink-0 text-xs text-accent-text"
                  >
                    {t("modelSelector.active")}
                  </div>
                )}
              </div>
            </div>
          ))}
        </div>
      ) : (
        <div className="px-3 py-2 text-sm text-text2">
          {t("modelSelector.noModelsAvailable")}
        </div>
      )}
    </div>
  );
};

export default ModelDropdown;
