import React from "react";
import { useTranslation } from "react-i18next";
import { Eye } from "lucide-react";
import { commands, type UnsureCardPosition as CardPosition } from "@/bindings";
import { Dropdown } from "../ui/Dropdown";
import { IconButton } from "../ui/IconButton";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";

/** Where the Uncertain Words question card appears, with a button to see it. */
export const UnsureCardPosition: React.FC<SettingRowProps> = ({
  descriptionMode = "inline",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting } = useSettings();
  const position = getSetting("unsure_card_position") ?? "screen_middle";
  const options: { value: CardPosition; label: string }[] = [
    {
      value: "screen_middle",
      label: t("settings.dictionary.askPositionMiddle"),
    },
    {
      value: "by_recording_pill",
      label: t("settings.dictionary.askPositionPill"),
    },
    { value: "where_left", label: t("settings.dictionary.askPositionLeft") },
    {
      value: "in_place_of_pill",
      label: t("settings.dictionary.askPositionInPill"),
    },
  ];

  return (
    <SettingContainer
      settingKeys={["unsure_card_position"]}
      title={t("settings.dictionary.askCardPosition")}
      description={t("settings.dictionary.askCardPositionHint")}
      descriptionMode={descriptionMode}
      grouped={grouped}
      control="free"
    >
      {/* Usable while the feature is off: the sample is how a person sees the
          card before turning it on, and it pastes nothing. */}
      <div className="flex items-center gap-2">
        <IconButton
          title={t("settings.dictionary.askShowSample")}
          onClick={() => void commands.showSampleUnsureQuestion()}
        >
          <Eye size={16} />
        </IconButton>
        <Dropdown
          options={options}
          selectedValue={position}
          onSelect={(value) =>
            void updateSetting("unsure_card_position", value as CardPosition)
          }
        />
      </div>
    </SettingContainer>
  );
};
