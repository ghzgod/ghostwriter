import React from "react";
import type { SettingRowProps } from "@/components/ui/SettingContainer";
import { useTranslation } from "react-i18next";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { useSettings } from "../../hooks/useSettings";

export const ClipboardHandlingSetting: React.FC<SettingRowProps> = React.memo(
  ({ grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const noEntry = getSetting("paste_method") === "none";
    const copyOnly = noEntry && getSetting("history_retention") === "off";
    const enabled = getSetting("clipboard_handling") === "copy_to_clipboard";

    return (
      <ToggleSwitch
        settingKeys={["clipboard_handling"]}
        checked={enabled}
        onChange={(checked) =>
          updateSetting(
            "clipboard_handling",
            checked ? "copy_to_clipboard" : "dont_modify",
          )
        }
        isUpdating={isUpdating("clipboard_handling")}
        label={t(
          !noEntry
            ? "settings.general.keepClipboardCopy.label"
            : copyOnly
              ? "settings.typing.copyOnly"
              : "settings.history.copyToClipboard",
        )}
        description={t(
          noEntry
            ? "settings.typing.copyOnlyDescription"
            : "settings.general.keepClipboardCopy.description",
        )}
        grouped={grouped}
      />
    );
  },
);
