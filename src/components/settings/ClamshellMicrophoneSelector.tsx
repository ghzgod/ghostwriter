import React, { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { DeviceDropdown } from "./DeviceDropdown";

export const ClamshellMicrophoneSelector: React.FC<SettingRowProps> =
  React.memo(({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const [isLaptop, setIsLaptop] = useState<boolean>(false);

    useEffect(() => {
      const checkIsLaptop = async () => {
        try {
          const result = await commands.isLaptop();
          if (result.status === "ok") {
            setIsLaptop(result.data);
          } else {
            setIsLaptop(false);
          }
        } catch (error) {
          console.error("Failed to check if device is laptop:", error);
          setIsLaptop(false);
        }
      };

      checkIsLaptop();
    }, []);

    // Only render on laptops
    if (!isLaptop) {
      return null;
    }

    return (
      <SettingContainer
        settingKeys={["clamshell_microphone"]}
        title={t("settings.debug.clamshellMicrophone.title")}
        description={t("settings.debug.clamshellMicrophone.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      >
        <DeviceDropdown
          settingKey="clamshell_microphone"
          kind="input"
          loadingLabel={t("common.loading")}
          placeholder={t("settings.sound.microphone.placeholder")}
        />
      </SettingContainer>
    );
  });

ClamshellMicrophoneSelector.displayName = "ClamshellMicrophoneSelector";
