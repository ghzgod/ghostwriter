import React from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { SettingContainer } from "@/components/ui/SettingContainer";
import { SettingsGroup } from "@/components/ui/SettingsGroup";
import { useSettings } from "@/hooks/useSettings";
import { CommitField } from "./CommitField";
import { ModelField } from "./ModelField";
import { useApply } from "./useApply";

/** Runs on "Your own server": address, key and model of an OpenAI-style server. */
export const ServerGroup: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting } = useSettings();
  const apply = useApply();
  const url = getSetting("cleanup_server_url") ?? "";
  const key = getSetting("cleanup_server_api_key") ?? "";
  const model = getSetting("cleanup_server_model") ?? "";

  const fetchModels = async () => {
    const r = await commands.fetchCleanupServerModels();
    if (r.status === "error") throw new Error(r.error);
    return r.data;
  };

  return (
    <div>
      <SettingsGroup title={t("settings.cleanup.server.title")}>
        <SettingContainer
          title={t("settings.cleanup.address")}
          description={t("settings.cleanup.addressDescription")}
          grouped
          control="free"
        >
          <CommitField
            value={url}
            label={t("settings.cleanup.address")}
            placeholder="http://localhost:8080/v1"
            onCommit={(v) =>
              void apply(commands.changeCleanupServerUrlSetting(v))
            }
          />
        </SettingContainer>
        <SettingContainer
          title={t("settings.cleanup.apiKey")}
          description={t("settings.cleanup.apiKeyDescription")}
          grouped
          control="free"
        >
          <CommitField
            secret
            value={key}
            label={t("settings.cleanup.apiKey")}
            placeholder={t("settings.cleanup.server.keyPlaceholder")}
            onCommit={(v) =>
              void apply(commands.changeCleanupServerApiKeySetting(v))
            }
          />
        </SettingContainer>
        <ModelField
          value={model}
          fetchKey={`${url}|${key}`}
          fetchModels={fetchModels}
          onCommit={(v) =>
            void apply(commands.changeCleanupServerModelSetting(v))
          }
        />
      </SettingsGroup>
      {url.trim() !== "" && (
        <p className="mt-2 ms-4 text-xs text-text2 text-balance">
          {t("settings.cleanup.server.sent")}{" "}
          {t("settings.cleanup.server.fallback")}
        </p>
      )}
    </div>
  );
};
