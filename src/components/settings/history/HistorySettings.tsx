import React, {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Check,
  Copy,
  Mic,
  Pause,
  Play,
  RotateCcw,
  Search,
  Star,
  Trash2,
  X,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { notify } from "@/stores/noticeStore";
import { commands, type HistoryEntry } from "@/bindings";
import { useCopied } from "@/hooks/useCopied";
import { useHistoryFeed } from "@/hooks/useHistoryFeed";
import { useSettings } from "@/hooks/useSettings";
import {
  useTranscriptionJobsStore,
  type ActiveJobStatus,
} from "@/stores/transcriptionJobsStore";
import { dayKey, formatDayLabel, formatTime } from "@/utils/dateFormat";
import { AudioPlayer, AudioPlayerGroup } from "../../ui/AudioPlayer";
import { Button } from "../../ui/Button";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { Input } from "../../ui/Input";
import { PathDisplay } from "../../ui/PathDisplay";
import { SettingContainer } from "../../ui/SettingContainer";
import { IconButton } from "../../ui/IconButton";
import { TextLink } from "../../ui/TextLink";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { HistoryRetention } from "../HistoryRetention";
import { RecordingRetention } from "../RecordingRetention";
import { copyToClipboard } from "./clipboard";
import { hasOriginal, OriginalToggle, TEXT_LINK_CLASS } from "./OriginalToggle";
import { retryTranscription } from "./retryTranscription";
import { carryChanges, markChanges } from "./markChanges";
import {
  finalText,
  matchesQuery,
  onlyOriginalMatches,
  splitMatches,
  splitMatchesAcross,
  type MatchPart,
} from "./searchMatches";
import { openOrNotify } from "@/lib/utils/openFolder";
import { isComposingKeyEvent } from "@/lib/utils/keyboard";

// Long text folds to this many lines until "Show more".
const FOLDED_LINES = 4;

// The pulse of an entry's text while it's being transcribed.
const TRANSCRIBE_PULSE = {
  animation: "transcribe-pulse 3s ease-in-out infinite",
};

const TranscribePulseKeyframes: React.FC = () => (
  <style>{`
    @keyframes transcribe-pulse {
      0%, 100% { color: var(--color-muted); }
      50% { color: var(--color-text); }
    }
  `}</style>
);

interface HistorySettingsProps {
  onOpenDictionary?: () => void;
}

export const HistorySettings: React.FC<HistorySettingsProps> = ({
  onOpenDictionary,
}) => {
  const { t, i18n } = useTranslation();
  const { getSetting } = useSettings();
  const markReplaced = getSetting("mark_replaced_words") ?? false;
  const jobs = useTranscriptionJobsStore((state) => state.jobs);
  const [searchText, setSearchText] = useState("");
  // The list follows the field after a short pause in typing.
  const [query, setQuery] = useState("");
  useEffect(() => {
    const timer = window.setTimeout(() => setQuery(searchText.trim()), 150);
    return () => window.clearTimeout(timer);
  }, [searchText]);
  const fetchPage = useCallback(
    (cursor: number | null, limit: number) =>
      commands.getHistoryEntries(cursor, limit, query || null),
    [query],
  );
  const {
    entries,
    setEntries,
    loading,
    failed,
    sentinelRef,
    reload,
    toggleSaved,
  } = useHistoryFeed({
    fetchPage,
    // Transcribed files have their own page; a search keeps only its matches.
    accepts: (entry) =>
      !entry.source_name &&
      (matchesQuery(entry.transcription_text, query) ||
        matchesQuery(entry.post_processed_text ?? "", query)),
    resetKey: query,
    cacheKey: "history",
  });

  // The recording is decrypted in Rust and sent as raw bytes, then played
  // from a Blob; the player revokes the URL when it is done with it. Called
  // with invoke because a raw response has no generated binding.
  const getAudioUrl = useCallback(async (id: number) => {
    try {
      const wav = await invoke<ArrayBuffer>("get_recording_audio", { id });
      return URL.createObjectURL(new Blob([wav], { type: "audio/wav" }));
    } catch (error) {
      console.error("Failed to load the recording:", error);
      return null;
    }
  }, []);

  const deleteAudioEntry = async (id: number) => {
    // Optimistically remove
    setEntries((prev) => prev.filter((e) => e.id !== id));
    try {
      const result = await commands.deleteHistoryEntry(id);
      if (result.status !== "ok") {
        throw new Error(String(result.error));
      }
      // Deleted, but the recording's file is still there for now.
      if (result.data === false)
        notify({ title: t("errors.recordingNotRemovedTitle") });
    } catch (error) {
      console.error("Failed to delete entry:", error);
      reload();
      throw error;
    }
  };

  const openRecordingsFolder = () =>
    openOrNotify(commands.openRecordingsFolder);

  const lang = i18n.language;

  // Entries grouped by local calendar day, newest first.
  const days: { key: string; label: string; items: HistoryEntry[] }[] = [];
  for (const entry of entries) {
    const key = dayKey(entry.timestamp);
    const last = days[days.length - 1];
    if (last && last.key === key) last.items.push(entry);
    else
      days.push({
        key,
        label: formatDayLabel(entry.timestamp, lang),
        items: [entry],
      });
  }

  const unreadable = !loading && failed && entries.length === 0;
  const empty = !loading && !failed && entries.length === 0;
  const searching = query.length > 0;
  const hasReplacements =
    markReplaced &&
    entries.some(
      (entry) =>
        (entry.word_changes?.length ?? 0) > 0 &&
        entry.transcription_text.trim(),
    );

  return (
    <SettingsPage title={t("settings.history.title")}>
      <div className="relative">
        <Search
          size={16}
          aria-hidden="true"
          className="pointer-events-none absolute start-2 top-1/2 -translate-y-1/2 text-text2"
        />
        <Input
          type="search"
          value={searchText}
          onChange={(e) => setSearchText(e.target.value)}
          onKeyDown={(e) => {
            if (isComposingKeyEvent(e.nativeEvent)) return;
            if (e.key === "Escape" && searchText) {
              e.preventDefault();
              e.stopPropagation();
              setSearchText("");
            }
          }}
          placeholder={t("settings.history.searchPlaceholder")}
          aria-label={t("settings.history.searchPlaceholder")}
          besideIcon
          className="w-full [&::-webkit-search-cancel-button]:appearance-none"
        />
      </div>
      {loading && (
        <div className="px-1 text-text2">{t("settings.history.loading")}</div>
      )}
      {unreadable && (
        <div className="rounded-[10px] bg-group shadow-[var(--group-shadow)]">
          <div className="flex min-h-16 items-center gap-3 px-4 py-2 text-text2">
            <Mic className="size-4 flex-none" aria-hidden="true" />
            <div className="min-w-0 flex-1" role="alert">
              {t("settings.history.loadFailed")}
            </div>
            <Button variant="secondary" size="sm" onClick={reload}>
              {t("common.tryAgain")}
            </Button>
          </div>
        </div>
      )}
      {empty && (
        <div className="rounded-[10px] bg-group shadow-[var(--group-shadow)]">
          <div className="flex min-h-16 items-center gap-3 px-4 py-2 text-text2">
            <Mic className="size-4 flex-none" aria-hidden="true" />
            <div className="min-w-0 flex-1">
              {searching
                ? t("settings.history.noMatches", { query })
                : t("settings.history.empty")}
            </div>
          </div>
        </div>
      )}
      {!loading && entries.length > 0 && (
        <AudioPlayerGroup>
          {days.map((day) => (
            <section key={day.key}>
              <h2 className="mb-2 ms-4 text-sm font-semibold">{day.label}</h2>
              <div className="inset-rows rounded-[10px] bg-group shadow-[var(--group-shadow)]">
                {day.items.map((entry) => (
                  <HistoryEntryComponent
                    key={entry.id}
                    entry={entry}
                    markReplaced={markReplaced}
                    query={query}
                    job={jobs[entry.id]}
                    onToggleSaved={() => toggleSaved(entry.id)}
                    onCopyText={copyToClipboard}
                    getAudioUrl={getAudioUrl}
                    deleteAudio={deleteAudioEntry}
                    retryTranscription={retryTranscription}
                    cancelTranscription={
                      commands.cancelHistoryEntryTranscription
                    }
                  />
                ))}
              </div>
            </section>
          ))}
          {hasReplacements && (
            <p className="-mt-3 ms-4 text-xs text-text2">
              {t("settings.history.fixedNoteBefore")}
              <TextLink className="!py-0 !text-xs" onClick={onOpenDictionary}>
                {t("settings.history.fixedNoteLink")}
              </TextLink>
              {t("settings.history.fixedNoteAfter")}
            </p>
          )}
          {/* Sentinel for infinite scroll */}
          <div ref={sentinelRef} className="h-1" />
        </AudioPlayerGroup>
      )}
      <SettingsGroup title={t("settings.history.storage")}>
        <HistoryRetention grouped={true} />
        <RecordingRetention grouped={true} />
        <SettingContainer
          title={t("settings.history.recordings")}
          description={t("settings.history.recordingsDescription")}
          grouped={true}
        >
          <PathDisplay
            onOpen={openRecordingsFolder}
            label={t("settings.history.openRecordingsLabel")}
          />
        </SettingContainer>
      </SettingsGroup>
    </SettingsPage>
  );
};

interface HistoryEntryProps {
  entry: HistoryEntry;
  markReplaced: boolean;
  /** The search in the field; its matches are marked in the text. */
  query: string;
  job?: ActiveJobStatus;
  onToggleSaved: () => void;
  onCopyText: (text: string) => Promise<boolean>;
  getAudioUrl: (id: number) => Promise<string | null>;
  deleteAudio: (id: number) => Promise<void>;
  retryTranscription: (id: number) => Promise<void>;
  cancelTranscription: (id: number) => Promise<void>;
}

const HistoryEntryComponent: React.FC<HistoryEntryProps> = ({
  entry,
  markReplaced,
  query,
  job,
  onToggleSaved,
  onCopyText,
  getAudioUrl,
  deleteAudio,
  retryTranscription,
  cancelTranscription,
}) => {
  const { t, i18n } = useTranslation();
  const [showCopied, flashCopied] = useCopied();
  // Pressed cancel: a running job stops after its current chunk.
  const [cancelling, setCancelling] = useState(false);
  const [askingDelete, setAskingDelete] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [overflows, setOverflows] = useState(false);
  const textRef = useRef<HTMLParagraphElement>(null);

  // Proofreading can change the text. What was typed shows; the transcription
  // is a click away. `null` leaves the choice to the search.
  const [original, setOriginal] = useState<boolean | null>(null);
  // A new search makes its own choice again.
  const [originalQuery, setOriginalQuery] = useState(query);
  if (originalQuery !== query) {
    setOriginalQuery(query);
    setOriginal(null);
  }
  const differs = hasOriginal(entry);
  const showingOriginal =
    differs && (original ?? onlyOriginalMatches(entry, query));
  const text = showingOriginal ? entry.transcription_text : finalText(entry);

  // Queued or being transcribed in the background.
  const retrying = job !== undefined;
  useEffect(() => {
    if (!retrying) setCancelling(false);
  }, [retrying]);
  const hasTranscription = entry.transcription_text.trim().length > 0;
  // Recordings can be off or already erased; the entry keeps its text.
  const hasRecording = entry.file_name.length > 0;
  const hasText = hasTranscription && text.trim().length > 0;
  const folded = hasText && !retrying && !expanded;
  // A row with no text says why: only an old row or a failure reads as one.
  const emptyLabel = hasTranscription
    ? t("settings.history.textDeleted")
    : entry.outcome === "no_audio"
      ? t("settings.history.noAudioDetected")
      : entry.outcome === "nothing_heard"
        ? t("settings.history.nothingHeard")
        : hasRecording
          ? t("settings.history.transcriptionFailed")
          : t("settings.history.transcriptionFailedNoAudio");

  // Offer "Show more" only when the folded text is actually cut off.
  useLayoutEffect(() => {
    const el = textRef.current;
    if (!el || !folded) return;
    const measure = () => setOverflows(el.scrollHeight > el.clientHeight + 1);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [folded, text]);

  const shownText = useMemo(() => {
    // The search's matches get the accent wash, inside replaced words too.
    const withMarks = (parts: MatchPart[], keyBase: string) =>
      parts.map((part, i) =>
        part.match ? (
          <mark
            key={`${keyBase}-${i}`}
            className="rounded-[3px] bg-[color-mix(in_srgb,var(--accent)_24%,transparent)] text-inherit"
          >
            {part.text}
          </mark>
        ) : (
          part.text
        ),
      );
    if (markReplaced && (entry.word_changes?.length ?? 0) > 0) {
      // Stored positions are the transcription's.
      const changes =
        text === entry.transcription_text
          ? entry.word_changes
          : carryChanges(entry.transcription_text, text, entry.word_changes);
      const parts = markChanges(text, changes);
      const matches = splitMatchesAcross(
        parts.map((part) => part.text),
        query,
      );
      return parts.map((part, i) =>
        part.replaced ? (
          <span
            key={i}
            className="underline decoration-text2 decoration-dotted decoration-[1.5px] underline-offset-[3px]"
            title={t("settings.history.fixedWordTitle")}
          >
            {withMarks(matches[i], `r${i}`)}
          </span>
        ) : (
          <React.Fragment key={i}>
            {withMarks(matches[i], `p${i}`)}
          </React.Fragment>
        ),
      );
    }
    return query ? withMarks(splitMatches(text, query), "m") : text;
  }, [
    markReplaced,
    entry.word_changes,
    entry.transcription_text,
    text,
    query,
    t,
  ]);

  const handleLoadAudio = useCallback(
    () => getAudioUrl(entry.id),
    [getAudioUrl, entry.id],
  );

  const handleCopyText = async () => {
    if (!hasText) {
      return;
    }

    const copied = await onCopyText(text);
    if (!copied) {
      notify({ title: t("settings.history.copyError") });
      return;
    }

    flashCopied();
  };

  const handleDeleteEntry = async () => {
    setAskingDelete(false);
    try {
      await deleteAudio(entry.id);
    } catch (error) {
      console.error("Failed to delete entry:", error);
      notify({ title: t("settings.history.deleteError") });
    }
  };

  const formattedTime = formatTime(entry.timestamp, i18n.language);
  const [playerSrc, setPlayerSrc] = useState<string | null>(null);
  // Audio erased while the player is open closes it.
  useEffect(() => {
    if (!hasRecording) setPlayerSrc(null);
  }, [hasRecording]);
  const togglePlayer = async () => {
    if (!hasRecording) return;
    if (playerSrc) {
      setPlayerSrc(null);
      return;
    }
    setPlayerSrc(await handleLoadAudio());
  };

  let progressText = t("settings.history.transcribing");
  if (job?.state === "queued") {
    progressText = t("settings.history.waiting");
  } else if (job?.state === "running" && job.percent > 0) {
    progressText = t("settings.history.transcribingPercent", {
      percent: job.percent,
    });
  }

  return (
    <div className="flex items-start gap-3 px-4 py-3">
      <div className="min-w-0 flex-1">
        <p
          ref={textRef}
          dir={hasText && !retrying ? "auto" : undefined}
          className={`w-full ${
            retrying
              ? ""
              : hasText
                ? "select-text cursor-text whitespace-pre-wrap break-words text-pretty text-text"
                : "text-text2"
          }`}
          style={
            retrying
              ? TRANSCRIBE_PULSE
              : folded
                ? {
                    display: "-webkit-box",
                    WebkitLineClamp: FOLDED_LINES,
                    WebkitBoxOrient: "vertical",
                    overflow: "hidden",
                  }
                : undefined
          }
        >
          {retrying && <TranscribePulseKeyframes />}
          {retrying ? progressText : hasText ? shownText : emptyLabel}
        </p>
        {hasTranscription &&
          !retrying &&
          ((hasText && (expanded || overflows)) || differs) && (
            <div className="mt-1 flex flex-wrap gap-x-4 gap-y-1">
              {hasText && (expanded || overflows) && (
                <button
                  type="button"
                  onClick={() => setExpanded(!expanded)}
                  className={TEXT_LINK_CLASS}
                >
                  {expanded
                    ? t("settings.history.showLess")
                    : t("settings.history.showMore")}
                </button>
              )}
              {differs && (
                <OriginalToggle
                  showing={showingOriginal}
                  onToggle={() => setOriginal(!showingOriginal)}
                />
              )}
            </div>
          )}
        <div className="mt-1 flex items-center gap-2 text-xs tabular-nums text-text2">
          <span>{formattedTime}</span>
        </div>
        {playerSrc && (
          <AudioPlayer src={playerSrc} autoPlay className="mt-2 w-full" />
        )}
      </div>
      <div className="-me-1 -mt-0.5 flex shrink-0 items-center gap-0.5">
        <IconButton
          onClick={handleCopyText}
          disabled={!hasText || retrying}
          title={t("settings.history.copyToClipboard")}
        >
          {showCopied ? <Check size={16} /> : <Copy size={16} />}
        </IconButton>
        <IconButton
          onClick={togglePlayer}
          disabled={!hasRecording}
          active={!!playerSrc}
          title={t("settings.history.play")}
        >
          {playerSrc ? <Pause size={16} /> : <Play size={16} />}
        </IconButton>
        <IconButton
          onClick={onToggleSaved}
          active={entry.saved}
          activeClass="text-star"
          title={
            entry.saved
              ? t("settings.history.unsave")
              : t("settings.history.save")
          }
        >
          <Star size={16} fill={entry.saved ? "currentColor" : "none"} />
        </IconButton>
        {retrying ? (
          <IconButton
            onClick={() => {
              setCancelling(true);
              void cancelTranscription(entry.id);
            }}
            disabled={cancelling}
            title={t("settings.history.cancelTranscription")}
          >
            <X size={16} />
          </IconButton>
        ) : (
          <IconButton
            onClick={() => retryTranscription(entry.id)}
            disabled={!hasRecording}
            title={t("settings.history.retranscribe")}
          >
            <RotateCcw size={16} />
          </IconButton>
        )}
        <IconButton
          className="ms-3"
          onClick={() => setAskingDelete(true)}
          title={t("settings.history.delete")}
        >
          <Trash2 size={16} />
        </IconButton>
      </div>
      <ConfirmDialog
        open={askingDelete}
        title={t("settings.history.deleteConfirm.title")}
        confirmLabel={t("common.delete")}
        onCancel={() => setAskingDelete(false)}
        onConfirm={() => void handleDeleteEntry()}
      >
        <p className="text-sm text-text2">
          {entry.saved
            ? t("settings.history.deleteConfirm.bodyStarred")
            : t("settings.history.deleteConfirm.body")}
        </p>
      </ConfirmDialog>
    </div>
  );
};
