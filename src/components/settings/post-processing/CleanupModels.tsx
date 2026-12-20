import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link2 } from "lucide-react";
import { SettingsGroup } from "@/components/ui/SettingsGroup";
import { AddFromHuggingFace } from "@/components/shared/AddFromHuggingFace";
import { CleanupModelRow } from "./CleanupModelRow";
import { ScoreHeads } from "../models/ScoreHeads";
import { useCleanupModels } from "./useCleanupModels";

/** The built-in cleanup models: scores, download, make default, delete. */
export const CleanupModels: React.FC = () => {
  const { t } = useTranslation();
  const c = useCleanupModels();
  const [hfOpen, setHfOpen] = useState(false);
  const hasModels = (c.models ?? []).length > 0;
  if (!hasModels) return null;
  return (
    <div>
      <SettingsGroup
        title={t("settings.cleanup.models.title")}
        actions={<ScoreHeads note={t("settings.cleanup.models.note")} />}
        rowsHandleOff
      >
        {(c.models ?? []).map((m) => (
          <CleanupModelRow
            key={m.id}
            model={m}
            percent={c.progress[m.id]}
            checking={!!c.checking[m.id]}
            onDownload={() => c.download(m.id)}
            onCancel={() => c.cancel(m.id)}
            onDelete={() => c.remove(m.id)}
            onMakeDefault={() => c.makeDefault(m.id)}
          />
        ))}
        <button
          type="button"
          onClick={() => setHfOpen(true)}
          data-row-size="1"
          className="row-1 flex w-full cursor-pointer items-center gap-2 px-4 text-start transition-colors duration-150 hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:-outline-offset-2 focus-visible:outline-accent"
        >
          <Link2
            className="size-4 flex-none text-text2"
            strokeWidth={1.75}
            aria-hidden="true"
          />
          <span className="min-w-0 flex-1 truncate">
            {t("hfLink.addAction")}
          </span>
        </button>
      </SettingsGroup>
      <AddFromHuggingFace
        kind="cleanup"
        open={hfOpen}
        onOpenChange={setHfOpen}
        onAdded={(id) => c.download(id)}
      />
    </div>
  );
};
