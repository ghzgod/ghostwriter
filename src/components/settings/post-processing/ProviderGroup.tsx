import React from "react";
import { useTranslation } from "react-i18next";
import { commands, type PostProcessApiFormat } from "@/bindings";
import { Dropdown } from "@/components/ui/Dropdown";
import { SettingContainer } from "@/components/ui/SettingContainer";
import { SettingsGroup } from "@/components/ui/SettingsGroup";
import { useSettings } from "@/hooks/useSettings";
import { CommitField } from "./CommitField";
import { ModelField } from "./ModelField";
import { useApply } from "./useApply";

/** Runs on "Online service": the post_process_* provider, key, address and model. */
export const ProviderGroup: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting } = useSettings();
  const apply = useApply();

  const providers = getSetting("post_process_providers") ?? [];
  const id = getSetting("post_process_provider_id") ?? providers[0]?.id ?? "";
  const provider = providers.find((p) => p.id === id);
  const editable = provider?.allow_base_url_edit ?? false;
  const apiKey = getSetting("post_process_api_keys")?.[id] ?? "";
  const model = getSetting("post_process_models")?.[id] ?? "";
  const format = provider?.api_format ?? "openai";

  const fetchModels = async () => {
    const r = await commands.fetchPostProcessModels(id);
    if (r.status === "error") throw new Error(r.error);
    return r.data;
  };

  return (
    <div>
      <SettingsGroup title={t("settings.cleanup.service.title")}>
        <SettingContainer
          title={t("settings.cleanup.service.provider")}
          description={t("settings.cleanup.service.providerDescription")}
          grouped
        >
          <Dropdown
            options={providers.map((p) => ({ value: p.id, label: p.label }))}
            selectedValue={id || null}
            onSelect={(v) => void apply(commands.setPostProcessProvider(v))}
          />
        </SettingContainer>
        {editable && (
          <SettingContainer
            title={t("settings.cleanup.address")}
            description={t("settings.cleanup.addressDescription")}
            grouped
            control="free"
          >
            <CommitField
              value={provider?.base_url ?? ""}
              label={t("settings.cleanup.address")}
              placeholder="http://localhost:8080/v1"
              onCommit={(v) =>
                void apply(commands.changePostProcessBaseUrlSetting(id, v))
              }
            />
          </SettingContainer>
        )}
        {editable && (
          <SettingContainer
            title={t("settings.cleanup.speaks")}
            description={t("settings.cleanup.speaksDescription")}
            grouped
          >
            <Dropdown
              options={[
                {
                  value: "openai",
                  label: t("settings.cleanup.format.openai"),
                },
                {
                  value: "anthropic",
                  label: t("settings.cleanup.format.anthropic"),
                },
              ]}
              selectedValue={format}
              onSelect={(v) =>
                void apply(
                  commands.changePostProcessApiFormatSetting(
                    id,
                    v as PostProcessApiFormat,
                  ),
                )
              }
            />
          </SettingContainer>
        )}
        <SettingContainer
          title={t("settings.cleanup.apiKey")}
          description={t("settings.cleanup.apiKeyDescription")}
          grouped
          control="free"
        >
          <CommitField
            key={id}
            secret
            value={apiKey}
            label={t("settings.cleanup.apiKey")}
            placeholder={t("settings.cleanup.service.keyPlaceholder")}
            onCommit={(v) =>
              void apply(commands.changePostProcessApiKeySetting(id, v))
            }
          />
        </SettingContainer>
        <ModelField
          value={model}
          fetchKey={`${id}|${apiKey}|${provider?.base_url ?? ""}|${format}`}
          fetchModels={fetchModels}
          onCommit={(v) =>
            void apply(commands.changePostProcessModelSetting(id, v))
          }
        />
      </SettingsGroup>
      {provider && (
        <p className="mt-2 ms-4 text-xs text-text2 text-balance">
          {editable
            ? t("settings.cleanup.service.sentCustom")
            : t("settings.cleanup.service.sent", { name: provider.label })}
        </p>
      )}
    </div>
  );
};
