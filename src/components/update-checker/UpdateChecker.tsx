import React, { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import { commands } from "@/bindings";
import { ProgressBar } from "../shared";
import { useSettings } from "../../hooks/useSettings";
import { installStatusText, useUpdateStore } from "../../stores/updateStore";
import { PORTABLE_RELEASES_URL } from "./portableInstaller";
import { nextCheckDelay } from "./schedule";

interface UpdateCheckerProps {
  className?: string;
}

const UpdateChecker: React.FC<UpdateCheckerProps> = ({ className = "" }) => {
  const { t } = useTranslation();
  const {
    isChecking,
    updateAvailable,
    newVersion,
    isInstalling,
    downloadProgress,
    showUpToDate,
    showPortableUpdateDialog,
    portableInstallerUrl,
  } = useUpdateStore();
  const {
    check: checkForUpdates,
    install,
    closePortableDialog,
  } = useUpdateStore.getState();

  const { settings, isLoading, updateChecksLocked } = useSettings();
  // Wait for the lock state too (null = not loaded yet), otherwise the first
  // render could fire an update check before GHOSTWRITER_DISABLE_UPDATER is known.
  const settingsLoaded =
    !isLoading && settings !== null && updateChecksLocked !== null;
  // Forced-off by system configuration (GHOSTWRITER_DISABLE_UPDATER) overrides the
  // stored preference without persisting it, mirroring the backend's effective
  // updater state.
  const updateChecksEnabled =
    (settings?.update_checks_enabled ?? false) && updateChecksLocked === false;
  // Manual mode keeps the footer button and tray item but runs no checks on
  // its own.
  const updateChecksAutomatic =
    updateChecksEnabled && (settings?.update_checks_automatic ?? true);

  useEffect(() => {
    // Wait for settings to load before doing anything
    if (!settingsLoaded) return;

    if (!updateChecksEnabled) {
      useUpdateStore.getState().reset();
      return;
    }

    // Listen for update check events
    const updateUnlisten = listen("check-for-updates", () => {
      handleManualUpdateCheck();
    });

    return () => {
      updateUnlisten.then((fn) => fn());
    };
  }, [settingsLoaded, updateChecksEnabled]);

  // Check at launch, then again on a schedule that retries a failed check
  // within minutes instead of waiting out the full interval. Runs only in
  // Automatic mode; leaving it stops the timer.
  useEffect(() => {
    if (!settingsLoaded || !updateChecksAutomatic) return;

    let recheck: ReturnType<typeof setTimeout> | undefined;
    let stopped = false;
    let failuresInARow = 0;
    const scheduledCheck = async () => {
      const answered = await checkForUpdates();
      if (stopped) return;
      failuresInARow = answered ? 0 : failuresInARow + 1;
      recheck = setTimeout(scheduledCheck, nextCheckDelay(failuresInARow));
    };
    scheduledCheck();

    return () => {
      stopped = true;
      clearTimeout(recheck);
    };
  }, [settingsLoaded, updateChecksAutomatic]);

  // Tell the tray about the offer, so the menu bar shows it too. Cleared when
  // update checks are off.
  const trayVersion =
    updateChecksEnabled && updateAvailable ? newVersion : null;
  const trayDownloading = updateChecksEnabled && isInstalling;
  useEffect(() => {
    if (!settingsLoaded) return;
    void commands.setTrayUpdate(trayVersion, trayDownloading);
  }, [settingsLoaded, trayVersion, trayDownloading]);

  // The menu bar's "Update to" item asks the window to start the install.
  useEffect(() => {
    if (!updateChecksEnabled) return;
    const unlisten = listen("install-update", () => {
      void useUpdateStore.getState().install();
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [updateChecksEnabled]);

  const handleManualUpdateCheck = () => {
    if (!updateChecksEnabled) return;
    checkForUpdates({ manual: true });
  };

  const installUpdate = () => {
    if (!updateChecksEnabled) return;
    return install();
  };

  // Update status functions
  const getUpdateStatusText = () => {
    if (isInstalling) return installStatusText(downloadProgress);
    if (isChecking) return t("footer.checkingUpdates");
    if (showUpToDate) return t("footer.upToDate");
    if (updateAvailable) return t("footer.updateTo", { version: newVersion });
    return t("footer.checkForUpdates");
  };

  const getUpdateStatusAction = () => {
    if (!updateChecksEnabled) return undefined;
    if (updateAvailable && !isInstalling) return installUpdate;
    if (!isChecking && !isInstalling && !updateAvailable)
      return handleManualUpdateCheck;
    return undefined;
  };

  const isUpdateDisabled = !updateChecksEnabled || isChecking || isInstalling;
  const isUpdateClickable =
    !isUpdateDisabled && (updateAvailable || (!isChecking && !showUpToDate));

  // When no installer could be resolved for this target there is nothing to open,
  // so the dialog says "browse" and the button only closes it.
  const hasDirectInstaller = portableInstallerUrl !== PORTABLE_RELEASES_URL;

  // With updates off the footer says nothing about them.
  if (!updateChecksEnabled) return null;

  return (
    <>
      {showPortableUpdateDialog && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50">
          <div className="bg-group border border-line rounded-lg p-6 max-w-md w-full mx-4 space-y-4">
            <h2 className="text-base font-semibold">
              {t("footer.portableUpdateTitle")}
            </h2>
            <p className="text-sm text-ink-2">
              {hasDirectInstaller
                ? t("footer.portableUpdateMessage")
                : t("footer.portableUpdateBrowseMessage")}
            </p>
            <div className="flex gap-2 justify-end">
              <button
                className="px-3 py-1.5 text-sm rounded border border-line hover:bg-wash transition-colors"
                onClick={() => closePortableDialog()}
              >
                {t("common.close")}
              </button>
              <button
                className="px-3 py-1.5 text-sm rounded bg-logo-primary text-white hover:bg-logo-primary/80 transition-colors"
                onClick={() => {
                  if (hasDirectInstaller) openUrl(portableInstallerUrl);
                  closePortableDialog();
                }}
              >
                {hasDirectInstaller
                  ? t("footer.portableUpdateButton")
                  : t("footer.portableUpdateBrowseButton")}
              </button>
            </div>
          </div>
        </div>
      )}
      <div className={`flex items-center gap-3 ${className}`}>
        {isUpdateClickable ? (
          <button
            onClick={getUpdateStatusAction()}
            disabled={isUpdateDisabled}
            className={`transition-colors disabled:opacity-50 tabular-nums ${
              updateAvailable
                ? "text-accent hover:text-text font-medium"
                : "text-ink-2 hover:text-text"
            }`}
          >
            {getUpdateStatusText()}
          </button>
        ) : (
          <span className="text-ink-2 tabular-nums">
            {getUpdateStatusText()}
          </span>
        )}

        {isInstalling && downloadProgress > 0 && downloadProgress < 100 && (
          <ProgressBar
            progress={[
              {
                id: "update",
                percentage: downloadProgress,
              },
            ]}
            size="large"
          />
        )}
      </div>
    </>
  );
};

export default UpdateChecker;
