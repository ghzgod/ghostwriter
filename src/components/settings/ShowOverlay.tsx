import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { GhostBarAppearance } from "./GhostBarAppearance";
import { useSettings } from "../../hooks/useSettings";
import { commands, type OverlayPosition, type OverlayStyle } from "@/bindings";

export const ShowOverlay: React.FC<SettingRowProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();
    const [notchAvailable, setNotchAvailable] = useState(false);

    useEffect(() => {
      let cancelled = false;
      commands
        .hasNotch()
        .then((found) => {
          if (!cancelled) setNotchAvailable(found);
        })
        .catch(() => {});
      return () => {
        cancelled = true;
      };
    }, []);

    const styleOptions = [
      {
        value: "none",
        label: t("settings.advanced.overlay.style.options.none"),
      },
      {
        value: "minimal",
        label: t("settings.advanced.overlay.style.options.minimal"),
      },
      {
        value: "live",
        label: t("settings.advanced.overlay.style.options.live"),
      },
    ];

    const positionOptions = [
      {
        value: "bottom",
        label: t("settings.advanced.overlay.position.options.bottom"),
      },
      {
        value: "top",
        label: t("settings.advanced.overlay.position.options.top"),
      },
      ...(notchAvailable
        ? [
            {
              value: "notch",
              label: t("settings.advanced.overlay.position.options.notch"),
            },
          ]
        : []),
    ];

    const selectedStyle = (getSetting("overlay_style") ||
      "live") as OverlayStyle;
    // "notch" is selectable only on a Mac with one; saved elsewhere it shows as
    // "top", which is how the overlay behaves there. Anything else (empty, or a
    // legacy "none" from before the position was retired) shows as "bottom".
    const savedPosition = getSetting("overlay_position");
    const selectedPosition: OverlayPosition =
      savedPosition === "notch"
        ? notchAvailable
          ? "notch"
          : "top"
        : savedPosition === "top"
          ? "top"
          : "bottom";

    return (
      <>
        <SettingContainer
          settingKeys={["overlay_style"]}
          title={t("settings.advanced.overlay.style.title")}
          description={t("settings.advanced.overlay.style.description")}
          descriptionMode={descriptionMode}
          grouped={grouped}
        >
          <Dropdown
            options={styleOptions}
            selectedValue={selectedStyle}
            onSelect={(value) =>
              updateSetting("overlay_style", value as OverlayStyle)
            }
            disabled={isUpdating("overlay_style")}
          />
        </SettingContainer>

        {selectedStyle !== "none" && (
          <SettingContainer
            settingKeys={["overlay_position"]}
            title={t("settings.advanced.overlay.position.title")}
            description={t("settings.advanced.overlay.position.description")}
            descriptionMode={descriptionMode}
            grouped={grouped}
          >
            <Dropdown
              options={positionOptions}
              selectedValue={selectedPosition}
              onSelect={(value) =>
                updateSetting("overlay_position", value as OverlayPosition)
              }
              disabled={isUpdating("overlay_position")}
            />
          </SettingContainer>
        )}

        {selectedStyle !== "none" && selectedPosition !== "notch" && (
          <GhostBarAppearance
            descriptionMode={descriptionMode}
            grouped={grouped}
          />
        )}
      </>
    );
  },
);
