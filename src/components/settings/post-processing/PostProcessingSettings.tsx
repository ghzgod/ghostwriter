import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  commands,
  type CleanupModelInfo,
  type CleanupPower,
  type CleanupRunsOn,
} from "@/bindings";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Dropdown } from "@/components/ui/Dropdown";
import { SettingContainer } from "@/components/ui/SettingContainer";
import {
  RowsOffContext,
  SettingsGroup,
  SettingsPage,
} from "@/components/ui/SettingsGroup";
import { ToggleSwitch } from "@/components/ui/ToggleSwitch";
import { useSettings } from "@/hooks/useSettings";
import { RestoreDefaults } from "@/components/ui/RestoreDefaults";
import { formatBytes } from "@/lib/utils/format";
import { notify } from "@/stores/noticeStore";
import { usePageDataStore } from "@/stores/pageDataStore";
import { CleanupModels } from "./CleanupModels";
import { FailureGroup } from "./FailureGroup";
import { ProviderGroup } from "./ProviderGroup";
import { ProviderPrompts } from "./ProviderPrompts";
import { ServerGroup } from "./ServerGroup";
import { ServerPrompt } from "./ServerPrompt";
import { TestRow } from "./TestRow";
import { useApply } from "./useApply";

const RUNS_ON: CleanupRunsOn[] = ["built_in", "own_server", "provider"];
const POWER: CleanupPower[] = ["any", "plugged_in", "battery"];

/** The Proofreading page: on or off, where it runs, how it is told what to do, and what happens on failure. */
export const PostProcessingSettings: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const apply = useApply();
  const enabled = getSetting("post_process_enabled") ?? false;
  const runsOn = getSetting("cleanup_runs_on") ?? "built_in";
  const power = getSetting("cleanup_power") ?? "any";
  // A desktop has nothing to choose, so the power row shows on a laptop only.
  // Read at startup, so the row is there from the page's first frame.
  const hasBattery = usePageDataStore((s) => s.power?.has_battery ?? false);
  const loadPower = usePageDataStore((s) => s.loadPower);
  useEffect(() => {
    void loadPower();
  }, [loadPower]);
  // The default model, while the user is being asked to download it.
  const [asking, setAsking] = useState<CleanupModelInfo | null>(null);
  // Off: the groups stay in place with dimmed rows that can't be touched, so nothing shifts.

  // Turning cleanup on with the built-in model and nothing downloaded asks
  // first: a model is a big download the user should agree to.
  const toggle = async (on: boolean) => {
    if (on && runsOn === "built_in") {
      try {
        const models = await commands.getCleanupModels();
        const fallback = models.find((m) => m.is_default);
        if (fallback && !models.some((m) => m.downloaded || m.downloading)) {
          setAsking(fallback);
          return;
        }
      } catch (e) {
        console.error("Failed to load the cleanup models:", e);
      }
    }
    void updateSetting("post_process_enabled", on);
  };

  const download = async () => {
    const model = asking;
    setAsking(null);
    if (!model) return;
    if (!(await updateSetting("post_process_enabled", true))) return;
    const r = await commands.downloadCleanupModel(model.id);
    if (r.status === "error" && r.error) notify({ title: r.error });
  };

  return (
    <SettingsPage title={t("sidebar.postProcessing")}>
      <SettingsGroup title={t("settings.cleanup.engineTitle")}>
        <ToggleSwitch
          grouped
          settingKeys={["post_process_enabled"]}
          checked={enabled}
          onChange={(v) => void toggle(v)}
          isUpdating={isUpdating("post_process_enabled")}
          label={t("settings.cleanup.enable.label")}
          description={t("settings.cleanup.enable.description")}
        />
        <SettingContainer
          settingKeys={["cleanup_runs_on"]}
          title={t("settings.cleanup.runsOn.label")}
          description={t("settings.cleanup.runsOn.description")}
          grouped
          disabled={!enabled}
        >
          <Dropdown
            disabled={!enabled}
            options={RUNS_ON.map((r) => ({
              value: r,
              label: t(`settings.cleanup.runsOn.${r}`),
            }))}
            selectedValue={runsOn}
            onSelect={(v) =>
              void apply(
                commands.changeCleanupRunsOnSetting(v as CleanupRunsOn),
              )
            }
          />
        </SettingContainer>
        {runsOn === "built_in" && hasBattery && (
          <SettingContainer
            settingKeys={["cleanup_power"]}
            title={t("settings.cleanup.power.label")}
            description={t("settings.cleanup.power.description")}
            grouped
            disabled={!enabled}
          >
            <Dropdown
              disabled={!enabled}
              options={POWER.map((p) => ({
                value: p,
                label: t(`settings.cleanup.power.${p}`),
              }))}
              selectedValue={power}
              onSelect={(v) =>
                void apply(
                  commands.changeCleanupPowerSetting(v as CleanupPower),
                )
              }
            />
          </SettingContainer>
        )}
      </SettingsGroup>
      <RowsOffContext.Provider value={!enabled}>
        <div className="flex flex-col gap-5">
          {runsOn === "built_in" && <CleanupModels />}
          {runsOn === "provider" && <ProviderGroup />}
          {runsOn === "own_server" && <ServerGroup />}
          {runsOn === "provider" && <ProviderPrompts />}
          {runsOn === "own_server" && <ServerPrompt />}
          <SettingsGroup title={t("settings.cleanup.test.title")} rowsHandleOff>
            <TestRow disabled={!enabled} />
          </SettingsGroup>
          <FailureGroup />
        </div>
      </RowsOffContext.Provider>
      <Dialog
        open={asking !== null}
        title={t("settings.cleanup.download.title")}
        closeLabel={t("common.close")}
        onOpenChange={(open) => {
          if (!open) setAsking(null);
        }}
        footer={
          <>
            <Button variant="secondary" onClick={() => setAsking(null)}>
              {t("settings.models.cancel")}
            </Button>
            <Button variant="primary" onClick={() => void download()}>
              {t("settings.models.downloadAction")}
            </Button>
          </>
        }
      >
        {asking && (
          <p className="text-sm text-text2">
            {t("settings.cleanup.download.body", {
              name: asking.name,
              size: formatBytes(asking.size),
            })}
          </p>
        )}
      </Dialog>
      <RestoreDefaults />
    </SettingsPage>
  );
};
