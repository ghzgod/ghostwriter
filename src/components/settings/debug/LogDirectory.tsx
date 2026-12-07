import React from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { SettingContainer } from "../../ui/SettingContainer";
import { PathDisplay } from "../../ui/PathDisplay";

interface LogDirectoryProps {
  grouped?: boolean;
}

export const LogDirectory: React.FC<LogDirectoryProps> = ({
  grouped = false,
}) => {
  const { t } = useTranslation();

  const handleOpen = async () => {
    try {
      await commands.openLogDir();
    } catch (openError) {
      console.error("Failed to open log directory:", openError);
    }
  };

  return (
    <SettingContainer
      title={t("settings.debug.logDirectory.title")}
      description={t("settings.debug.logDirectory.description")}
      descriptionMode="inline"
      grouped={grouped}
    >
      <PathDisplay
        onOpen={handleOpen}
        label={t("settings.debug.logDirectory.showLabel")}
      />
    </SettingContainer>
  );
};
