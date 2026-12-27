import React, { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { knownAppVersion, loadAppVersion } from "@/lib/appVersion";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Button } from "../../ui/Button";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { SettingContainer } from "../../ui/SettingContainer";
import { AppDataDirectory } from "../AppDataDirectory";
import { GhostIcon } from "../../icons/GhostIcon";
import { LogDirectory } from "../debug";
import { useBugReportStore } from "@/stores/bugReportStore";
import { installStatusText, useUpdateStore } from "@/stores/updateStore";
import { OfferedVersions, VersionHistory } from "./VersionHistory";
import { useSettings } from "@/hooks/useSettings";

const GGML_LICENSE_URL = "https://github.com/ggml-org/ggml/blob/master/LICENSE";

/** "5 minutes ago", "yesterday", in the app's language. */
const timeAgo = (at: number, now: number, language: string) => {
  const format = new Intl.RelativeTimeFormat(language, { numeric: "auto" });
  const minutes = Math.min(0, Math.round((at - now) / 60_000));
  if (minutes > -60) return format.format(minutes, "minute");
  const hours = Math.round(minutes / 60);
  if (hours > -24) return format.format(hours, "hour");
  return format.format(Math.round(hours / 24), "day");
};

/** Every label sits in one grid cell, so the button is as wide as the longest
 * and never changes size. The grid is its own span: on the button it would
 * fight inline-flex. */
const SteadyLabel = ({
  labels,
  shown,
}: {
  labels: string[];
  shown: number;
}) => (
  <span className="grid justify-items-center">
    {labels.map((label, i) => (
      <span
        key={label}
        aria-hidden={i !== shown}
        className={`col-start-1 row-start-1 ${i === shown ? "" : "invisible"}`}
      >
        {label}
      </span>
    ))}
  </span>
);

export const AboutSettings: React.FC = () => {
  const { t, i18n } = useTranslation();
  const [version, setVersion] = useState(knownAppVersion);
  const openBugReport = useBugReportStore((s) => s.setOpen);

  const { settings, updateChecksLocked } = useSettings();
  const {
    isChecking,
    updateAvailable,
    newVersion,
    isInstalling,
    downloadProgress,
    waitingToInstall,
    installed,
    showUpToDate,
    lastCheckFailed,
    lastCheckedAt,
  } = useUpdateStore();

  // "Last checked" counts up while the page is open.
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const tick = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(tick);
  }, []);
  useEffect(() => setNow(Date.now()), [lastCheckedAt]);

  // A check in progress and its result show on the button, so this line
  // changes only for news that stays: an offer, a failure, a download.
  const updateStatus = isInstalling
    ? installStatusText(downloadProgress, waitingToInstall)
    : updateAvailable
      ? t("settings.about.softwareUpdate.available", {
          version: newVersion,
        })
      : settings?.update_checks_enabled === false
        ? t("settings.about.softwareUpdate.off")
        : lastCheckFailed && !isChecking
          ? t("settings.about.softwareUpdate.failed")
          : settings?.update_checks_enabled &&
              settings.update_checks_automatic !== false
            ? t("settings.about.softwareUpdate.auto")
            : t("settings.about.softwareUpdate.manual");
  const checkLabels = [
    t("footer.checkForUpdates"),
    t("settings.about.softwareUpdate.checking"),
    t("settings.about.softwareUpdate.noUpdates"),
  ];
  const checkLabel = isChecking ? 1 : showUpToDate ? 2 : 0;
  const showFailure =
    !isInstalling && !isChecking && !updateAvailable && lastCheckFailed;
  const downloading = isInstalling && downloadProgress > 0;

  useEffect(() => {
    const fetchVersion = async () => {
      try {
        const appVersion = await loadAppVersion();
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
          {version && (
            <>
              {t("settings.about.version.title")} <bdi dir="ltr">{version}</bdi>
            </>
          )}
        </span>
      </div>

      {updateChecksLocked === false && (
        <SettingsGroup title={t("settings.about.updatesTitle")}>
          <div data-testid="software-update">
            <SettingContainer
              title={t("settings.about.softwareUpdate.title")}
              description={t("settings.about.softwareUpdate.description")}
              statusLine={updateStatus}
              statusTone={showFailure ? "negative" : "default"}
              detail={
                downloading ? (
                  <div className="mt-0.5 flex h-4 items-center">
                    <progress
                      value={downloadProgress}
                      max={100}
                      aria-label={updateStatus}
                      className="block h-1 w-[220px] [&::-webkit-progress-bar]:rounded-[2px] [&::-webkit-progress-bar]:bg-sep [&::-webkit-progress-value]:rounded-[2px] [&::-webkit-progress-value]:bg-accent"
                    />
                  </div>
                ) : (
                  // The line keeps its height with nothing in it, so the row
                  // never grows or shrinks as a check starts or ends.
                  <p className="mt-0.5 h-4 text-xs leading-4 text-text2">
                    {lastCheckedAt && !isInstalling
                      ? t("settings.about.softwareUpdate.lastChecked", {
                          when: timeAgo(lastCheckedAt, now, i18n.language),
                        })
                      : "\u00a0"}
                  </p>
                )
              }
              grouped={true}
            >
              {updateAvailable ? (
                <Button
                  variant="primary"
                  size="sm"
                  disabled={isInstalling}
                  onClick={() => useUpdateStore.getState().install()}
                >
                  <SteadyLabel
                    labels={[
                      t("settings.about.softwareUpdate.install"),
                      t("settings.about.softwareUpdate.restart"),
                    ]}
                    // Only the restart is left once it was tried and failed.
                    shown={installed && !isInstalling ? 1 : 0}
                  />
                </Button>
              ) : (
                <Button
                  variant="secondary"
                  size="sm"
                  data-check-updates
                  disabled={
                    isChecking ||
                    showUpToDate ||
                    isInstalling ||
                    settings?.update_checks_enabled === false
                  }
                  onClick={() =>
                    useUpdateStore.getState().check({ manual: true })
                  }
                >
                  <SteadyLabel labels={checkLabels} shown={checkLabel} />
                </Button>
              )}
            </SettingContainer>
          </div>
          <OfferedVersions version={version} />
        </SettingsGroup>
      )}

      <SettingsGroup title={t("settings.about.supportTitle")}>
        <AppDataDirectory grouped={true} />
        <LogDirectory grouped={true} />
        <SettingContainer
          title={t("settings.about.reportBug.title")}
          description={t("settings.about.reportBug.description")}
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

      <VersionHistory version={version} />

      <SettingsGroup title={t("settings.about.acknowledgments.title")}>
        <SettingContainer
          title={t("settings.about.acknowledgments.ggml.title")}
          description={t("settings.about.acknowledgments.ggml.details")}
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
