import React, { useEffect, useRef, useState } from "react";
import {
  Check,
  Copy,
  Download,
  FileAudio,
  RotateCcw,
  Star,
  Trash2,
  X,
} from "lucide-react";
import { save } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { commands, type HistoryEntry } from "@/bindings";
import { useCopied } from "@/hooks/useCopied";
import { useHistoryFeed } from "@/hooks/useHistoryFeed";
import { useSettings } from "@/hooks/useSettings";
import { notify } from "@/stores/noticeStore";
import {
  useTranscriptionJobsStore,
  type ActiveJobStatus,
} from "@/stores/transcriptionJobsStore";
import { formatDayLabel, formatTime } from "@/utils/dateFormat";
import { Button } from "../../ui/Button";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { IconButton } from "../../ui/IconButton";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { copyToClipboard } from "../history/clipboard";
import { hasOriginal, OriginalToggle } from "../history/OriginalToggle";
import { retryTranscription } from "../history/retryTranscription";
import { finalText } from "../history/searchMatches";
import {
  pickAndTranscribeFiles,
  useFileDragStore,
  useFileReadsStore,
  type FileRead,
} from "../history/transcribeFiles";

// "42 s" under a minute, else whole minutes.
const formatDuration = (ms: number, t: TFunction) =>
  ms < 60_000
    ? t("settings.files.durationSeconds", {
        count: Math.max(1, Math.round(ms / 1000)),
      })
    : t("settings.files.durationMinutes", { count: Math.round(ms / 60_000) });

const countWords = (text: string) =>
  text.trim().split(/\s+/).filter(Boolean).length;

// Seconds left, from how fast the percent has moved since it was first seen.
// Null until there's enough movement to say anything.
const useSecondsLeft = (job: ActiveJobStatus | undefined): number | null => {
  const start = useRef<{ at: number; percent: number } | null>(null);
  if (job?.state !== "running") {
    start.current = null;
    return null;
  }
  if (start.current === null) {
    start.current = { at: Date.now(), percent: job.percent };
    return null;
  }
  const moved = job.percent - start.current.percent;
  const elapsed = (Date.now() - start.current.at) / 1000;
  if (moved < 2 || elapsed < 5) return null;
  return (elapsed / moved) * (100 - job.percent);
};

const Bar: React.FC<{ percent: number }> = ({ percent }) => (
  <div
    role="progressbar"
    aria-valuemin={0}
    aria-valuemax={100}
    aria-valuenow={percent}
    className="mt-2 h-1 w-full max-w-[360px] overflow-hidden rounded-sm bg-[color-mix(in_oklab,var(--text)_12%,transparent)]"
  >
    <div
      className="h-full rounded-sm bg-accent-fill transition-[width] duration-300"
      style={{ width: `${percent}%` }}
    />
  </div>
);

// A dropped or picked file while its audio is read, before it's an entry.
const FileReadRow: React.FC<{ read: FileRead }> = ({ read }) => {
  const { t } = useTranslation();
  return (
    <div className="flex items-start gap-3 px-4 py-3">
      <div className="min-w-0 flex-1">
        <p dir="auto" className="truncate font-semibold" title={read.name}>
          {read.name}
        </p>
        <p className="mt-1 text-xs text-text2">
          {t("settings.history.readingFile")}
        </p>
      </div>
    </div>
  );
};

interface FileRowProps {
  entry: HistoryEntry;
  job?: ActiveJobStatus;
  onToggleSaved: () => void;
  onDelete: (id: number) => Promise<void>;
}

const FileRow: React.FC<FileRowProps> = ({
  entry,
  job,
  onToggleSaved,
  onDelete,
}) => {
  const { t, i18n } = useTranslation();
  const [copied, flashCopied] = useCopied();
  const [cancelling, setCancelling] = useState(false);
  const [asking, setAsking] = useState(false);
  const secondsLeft = useSecondsLeft(job);

  const active = job !== undefined;
  useEffect(() => {
    if (!active) setCancelling(false);
  }, [active]);

  const [original, setOriginal] = useState(false);
  const differs = hasOriginal(entry);
  const showingOriginal = differs && original;
  const shown = showingOriginal ? entry.transcription_text : finalText(entry);
  const text = shown.trim();
  const hasText = text.length > 0;
  const name = entry.source_name ?? entry.title;

  const copy = async () => {
    if (!(await copyToClipboard(shown))) {
      notify({ title: t("settings.history.copyError") });
      return;
    }
    flashCopied();
  };

  const exportText = async () => {
    try {
      const path = await save({
        defaultPath: `${name.replace(/\.[^./\\]+$/, "")}.txt`,
        filters: [
          { name: t("settings.files.exportTxt"), extensions: ["txt"] },
          { name: t("settings.files.exportMd"), extensions: ["md"] },
        ],
      });
      if (!path) return;
      const result = await commands.exportHistoryText(
        entry.id,
        path,
        showingOriginal,
      );
      if (result.status !== "ok") throw new Error(String(result.error));
    } catch (error) {
      console.error("Failed to export transcript:", error);
      notify({
        title: t("settings.files.exportFailed"),
        detail: error instanceof Error ? error.message : String(error),
      });
    }
  };

  const remove = async () => {
    setAsking(false);
    try {
      await onDelete(entry.id);
    } catch {
      notify({ title: t("settings.history.deleteError") });
    }
  };

  let status = t("settings.history.transcribing");
  let percent = 0;
  if (job?.state === "queued") {
    status = t("settings.history.waiting");
  } else if (job?.state === "running" && job.percent > 0) {
    percent = job.percent;
    if (secondsLeft === null) {
      status = t("settings.files.percent", { percent });
    } else if (secondsLeft < 60) {
      status = t("settings.files.percentUnderMinute", { percent });
    } else {
      status = t("settings.files.percentLeft", {
        percent,
        minutes: Math.ceil(secondsLeft / 60),
      });
    }
  }

  const when = `${formatDayLabel(entry.timestamp, i18n.language)}, ${formatTime(
    entry.timestamp,
    i18n.language,
  )}`;
  const words = countWords(text);
  const duration =
    entry.duration_ms != null && entry.duration_ms > 0
      ? `${formatDuration(entry.duration_ms, t)}, `
      : "";

  return (
    <div className="flex items-start gap-3 px-4 py-3">
      <div className="min-w-0 flex-1">
        <p dir="auto" className="truncate font-semibold" title={name}>
          {name}
        </p>
        {active ? (
          <>
            <Bar percent={percent} />
            <p className="mt-1 text-xs tabular-nums text-text2">{status}</p>
          </>
        ) : hasText ? (
          <>
            <p
              dir="auto"
              className="mt-0.5 cursor-text select-text break-words text-text"
              style={{
                display: "-webkit-box",
                WebkitLineClamp: 2,
                WebkitBoxOrient: "vertical",
                overflow: "hidden",
              }}
            >
              {shown}
            </p>
            {differs && (
              <div className="mt-1 flex">
                <OriginalToggle
                  showing={showingOriginal}
                  onToggle={() => setOriginal(!original)}
                />
              </div>
            )}
            <p className="mt-1 text-xs tabular-nums text-text2">
              {`${when}, ${duration}${t("settings.files.words", { count: words })}`}
            </p>
          </>
        ) : (
          <div className="mt-0.5 flex items-center gap-2">
            <p className="min-w-0 text-sm text-neg">
              {t("settings.files.failed")}
            </p>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => void retryTranscription(entry.id)}
            >
              {t("settings.files.retry")}
            </Button>
          </div>
        )}
      </div>
      <div className="-me-1 -mt-0.5 flex shrink-0 items-center gap-0.5">
        {active ? (
          <IconButton
            onClick={() => {
              setCancelling(true);
              void commands.cancelHistoryEntryTranscription(entry.id);
            }}
            disabled={cancelling}
            title={t("settings.history.cancelTranscription")}
          >
            <X size={16} />
          </IconButton>
        ) : (
          <>
            {hasText && (
              <>
                <IconButton
                  onClick={copy}
                  title={t("settings.history.copyToClipboard")}
                >
                  {copied ? <Check size={16} /> : <Copy size={16} />}
                </IconButton>
                <IconButton
                  onClick={() => void exportText()}
                  title={t("settings.files.export")}
                >
                  <Download size={16} />
                </IconButton>
                <IconButton
                  onClick={() => void retryTranscription(entry.id)}
                  title={t("settings.history.retranscribe")}
                >
                  <RotateCcw size={16} />
                </IconButton>
              </>
            )}
            {/* The transcript stays either way: a star is for the audio.
                Last before Delete, so it lines up with a row without text. */}
            <IconButton
              onClick={onToggleSaved}
              disabled={!entry.saved && !entry.file_name}
              active={entry.saved}
              activeClass="text-star"
              title={
                entry.saved
                  ? t("settings.history.unsave")
                  : entry.file_name
                    ? t("settings.files.star")
                    : t("settings.files.noAudioCopy")
              }
            >
              <Star size={16} fill={entry.saved ? "currentColor" : "none"} />
            </IconButton>
            <IconButton
              className="ms-3"
              onClick={() => setAsking(true)}
              title={t("settings.history.delete")}
            >
              <Trash2 size={16} />
            </IconButton>
          </>
        )}
      </div>
      <ConfirmDialog
        open={asking}
        title={t("settings.files.deleteTitle")}
        confirmLabel={t("common.delete")}
        onCancel={() => setAsking(false)}
        onConfirm={() => void remove()}
      >
        <p className="break-words text-sm text-text2">
          {t("settings.files.deleteBody", { name })}
        </p>
      </ConfirmDialog>
    </div>
  );
};

export const FilesSettings: React.FC = () => {
  const { t } = useTranslation();
  const jobs = useTranscriptionJobsStore((state) => state.jobs);
  const reads = useFileReadsStore((state) => state.reads);
  const dragging = useFileDragStore((state) => state.dragging);
  const { getSetting } = useSettings();
  const keepsAudio = getSetting("recording_retention") !== "off";
  const { entries, setEntries, failed, sentinelRef, reload, toggleSaved } =
    useHistoryFeed({
      fetchPage: commands.getFileTranscriptions,
      accepts: (entry) => !!entry.source_name,
      reobserveOnGrowth: true,
      cacheKey: "files",
    });

  const deleteEntry = async (id: number) => {
    setEntries((prev) => prev.filter((e) => e.id !== id));
    try {
      const result = await commands.deleteHistoryEntry(id);
      if (result.status !== "ok") throw new Error(String(result.error));
      if (result.data === false)
        notify({ title: t("errors.recordingNotRemovedTitle") });
    } catch (error) {
      console.error("Failed to delete entry:", error);
      reload();
      throw error;
    }
  };

  const choose = async () => {
    try {
      await pickAndTranscribeFiles();
    } catch (error) {
      console.error("Failed to pick a file to transcribe:", error);
      notify({ title: t("settings.history.transcribeFailed") });
    }
  };

  const showList = entries.length > 0 || reads.length > 0;

  return (
    <SettingsPage title={t("settings.files.title")}>
      <div
        className={`flex flex-col items-center gap-2 rounded-[10px] border-[1.5px] border-dashed px-4 py-5 text-center transition-colors duration-150 ${
          dragging
            ? "border-accent bg-[color-mix(in_srgb,var(--accent)_10%,transparent)]"
            : "border-[color-mix(in_srgb,var(--text2)_45%,transparent)]"
        }`}
      >
        <FileAudio
          className="size-4 text-muted"
          strokeWidth={1.6}
          aria-hidden="true"
        />
        <p className="font-medium">{t("settings.files.dropTitle")}</p>
        <Button variant="secondary" size="sm" onClick={choose}>
          {t("settings.files.chooseFiles")}
        </Button>
        <p className="text-xs text-text2">{t("settings.files.formats")}</p>
        <p className="text-xs text-text2">
          {keepsAudio
            ? t("settings.files.copyKept")
            : t("settings.files.copyNotKept")}
        </p>
      </div>
      {failed && entries.length === 0 && (
        <div className="rounded-[10px] bg-group shadow-[var(--group-shadow)]">
          <div className="flex min-h-16 items-center gap-3 px-4 py-2 text-text2">
            <FileAudio className="size-4 flex-none" aria-hidden="true" />
            <div className="min-w-0 flex-1" role="alert">
              {t("settings.files.loadFailed")}
            </div>
            <Button variant="secondary" size="sm" onClick={reload}>
              {t("common.tryAgain")}
            </Button>
          </div>
        </div>
      )}
      {showList && (
        <>
          <SettingsGroup title={t("settings.files.recent")}>
            {reads.map((read) => (
              <FileReadRow key={`read-${read.id}`} read={read} />
            ))}
            {entries.map((entry) => (
              <FileRow
                key={entry.id}
                entry={entry}
                job={jobs[entry.id]}
                onToggleSaved={() => void toggleSaved(entry.id)}
                onDelete={deleteEntry}
              />
            ))}
          </SettingsGroup>
          <p className="-mt-3 ms-4 text-xs text-text2">
            {t("settings.files.footnote")}
          </p>
          <div ref={sentinelRef} className="h-1" />
        </>
      )}
    </SettingsPage>
  );
};
