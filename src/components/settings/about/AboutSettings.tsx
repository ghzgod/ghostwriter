import React, { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { getVersion } from "@tauri-apps/api/app";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Button } from "../../ui/Button";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { SettingContainer } from "../../ui/SettingContainer";
import { AppDataDirectory } from "../AppDataDirectory";
import { GhostIcon } from "../../icons/GhostIcon";
import { LogDirectory } from "../debug";
import { useBugReportStore } from "@/stores/bugReportStore";

const GGML_LICENSE_URL = "https://github.com/ggml-org/ggml/blob/master/LICENSE";

export const AboutSettings: React.FC = () => {
  const { t } = useTranslation();
  const [version, setVersion] = useState("");
  const openBugReport = useBugReportStore((s) => s.setOpen);

  useEffect(() => {
    const fetchVersion = async () => {
      try {
        const appVersion = await getVersion();
        setVersion(appVersion);
      } catch (error) {
        console.error("Failed to get app version:", error);
      }
    };

    fetchVersion();
  }, []);

  return (
    <SettingsPage title={t("settings.about.title")} hideTitle>
      <div className="flex flex-col items-center pt-6 pb-2">
        <GhostIcon width={96} height={96} className="mb-2" />
        {/* eslint-disable-next-line i18next/no-literal-string */}
        <b className="text-xl font-semibold">Ghostwriter</b>
        {/* Directly under the name; the line keeps its height while the version loads. */}
        <span
          data-testid="app-version"
          className="mt-0.5 h-[14px] text-xs leading-[14px] text-text2 tabular-nums"
          title={t("settings.about.version.description")}
        >
          {version && `${t("settings.about.version.title")} ${version}`}
        </span>
      </div>

      <SettingsGroup>
        <AppDataDirectory grouped={true} />
        <LogDirectory grouped={true} />
        <SettingContainer
          title={t("settings.about.reportBug.title")}
          description={t("settings.about.reportBug.description")}
          descriptionMode="inline"
          grouped={true}
        >
          <Button
            variant="secondary"
            size="sm"
            onClick={() => openBugReport(true)}
          >
            {t("bugReport.title")}
          </Button>
        </SettingContainer>
      </SettingsGroup>

      <SettingsGroup title={t("settings.about.acknowledgments.title")}>
        <SettingContainer
          title={t("settings.about.acknowledgments.ggml.title")}
          description={t("settings.about.acknowledgments.ggml.details")}
          descriptionMode="inline"
          grouped={true}
        >
          <Button
            variant="secondary"
            size="sm"
            onClick={() => openUrl(GGML_LICENSE_URL).catch(console.error)}
          >
            {t("settings.about.acknowledgments.ggml.licenses")}
          </Button>
        </SettingContainer>
      </SettingsGroup>
    </SettingsPage>
  );
};
