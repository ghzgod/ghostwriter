import React from "react";
import { useTranslation } from "react-i18next";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { RestoreDefaults } from "../../ui/RestoreDefaults";
import { ShowOverlay } from "../ShowOverlay";
import { UnsureCardPosition } from "../UnsureCardPosition";
import { ThemeSelector } from "../ThemeSelector";
import { AppIconColor } from "../AppIconColor";
import { ShowTrayIcon } from "../ShowTrayIcon";

/** How Ghostwriter looks: the Ghost Bar, the question card and the app itself. */
export const AppearanceSettings: React.FC = () => {
  const { t } = useTranslation();

  return (
    <SettingsPage title={t("sidebar.appearance")}>
      <SettingsGroup title={t("settings.appearance.ghostBar")}>
        <ShowOverlay descriptionMode="tooltip" grouped={true} />
      </SettingsGroup>
      <SettingsGroup title={t("settings.dictionary.askTitle")}>
        <UnsureCardPosition descriptionMode="inline" grouped={true} />
      </SettingsGroup>
      <SettingsGroup title={t("settings.advanced.groups.app")}>
        <ThemeSelector descriptionMode="tooltip" grouped={true} />
        <AppIconColor descriptionMode="tooltip" grouped={true} />
        <ShowTrayIcon descriptionMode="tooltip" grouped={true} />
      </SettingsGroup>
      <RestoreDefaults />
    </SettingsPage>
  );
};
