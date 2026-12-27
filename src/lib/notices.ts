import type { TFunction } from "i18next";
import { platform } from "@tauri-apps/plugin-os";
import type { NoticeCode } from "@/bindings";

interface NoticeDisplay {
  title: string;
  // Without one, the Live overlay shows the notice's detail instead.
  explanation?: (t: TFunction) => string;
  // A title that carries the notice's detail (a bare value such as a percent)
  // where there is room for it. The tray only has the static `title`.
  titleWithDetail?: (t: TFunction, detail: string) => string;
}

// See "Error notices" in AGENTS.md for how to add a code.
const NOTICE_DISPLAY: Record<NoticeCode, NoticeDisplay> = {
  TranscriptionFailed: {
    title: "errors.transcriptionFailedTitle",
  },
  PasteFailed: {
    title: "errors.pasteFailedTitle",
    explanation: (t) => t("errors.pasteFailed"),
  },
  PasteBlockedElevated: {
    title: "errors.pasteBlockedElevatedTitle",
    explanation: (t) => t("errors.pasteBlockedElevated"),
  },
  NoMicrophone: {
    title: "errors.noInputDeviceTitle",
    explanation: (t) => t("errors.noInputDevice"),
  },
  MicrophoneSilent: {
    title: "errors.microphoneSilentTitle",
    explanation: (t) => t("errors.microphoneSilent"),
  },
  RecordingCutShort: {
    title: "errors.recordingCutShortTitle",
    explanation: (t) => t("errors.recordingCutShort"),
  },
  MicPermissionDenied: {
    title: "errors.micPermissionDeniedTitle",
    explanation: (t) =>
      t(`errors.micPermissionDenied.${platform()}`, {
        defaultValue: t("errors.micPermissionDenied.generic"),
      }),
  },
  RecordingFailed: {
    title: "errors.recordingFailedTitle",
  },
  ModelLoadFailed: {
    title: "errors.modelLoadFailedTitle",
    explanation: (t) => t("errors.modelLoadFailed"),
  },
  NoModelSelected: {
    title: "errors.noModelSelectedTitle",
    explanation: (t) => t("errors.noModelSelected"),
  },
  PostProcessFailed: {
    title: "errors.postProcessFailedTitle",
    explanation: (t) => t("errors.postProcessFailed"),
  },
  FileTranscriptionFailed: {
    title: "errors.fileTranscriptionFailedTitle",
  },
  FileAudioNotKept: {
    title: "errors.fileTranscriptionFailedTitle",
    explanation: (t) => t("errors.fileAudioNotKept"),
  },
  RecordingNotRemoved: {
    title: "errors.recordingNotRemovedTitle",
  },
  RecordingNotEncrypted: {
    title: "errors.recordingNotEncryptedTitle",
    explanation: (t) => t("errors.recordingNotEncrypted"),
  },
  CleanupEngineFailed: {
    title: "errors.cleanupEngineFailedTitle",
  },
  CleanupFailedNothingTyped: {
    title: "errors.cleanupFailedNothingTypedTitle",
  },
  CleanupSkippedDownloading: {
    title: "errors.cleanupSkippedDownloadingTitle",
    titleWithDetail: (t, detail) =>
      t("errors.cleanupSkippedPercent", { percent: detail }),
  },
  MicTooQuiet: {
    title: "errors.micTooQuietTitle",
  },
  MicClipping: {
    title: "errors.micClippingTitle",
  },
  MicrophoneNotSwitched: {
    title: "errors.microphoneNotSwitchedTitle",
    explanation: (t) => t("errors.microphoneNotSwitched"),
  },
  FilePostProcessFailed: {
    title: "errors.filePostProcessFailedTitle",
    explanation: (t) => t("errors.filePostProcessFailed"),
  },
  PasteUnconfirmed: {
    title: "errors.pasteUnconfirmedTitle",
    explanation: (t) => t("errors.pasteUnconfirmed"),
  },
  TextNotSent: {
    title: "errors.textNotSentTitle",
    explanation: (t) => t("errors.textNotSent"),
  },
  ClipboardCopyFailed: {
    title: "errors.clipboardCopyFailedTitle",
    explanation: (t) => t("errors.clipboardCopyFailed"),
  },
  EarlierTextNotSent: {
    title: "errors.earlierTextNotSentTitle",
    explanation: (t) => t("errors.earlierTextNotSent"),
  },
  EarlierPasteUnconfirmed: {
    title: "errors.earlierPasteUnconfirmedTitle",
    explanation: (t) => t("errors.earlierPasteUnconfirmed"),
  },
  SettingsNotLoaded: {
    title: "errors.settingsNotLoadedTitle",
    explanation: (t) => t("errors.settingsNotLoaded"),
  },
  RecordingLimitLost: {
    title: "errors.settingsNotLoadedTitle",
    explanation: (t) => t("errors.recordingLimitLost"),
  },
  SettingsNotKept: {
    title: "errors.settingsNotLoadedTitle",
    explanation: (t) => t("errors.settingsNotKept"),
  },
  SettingsNotSaved: {
    title: "errors.settingsNotSavedTitle",
    explanation: (t) => t("errors.settingsNotSaved"),
  },
  HistoryNotSaved: {
    title: "errors.historyNotSavedTitle",
    explanation: (t) => t("errors.historyNotSaved"),
  },
  ClipboardNotRestored: {
    title: "errors.clipboardNotRestoredTitle",
    explanation: (t) => t("errors.clipboardNotRestored"),
  },
  PasteBlockedElevatedNotSaved: {
    title: "errors.pasteBlockedElevatedTitle",
    explanation: (t) => t("errors.pasteBlockedElevatedNotSaved"),
  },
  LastDictationUnavailable: {
    title: "errors.lastDictationUnavailableTitle",
    explanation: (t) => t("errors.lastDictationUnavailable"),
  },
  LastDictationPending: {
    title: "errors.lastDictationPendingTitle",
    explanation: (t) => t("errors.lastDictationPending"),
  },
  TextDiscarded: {
    title: "errors.textDiscardedTitle",
    explanation: (t) => t("errors.textDiscarded"),
  },
};

export const noticeDisplay = (code: NoticeCode) => NOTICE_DISPLAY[code];

/** The title as drawn: with its detail folded in when the code does that. */
export const noticeTitleText = (
  t: TFunction,
  code: NoticeCode,
  detail: string | null | undefined,
): string => {
  const display = NOTICE_DISPLAY[code];
  return detail && display.titleWithDetail
    ? display.titleWithDetail(t, detail)
    : t(display.title);
};

/** The detail line of a notice; none when the title already carries it. */
export const noticeDetail = (
  code: NoticeCode,
  detail: string | null | undefined,
): string | null | undefined =>
  NOTICE_DISPLAY[code].titleWithDetail ? undefined : detail;
