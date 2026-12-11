import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { BatteryLow, BatteryMedium, Plug } from "lucide-react";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";
import { desktopOs, osType } from "@/lib/utils/os";
import { commands, type PowerSaving, type PowerStatus } from "@/bindings";

/** How often the status glyph asks again while the page is open. */
const POLL_MS = 10_000;

interface PowerSavingProps {
  grouped?: boolean;
}

/** The hover text key for a power state, or null on a computer with no battery. */
export function powerStatusKey(status: PowerStatus): string | null {
  if (!status.has_battery) return null;
  if (status.tier === "low") return "low";
  if (status.tier === "battery") return "saving";
  if (status.on_battery) return "onBattery";
  return "pluggedIn";
}

/** The glyph for each state: a plug on mains power, a battery otherwise. */
const STATUS_GLYPH = {
  pluggedIn: Plug,
  onBattery: BatteryMedium,
  saving: BatteryMedium,
  low: BatteryLow,
} as const;

/** What the operating system calls its own power saver. */
const saverKey = (): "macos" | "windows" | "linux" => {
  const os = desktopOs(osType());
  return os === "macos" || os === "windows" ? os : "linux";
};

export const PowerSavingSetting: React.FC<PowerSavingProps> = React.memo(
  ({ grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();
    const [status, setStatus] = useState<PowerStatus | null>(null);
    const selected = (getSetting("power_saving") || "auto") as PowerSaving;

    // Polled only while this page is open.
    useEffect(() => {
      let active = true;
      const read = () => {
        commands
          .getPowerState()
          .then((next) => {
            if (active) setStatus(next);
          })
          .catch(() => {});
      };
      read();
      const timer = setInterval(read, POLL_MS);
      return () => {
        active = false;
        clearInterval(timer);
      };
    }, [selected]);

    const options = [
      { value: "auto", label: t("settings.general.powerSaving.options.auto") },
      {
        value: "always",
        label: t("settings.general.powerSaving.options.always"),
      },
      { value: "off", label: t("settings.general.powerSaving.options.off") },
    ];

    const key = status && powerStatusKey(status);
    const Glyph = key ? STATUS_GLYPH[key as keyof typeof STATUS_GLYPH] : null;
    const label = key ? t(`settings.general.powerSaving.status.${key}`) : "";

    return (
      <SettingContainer
        settingKeys={["power_saving"]}
        title={t("settings.general.powerSaving.title")}
        description={t("settings.general.powerSaving.description", {
          saver: t(`settings.general.powerSaving.saver.${saverKey()}`),
        })}
        descriptionMode="tooltip"
        status={
          Glyph && (
            <Glyph
              role="img"
              aria-label={label}
              className={`size-4${key === "low" ? " text-warning" : ""}`}
              strokeWidth={1.75}
            >
              <title>{label}</title>
            </Glyph>
          )
        }
        grouped={grouped}
      >
        <Dropdown
          options={options}
          selectedValue={selected}
          onSelect={(value) =>
            updateSetting("power_saving", value as PowerSaving)
          }
          disabled={isUpdating("power_saving")}
        />
      </SettingContainer>
    );
  },
);
