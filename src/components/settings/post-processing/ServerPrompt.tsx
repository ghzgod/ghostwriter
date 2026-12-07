import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { Button } from "@/components/ui/Button";
import { SettingsGroup } from "@/components/ui/SettingsGroup";
import { Textarea } from "@/components/ui/Textarea";
import { useSettings } from "@/hooks/useSettings";
import { useApply } from "./useApply";

/** Instructions for your own server: one editable text, blank means the built-in ones. */
export const ServerPrompt: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting } = useSettings();
  const apply = useApply();
  const saved = getSetting("cleanup_prompt") ?? "";
  const [draft, setDraft] = useState(saved);
  useEffect(() => setDraft(saved), [saved]);

  return (
    <SettingsGroup title={t("settings.cleanup.prompt.title")}>
      <div className="flex flex-col gap-2 px-4 py-3">
        <Textarea
          variant="compact"
          className="w-full"
          aria-label={t("settings.cleanup.prompt.text")}
          placeholder={t("settings.cleanup.prompt.builtInPlaceholder")}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
        />
        <div className="flex justify-end gap-2">
          <Button
            variant="secondary"
            disabled={saved === ""}
            onClick={() =>
              void apply(commands.changeCleanupPromptSetting(null))
            }
          >
            {t("settings.cleanup.prompt.useBuiltIn")}
          </Button>
          <Button
            variant="primary"
            disabled={draft === saved}
            onClick={() =>
              void apply(commands.changeCleanupPromptSetting(draft))
            }
          >
            {t("settings.cleanup.prompt.save")}
          </Button>
        </div>
      </div>
    </SettingsGroup>
  );
};
