import React, { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import { commands } from "@/bindings";
import { ProgressBar } from "../shared";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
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
    updateAvailable,
    newVersion,
    isInstalling,
    downloadProgress,
    waitingToInstall,
    showPortableUpdateDialog,
    portableInstallerUrl,
  } = useUpdateStore();
  const { check: checkForUpdates, closePortableDialog } =
    useUpdateStore.getState();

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

  // Without an installer for this system the button opens the releases page.
  const hasDirectInstaller = portableInstallerUrl !== PORTABLE_RELEASES_URL;

  // With updates off the footer says nothing about them.
  if (!updateChecksEnabled) return null;

  return (
    <>
      <Dialog
        open={showPortableUpdateDialog}
        title={t("footer.portableUpdateTitle")}
        closeLabel={t("common.close")}
        onOpenChange={(open) => {
          if (!open) closePortableDialog();
        }}
        footer={
          <>
            <Button variant="secondary" onClick={closePortableDialog}>
              {t("common.close")}
            </Button>
            <Button
              variant="primary"
              onClick={() => {
                void openUrl(portableInstallerUrl);
                closePortableDialog();
              }}
            >
              {hasDirectInstaller
                ? t("footer.portableUpdateButton")
                : t("footer.portableUpdateBrowseButton")}
            </Button>
          </>
        }
      >
        <p className="text-sm text-text2">
          {hasDirectInstaller
            ? t("footer.portableUpdateMessage")
            : t("footer.portableUpdateBrowseMessage")}
        </p>
      </Dialog>
      {/* Only an install in progress shows here. Checking lives in the app
          menu, the menu bar menu and About; an offer shows in the sidebar. */}
      {isInstalling && (
        <div className={`flex items-center gap-3 ${className}`}>
          <span className="text-ink-2 tabular-nums">
            {installStatusText(downloadProgress, waitingToInstall)}
          </span>
          {downloadProgress > 0 && downloadProgress < 100 && (
            <ProgressBar
              progress={[{ id: "update", percentage: downloadProgress }]}
              size="large"
            />
          )}
        </div>
      )}
    </>
  );
};

export default UpdateChecker;
