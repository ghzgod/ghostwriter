import React from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { SettingContainer } from "../../ui/SettingContainer";
import { PathDisplay } from "../../ui/PathDisplay";
import { openOrNotify } from "@/lib/utils/openFolder";

interface LogDirectoryProps {
  grouped?: boolean;
}

export const LogDirectory: React.FC<LogDirectoryProps> = ({
  grouped = false,
}) => {
  const { t } = useTranslation();

  const handleOpen = () => openOrNotify(commands.openLogDir);

  return (
    <SettingContainer
      title={t("settings.debug.logDirectory.title")}
      description={t("settings.debug.logDirectory.description")}
      grouped={grouped}
    >
      <PathDisplay
        onOpen={handleOpen}
        label={t("settings.debug.logDirectory.openLabel")}
      />
    </SettingContainer>
  );
};
