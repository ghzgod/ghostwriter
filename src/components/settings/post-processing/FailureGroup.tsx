import React from "react";
import { useTranslation } from "react-i18next";
import { commands, type CleanupFallback } from "@/bindings";
import { Dropdown } from "@/components/ui/Dropdown";
import { SettingContainer } from "@/components/ui/SettingContainer";
import { SettingsGroup } from "@/components/ui/SettingsGroup";
import { ToggleSwitch } from "@/components/ui/ToggleSwitch";
import { useSettings } from "@/hooks/useSettings";
import { useApply } from "./useApply";

/** The time limits the backend accepts; anything else resets to 10. */
const LIMITS = [3, 5, 10, 20, 30, 60];
const FALLBACKS: CleanupFallback[] = ["type_uncleaned", "type_nothing"];

/** What happens when cleanup takes too long or fails. */
export const FailureGroup: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting } = useSettings();
  const apply = useApply();
  const limit = getSetting("cleanup_time_limit_secs") ?? 10;
  const dynamicWait = getSetting("cleanup_dynamic_wait") ?? true;
  const fallback = getSetting("cleanup_fallback") ?? "type_uncleaned";

  return (
    <SettingsGroup title={t("settings.cleanup.fail.title")}>
      <SettingContainer
        settingKeys={["cleanup_time_limit_secs"]}
        title={t("settings.cleanup.fail.waitUpTo")}
        description=""
        descriptionMode="inline"
        grouped
      >
        <Dropdown
          options={LIMITS.map((s) => ({
            value: String(s),
            label: t("settings.cleanup.fail.seconds", { count: s }),
          }))}
          selectedValue={String(limit)}
          onSelect={(v) =>
            void apply(commands.changeCleanupTimeLimitSetting(Number(v)))
          }
        />
      </SettingContainer>
      <ToggleSwitch
        grouped
        settingKeys={["cleanup_dynamic_wait"]}
        checked={dynamicWait}
        onChange={(v) =>
          void apply(commands.changeCleanupDynamicWaitSetting(v))
        }
        label={t("settings.cleanup.fail.dynamicWait")}
        description={t("settings.cleanup.fail.dynamicWaitDescription")}
        descriptionMode="inline"
      />
      <SettingContainer
        settingKeys={["cleanup_fallback"]}
        title={t("settings.cleanup.fail.whatToType")}
        description=""
        descriptionMode="inline"
        grouped
      >
        <Dropdown
          options={FALLBACKS.map((f) => ({
            value: f,
            label: t(`settings.cleanup.fail.${f}`),
          }))}
          selectedValue={fallback}
          onSelect={(v) =>
            void apply(
              commands.changeCleanupFallbackSetting(v as CleanupFallback),
            )
          }
        />
      </SettingContainer>
    </SettingsGroup>
  );
};
