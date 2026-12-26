import { create } from "zustand";
import { check } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { rememberOpenWindow } from "@/lib/reopenAfterUpdate";
import { arch, platform } from "@tauri-apps/plugin-os";
import i18n from "@/i18n";
import { commands } from "@/bindings";
import { notify } from "@/stores/noticeStore";
import {
  resolvePortableInstallerUrl,
  PORTABLE_RELEASES_URL,
} from "@/components/update-checker/portableInstaller";
import { CHECK_TIMEOUT_MS } from "@/components/update-checker/schedule";
import type { ReleaseNoteFiles } from "@/components/whats-new/releaseNotes";

/**
 * The app's one update state, shared by the footer and the About page. It never
 * reads settings: whoever calls `check` or `install` decides whether updates
 * are allowed.
 */
interface UpdateStore {
  isChecking: boolean;
  updateAvailable: boolean;
  newVersion: string;
  /** Notes the update feed carries; null when it has none. */
  offeredNotes: ReleaseNoteFiles | null;
  isInstalling: boolean;
  downloadProgress: number;
  showUpToDate: boolean;
  /** True when the last check threw (no answer, or a bad one). */
  lastCheckFailed: boolean;
  /** When a check last got an answer, in ms; kept across launches. */
  lastCheckedAt: number | null;
  showPortableUpdateDialog: boolean;
  portableInstallerUrl: string;
  /**
   * Looks for a new version. Resolves false only when the check itself failed,
   * so the schedule knows to retry soon. A call made while a check is running
   * gets that check's result instead of a second one. `manual` shows the
   * "up to date" confirmation for a few seconds.
   */
  check: (options?: { manual?: boolean }) => Promise<boolean>;
  install: () => Promise<void>;
  closePortableDialog: () => void;
  /** Clears the transient state, for when update checks are switched off. */
  reset: () => void;
}

let upToDateTimeout: ReturnType<typeof setTimeout> | undefined;

const LAST_CHECKED_KEY = "ghostwriter.lastUpdateCheck";

const storedLastChecked = (): number | null => {
  try {
    const at = Number(localStorage.getItem(LAST_CHECKED_KEY));
    return at > 0 ? at : null;
  } catch {
    return null;
  }
};

/** `releaseNotes` in latest.json, which the "Update feed" workflow adds. */
const notesInFeed = (rawJson: Record<string, unknown>) => {
  const files = rawJson?.releaseNotes;
  if (!files || typeof files !== "object") return null;
  return Object.fromEntries(
    Object.entries(files).filter(([, text]) => typeof text === "string"),
  ) as ReleaseNoteFiles;
};

let inFlightCheck: Promise<boolean> | null = null;
let isManualCheck = false;

export const useUpdateStore = create<UpdateStore>((set, get) => {
  const runCheck = async (): Promise<boolean> => {
    try {
      set({ isChecking: true });
      const update = await check({ timeout: CHECK_TIMEOUT_MS });
      const now = Date.now();
      set({ lastCheckFailed: false, lastCheckedAt: now });
      try {
        localStorage.setItem(LAST_CHECKED_KEY, String(now));
      } catch {
        // Without storage the time is still shown until the app quits.
      }

      if (update) {
        set({
          updateAvailable: true,
          newVersion: update.version,
          offeredNotes: notesInFeed(update.rawJson),
          showUpToDate: false,
          // Portable installs can't self-update in place, the manual dialog
          // links straight at the matching installer from this manifest.
          portableInstallerUrl: resolvePortableInstallerUrl(
            update.rawJson,
            platform(),
            arch(),
          ),
        });
      } else {
        set({ updateAvailable: false });

        if (isManualCheck) {
          set({ showUpToDate: true });
          if (upToDateTimeout) clearTimeout(upToDateTimeout);
          upToDateTimeout = setTimeout(() => {
            set({ showUpToDate: false });
          }, 3000);
        }
      }
      return true;
    } catch (error) {
      console.error("Failed to check for updates:", error);
      set({ lastCheckFailed: true });
      return false;
    } finally {
      set({ isChecking: false });
      isManualCheck = false;
    }
  };

  return {
    isChecking: false,
    updateAvailable: false,
    newVersion: "",
    offeredNotes: null,
    isInstalling: false,
    downloadProgress: 0,
    showUpToDate: false,
    lastCheckFailed: false,
    lastCheckedAt: storedLastChecked(),
    showPortableUpdateDialog: false,
    portableInstallerUrl: PORTABLE_RELEASES_URL,

    check: (options) => {
      if (options?.manual) isManualCheck = true;
      if (!inFlightCheck) {
        inFlightCheck = runCheck().finally(() => {
          inFlightCheck = null;
        });
      }
      return inFlightCheck;
    },

    install: async () => {
      // The tray, the footer and About can all ask; only the first one runs.
      if (get().isInstalling) return;
      const portable = await commands.isPortable();
      if (portable) {
        set({ showPortableUpdateDialog: true });
        return;
      }

      let downloadedBytes = 0;
      let contentLength = 0;
      try {
        set({ isInstalling: true, downloadProgress: 0 });
        const update = await check();

        if (!update) {
          console.log("No update available during install attempt");
          return;
        }

        await update.downloadAndInstall((event) => {
          switch (event.event) {
            case "Started":
              downloadedBytes = 0;
              contentLength = event.data.contentLength ?? 0;
              break;
            case "Progress": {
              downloadedBytes += event.data.chunkLength;
              const progress =
                contentLength > 0
                  ? Math.round((downloadedBytes / contentLength) * 100)
                  : 0;
              set({ downloadProgress: Math.min(progress, 100) });
              break;
            }
          }
        });
        await rememberOpenWindow();
        await relaunch();
      } catch (error) {
        console.error("Failed to install update:", error);
        notify({
          title: i18n.t("footer.updateFailed"),
          detail: String(error),
        });
      } finally {
        set({ isInstalling: false, downloadProgress: 0 });
      }
    },

    closePortableDialog: () => set({ showPortableUpdateDialog: false }),

    reset: () => {
      if (upToDateTimeout) clearTimeout(upToDateTimeout);
      set({
        isChecking: false,
        updateAvailable: false,
        showUpToDate: false,
        lastCheckFailed: false,
      });
    },
  };
});

/** The progress line shared by the footer and the About page. */
export function installStatusText(downloadProgress: number): string {
  return downloadProgress > 0 && downloadProgress < 100
    ? i18n.t("footer.downloading", {
        progress: downloadProgress.toString().padStart(3),
      })
    : downloadProgress === 100
      ? i18n.t("footer.installing")
      : i18n.t("footer.preparing");
}
