import React, {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  ArrowRight,
  ChevronRight,
  ChevronsDownUp,
  ChevronsUpDown,
  CircleCheck,
  CircleDot,
  CircleHelp,
  Plus,
  Folder as FolderGlyph,
  FolderInput,
  FolderPlus,
  Pencil,
  Trash2,
  TriangleAlert,
} from "lucide-react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import {
  commands,
  events,
  type AliasReplace,
  type AskSensitivity,
  type ChangeKind,
  type CloseMatchMode,
  type LearnedEntry,
  type RecentWordChange,
  type SuggestedSwap,
  type WordCount,
  type WordMeta,
  type WordPriority,
} from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { isComposingKeyEvent } from "@/lib/utils/keyboard";
import { osType } from "@/lib/utils/os";
import { notify } from "@/stores/noticeStore";
import { usePageDataStore } from "@/stores/pageDataStore";
import {
  type DictionaryChange,
  useSettingsStore,
} from "@/stores/settingsStore";
import { formatDayLabel, formatTime } from "@/utils/dateFormat";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import { Dropdown, type DropdownOption } from "../../ui/Dropdown";
import { IconButton } from "../../ui/IconButton";
import { InfoTooltip } from "../../ui/InfoTooltip";
import { Input } from "../../ui/Input";
import { RestoreDefaults } from "../../ui/RestoreDefaults";
import { FillerWordRemoval } from "../FillerWordRemoval";
import { RestartRemoval } from "../RestartRemoval";
import { WordCorrectionThreshold } from "../debug/WordCorrectionThreshold";
import { SegmentedControl } from "../../ui/SegmentedControl";
import { SettingContainer } from "../../ui/SettingContainer";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { Tooltip } from "../../ui/Tooltip";
import { Switch } from "../../ui/Switch";
import {
  PRIORITIES,
  addWord,
  buildEntries,
  conflictPairs,
  conflictsOf,
  createFolder,
  deleteFolder,
  editWord,
  findConflicts,
  folderOf,
  groupEntries,
  mergeAdds,
  modeToSave,
  replaceMode,
  unsurePhrases,
  mergeInto,
  moveWordsToFolder,
  noteOrigin,
  normalizeFolders,
  normalizeWord,
  editConflict,
  proposedConflict,
  removeMeta,
  removeWord,
  removeWords,
  removeWordsFromFolders,
  renameFolder,
  renameMeta,
  renameWordInFolders,
  resolveConflict,
  learnedSince,
  staleLearnedPairs,
  rebaseEdit,
  type EntryFields,
  setAllFoldersCollapsed,
  setFolderCollapsed,
  setFolderIcon,
  setFolderPriority,
  setPriorityFor,
  setReplaceFor,
  sortByPriority,
  splitHeard,
  catchersOf,
  questionsFor,
  outvoted,
  openClashes,
  uniqueFolderName,
  type Conflict,
  type OpenClash,
  type ConflictPair,
  type DictionaryEntry,
  type DictionaryLists,
  type Folder,
  type LearnedSummary,
  type ProposedConflict,
} from "./dictionaryModel";
import { FolderIconPicker } from "./FolderIconPicker";
import { NumbersSection } from "./NumbersSection";
import { PriorityMarks } from "./PriorityMarks";
import { PatternsSection } from "./PatternsSection";
import { PunctuationSection } from "./PunctuationSection";
import { noteClass } from "./sectionStyles";

// More words than this and the list gets a filter field.
const FILTER_FROM = 12;
const MAX_WORD_LENGTH = 50;
// The most phrases a row lists in full before it counts the rest.
const MOST_IN_FULL = 20;
// The most context words a row states.
const MOST_CONTEXT = 12;
/** The Move To choice that takes words out of their folder. */
const NO_FOLDER = "\u0000none";

/** Marks an element words can be dropped on; the value is a folder name or NO_FOLDER. */
type DropProps = { "data-drop-target": string };
/** The Move To menu's last item: a new folder for the words. */
const NEW_FOLDER = "\u0000new";
/** The folder priority choice that leaves each word to its own. */
const NO_PRIORITY = "\u0000none";

/** Both lists as they are right now, read fresh so chained saves don't clash. */
const currentLists = (): DictionaryLists => {
  const settings = useSettingsStore.getState().settings;
  return {
    custom_words: settings?.custom_words ?? [],
    word_aliases: settings?.word_aliases ?? [],
  };
};

/** The folders as they are right now, read fresh so chained saves don't clash. */
const currentFolders = (): Folder[] =>
  normalizeFolders(useSettingsStore.getState().settings?.dictionary_folders);

/** The word records as they are right now, read fresh so chained saves don't clash. */
const currentMeta = (): WordMeta[] =>
  useSettingsStore.getState().settings?.dictionary_meta ?? [];

/** What stops an Add or Edit: the clash, its message and the merge button. */
interface FieldsConflict {
  message: string;
  mergeLabel: string;
  /** Null when merging would add nothing, so only the message shows. */
  onMerge: (() => void) | null;
}

interface FieldsProps {
  word: string;
  heard: string;
  onWord: (value: string) => void;
  onHeard: (value: string) => void;
  onEnter: () => void;
  onEscape?: () => void;
  autoFocus?: boolean;
  /**
   * The inline editor's own second line: the fields fill the first line,
   * `extra` and the buttons sit under them, so nothing runs off a narrow
   * window and the buttons never move.
   */
  stacked?: boolean;
  /** More fields, on the grid lines of the first two: their captions in
   *  the third row, the fields in the fourth. Stacked only. */
  extra?: React.ReactNode;
  conflict?: FieldsConflict | null;
  children: React.ReactNode;
}

// The word field, the "transcribed as" field, then the buttons: one row in the
// add card, two in the inline editor.
/**
 * The language of the example words in the fields: the first language the
 * person speaks that the app is translated into, else the app's own.
 */
const exampleLocale = (
  spoken: string[] | undefined,
  has: (code: string) => boolean,
  fallback: string,
): string => {
  for (const code of spoken ?? []) {
    if (/^zh-(Hant|HK|TW)$/.test(code) && has("zh-TW")) return "zh-TW";
    if (has(code)) return code;
    const base = code.split("-")[0];
    if (has(base)) return base;
  }
  return fallback;
};

const useExampleLocale = (): string => {
  const { i18n } = useTranslation();
  const spoken = useSettingsStore((state) => state.settings?.spoken_languages);
  return exampleLocale(
    spoken,
    (code) => i18n.hasResourceBundle(code, "translation"),
    i18n.language,
  );
};

const WordFields: React.FC<FieldsProps> = ({
  word,
  heard,
  onWord,
  onHeard,
  onEnter,
  onEscape,
  autoFocus,
  stacked = false,
  extra,
  conflict = null,
  children,
}) => {
  const { t } = useTranslation();
  const lng = useExampleLocale();
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (isComposingKeyEvent(e.nativeEvent)) return;
    if (e.key === "Enter") {
      e.preventDefault();
      onEnter();
    } else if (e.key === "Escape" && onEscape) {
      e.preventDefault();
      onEscape();
    }
  };
  // Reads left to right as a correction: what the model writes, then the word
  // it becomes. The mistake side is optional, so a lone word still adds.
  // A two-row grid: the captions on the first row, and the fields, the arrow
  // and the buttons on the second, all centered on one line. Each label is
  // `contents`, so its caption and field are grid items of their own.
  const captionClass = "row-start-1 text-xs text-text2";
  const fieldClass = "row-start-2 min-w-0 w-full";
  const fields = (
    <>
      <label className="contents">
        <span className={`${captionClass} col-start-1`}>
          {t("settings.dictionary.heardLabel")}
        </span>
        <Input
          type="text"
          className={`${fieldClass} col-start-1`}
          value={heard}
          onChange={(e) => onHeard(e.target.value)}
          onKeyDown={onKeyDown}
          placeholder={t("settings.dictionary.heardPlaceholder", { lng })}
        />
      </label>
      <ArrowRight
        className="col-start-2 row-start-2 size-4 text-text2 rtl:rotate-180"
        aria-hidden="true"
      />
      <label className="contents">
        <span className={`${captionClass} col-start-3`}>
          {t("settings.dictionary.wordLabel")}
        </span>
        <Input
          type="text"
          className={`${fieldClass} col-start-3`}
          value={word}
          autoFocus={autoFocus}
          maxLength={MAX_WORD_LENGTH}
          onChange={(e) => onWord(e.target.value)}
          onKeyDown={onKeyDown}
          placeholder={t("settings.dictionary.wordPlaceholder", { lng })}
        />
      </label>
    </>
  );
  const refusal = conflict && (
    <div
      role="alert"
      className="flex min-h-6 items-center gap-2 px-4 pb-2 text-xs text-neg"
    >
      <TriangleAlert size={16} className="flex-none" aria-hidden="true" />
      <span className="min-w-0 flex-1 text-balance">{conflict.message}</span>
      {conflict.onMerge && (
        <Button variant="secondary" onClick={conflict.onMerge}>
          {conflict.mergeLabel}
        </Button>
      )}
    </div>
  );
  const grid = "grid grid-rows-[auto_auto] items-center gap-x-2 gap-y-1";
  if (stacked)
    return (
      <div>
        <div className="flex flex-col gap-2 px-4 py-2">
          <div
            className={`${grid} grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]`}
          >
            {fields}
            {extra}
          </div>
          <div className="flex min-h-6 items-center justify-end gap-2">
            {children}
          </div>
        </div>
        {refusal}
      </div>
    );
  return (
    <div>
      <div
        className={`${grid} grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)_auto] min-h-11 px-4 py-2`}
        data-row-size="free"
      >
        {fields}
        <div className="col-start-4 row-start-2 flex items-center gap-2">
          {children}
        </div>
      </div>
      {refusal}
    </div>
  );
};

const STAGE_GLYPH = {
  Ask: CircleHelp,
  Suggest: CircleDot,
  Auto: CircleCheck,
} as const;

/** The stage glyph after a learned word, with one tooltip of what is known. */
const LearnedGlyph: React.FC<{ learned: LearnedSummary }> = ({ learned }) => {
  const { t } = useTranslation();
  const Glyph = STAGE_GLYPH[learned.stage];
  const stage = t(`settings.dictionary.learnedStage${learned.stage}`);
  const parts = [
    `${stage}.`,
    `${t("settings.dictionary.learnedChosen", { count: learned.confirmed })}.`,
  ];
  if (learned.rejected > 0) {
    parts.push(
      `${t("settings.dictionary.learnedRejected", { count: learned.rejected })}.`,
    );
  }
  if (learned.mics.length > 0) {
    parts.push(
      `${t("settings.dictionary.learnedMics", { list: learned.mics.join(", ") })}.`,
    );
  }
  if (learned.apps.length > 0) {
    parts.push(
      `${t("settings.dictionary.learnedApps", { list: learned.apps.join(", ") })}.`,
    );
  }
  return (
    <Tooltip text={parts.join(" ")}>
      <span
        role="img"
        tabIndex={0}
        aria-label={stage}
        data-stage={learned.stage}
        className={`inline-flex shrink-0 rounded-sm ${
          learned.stage === "Auto" ? "text-pos" : "text-text2"
        }`}
      >
        <Glyph className="size-4" strokeWidth={1.75} aria-hidden="true" />
      </span>
    </Tooltip>
  );
};

/** Opens downward from nothing to its full height as it mounts. */
const DropDown: React.FC<{ children: React.ReactNode }> = ({ children }) => {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const frame = requestAnimationFrame(() => setOpen(true));
    return () => cancelAnimationFrame(frame);
  }, []);
  return (
    <div
      data-drop-down={open ? "open" : "opening"}
      className={`grid transition-[grid-template-rows,opacity] duration-200 ease-out motion-reduce:transition-none ${
        open ? "grid-rows-[1fr] opacity-100" : "grid-rows-[0fr] opacity-0"
      }`}
    >
      {/* Clipped, not hidden: the cursor in a field scrolls a hidden overflow,
          and Save then slides down under the pointer as the rest opens. */}
      <div className="min-h-0 overflow-clip">{children}</div>
    </div>
  );
};

const WordRow: React.FC<{
  entry: DictionaryEntry;
  count?: WordCount;
  /** The mode in force for this entry. */
  mode: AliasReplace;
  /** Phrases replaced only when uncertain while the others always are. */
  unsure: string[];
  onEdit: () => void;
  onDelete: () => void;
  /** The pop-up menu behind the priority glyph. */
  priorityOptions: DropdownOption[];
  onPriority: (value: WordPriority) => void;
  /** What the warning glyph says when the entry is in a conflict. */
  conflictNote?: string | null;
  /** Where the entry came from, shown on the detail line's tooltip. */
  originNote?: string | null;
  /** A checkbox leads every row; only it toggles the selection. */
  selected: boolean;
  onToggle: () => void;
  /** Listed under a folder: indented 20px. */
  indent?: boolean;
  /** Folders exist, so the row can be dragged and moved. */
  moveOptions?: DropdownOption[];
  moveValue?: string | null;
  onMove?: (value: string) => void;
  dragging?: boolean;
  onDragStart?: (e: React.PointerEvent) => void;
  dropProps?: DropProps;
}> = ({
  entry,
  count,
  mode,
  unsure,
  onEdit,
  onDelete,
  priorityOptions,
  onPriority,
  conflictNote = null,
  originNote = null,
  selected,
  onToggle,
  indent = false,
  moveOptions,
  moveValue = null,
  onMove,
  dragging = false,
  onDragStart,
  dropProps,
}) => {
  const { t } = useTranslation();
  /** The detail line doesn't show everything, so its tooltip does. */
  const [cut, setCut] = useState(false);
  // The context words go for every phrase, so each rule states them.
  const onlyWith = entry.onlyWith ?? [];
  const contextWords = onlyWith.slice(0, MOST_CONTEXT);
  if (onlyWith.length > MOST_CONTEXT) contextWords.push("\u2026");
  const context = onlyWith.length
    ? t("settings.dictionary.onlyWith", { words: contextWords.join(", ") })
    : "";
  const heardAs = (key: string, heard: string[]) => {
    const [a, b] = heard;
    if (heard.length === 1)
      return t(`settings.dictionary.${key}One`, { a }) + context;
    return (
      (heard.length === 2
        ? t(`settings.dictionary.${key}Two`, { a, b })
        : t(`settings.dictionary.${key}More`, {
            a,
            b,
            count: heard.length - 2,
          })) + context
    );
  };
  const key =
    mode === "when_unsure"
      ? "aliasUnsure"
      : mode === "by_context" && !entry.onlyWith?.length
        ? "aliasContext"
        : "alias";
  /** The phrases under each rule. */
  const rules = (
    mode === "always" && unsure.length > 0
      ? [
          {
            rule: "alias",
            heard: entry.heard.filter((h) => !unsure.includes(h)),
          },
          { rule: "aliasUnsure", heard: unsure },
        ]
      : [{ rule: key, heard: entry.heard }]
  ).filter(({ heard }) => heard.length > 0);
  let uses = "";
  if (count && count.replaced > 0) {
    uses = t("settings.dictionary.fixed", { count: count.replaced });
  } else if (count && count.seen > 0) {
    uses = t("settings.dictionary.used", { count: count.seen });
  }
  const spellingHint = t("settings.dictionary.spellingHint");
  const sub =
    (rules.map(({ rule, heard }) => heardAs(rule, heard)).join(" · ") ||
      spellingHint) + uses;
  // What a language writes between two quoted phrases: "”, “".
  const nextPhrase = t("settings.dictionary.aliasMore", {
    a: "\n",
    b: "\n",
    count: 1,
  }).split("\n")[1];
  const most = Math.floor(MOST_IN_FULL / Math.max(rules.length, 1));
  const inFull = rules.map(({ rule, heard }) =>
    heardAs(
      rule,
      heard.length > most
        ? [heard.slice(0, most - 1).join(nextPhrase), ...heard.slice(most - 1)]
        : [heard.join(nextPhrase)],
    ),
  );
  if (inFull.length === 0) inFull.push(spellingHint);
  inFull[inFull.length - 1] += uses;
  const details = [...(cut ? inFull : []), ...(originNote ? [originNote] : [])];
  const line = useRef<HTMLDivElement>(null);
  // Asked when the row is reached, so the line is a stop for the Tab key by the
  // time it is next.
  const measure = () => {
    const el = line.current;
    if (el)
      setCut(
        el.scrollWidth > el.clientWidth ||
          rules.some(({ heard }) => heard.length > 2),
      );
  };
  return (
    <div
      data-row-size="2"
      data-row-depth={indent ? "1" : undefined}
      className={`row-2 flex items-center gap-0.5 pe-4 ${
        indent ? "ps-9" : "ps-4"
      } ${dragging ? "opacity-50" : ""}`}
      data-movable={onDragStart ? "" : undefined}
      onPointerDown={onDragStart}
      onPointerEnter={measure}
      onFocus={measure}
      {...dropProps}
    >
      <input
        type="checkbox"
        className="me-3 size-4 shrink-0 cursor-pointer accent-accent"
        checked={selected}
        onChange={onToggle}
        aria-label={t("settings.dictionary.selectWord", { word: entry.word })}
      />
      <Dropdown
        className="me-2"
        icon={<PriorityMarks level={entry.priority} />}
        ariaLabel={t("settings.dictionary.priorityOf", {
          word: entry.word,
          priority: t(
            `settings.dictionary.priority${capitalize(entry.priority)}`,
          ),
        })}
        options={priorityOptions}
        selectedValue={entry.priority}
        onSelect={(value) => onPriority(value as WordPriority)}
      />
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-center gap-1.5">
          <span dir="auto" className="truncate">
            {entry.word}
          </span>
          {conflictNote && (
            <Tooltip text={conflictNote}>
              <span
                role="img"
                tabIndex={0}
                aria-label={conflictNote}
                data-conflict=""
                className="inline-flex shrink-0 rounded-sm text-warn"
              >
                <TriangleAlert
                  className="size-4"
                  strokeWidth={1.75}
                  aria-hidden="true"
                />
              </span>
            </Tooltip>
          )}
          {entry.learned && <LearnedGlyph learned={entry.learned} />}
        </div>
        {/* A grid of its own: inline, its line box would move the row's text. */}
        <Tooltip
          className="grid! w-fit max-w-full"
          placement="below"
          text={
            details.length > 0
              ? details.map((line) => (
                  <span
                    key={line}
                    dir="auto"
                    className="block [overflow-wrap:anywhere]"
                  >
                    {line}
                  </span>
                ))
              : null
          }
        >
          <div
            ref={line}
            tabIndex={details.length > 0 ? 0 : undefined}
            className="mt-0.5 scroll-my-2 truncate rounded-sm text-xs text-text2"
          >
            {sub}
          </div>
        </Tooltip>
      </div>
      {moveOptions && onMove && (
        <Dropdown
          icon={<FolderInput size={16} aria-hidden="true" />}
          ariaLabel={t("settings.dictionary.moveWord", { word: entry.word })}
          options={moveOptions}
          selectedValue={moveValue}
          onSelect={onMove}
        />
      )}
      <IconButton
        onClick={onEdit}
        title={t("settings.dictionary.edit", { word: entry.word })}
      >
        <Pencil size={16} />
      </IconButton>
      <IconButton
        className="ms-2 -me-1.5"
        onClick={onDelete}
        title={t("settings.dictionary.delete", { word: entry.word })}
      >
        <Trash2 size={16} />
      </IconButton>
    </div>
  );
};

/** A folder's name field: Enter or leaving saves, Escape cancels. */
const FolderNameInput: React.FC<{
  initial: string;
  onCommit: (name: string) => void;
  onCancel: () => void;
}> = ({ initial, onCommit, onCancel }) => {
  const { t } = useTranslation();
  const [text, setText] = useState(initial);
  const finished = React.useRef(false);
  const commit = () => {
    if (finished.current) return;
    finished.current = true;
    onCommit(text);
  };
  return (
    <Input
      type="text"
      autoFocus
      className="-ms-2 min-w-0 flex-1"
      value={text}
      maxLength={MAX_WORD_LENGTH}
      aria-label={t("settings.dictionary.folderNameLabel")}
      onFocus={(e) => e.currentTarget.select()}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onChange={(e) => setText(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (isComposingKeyEvent(e.nativeEvent)) return;
        if (e.key === "Enter") {
          e.preventDefault();
          commit();
        } else if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          finished.current = true;
          onCancel();
        }
      }}
    />
  );
};

/** One folder's header row: chevron, icon, name, count, priority, rename, delete. */
const FolderHeader: React.FC<{
  folder: Folder;
  count: number;
  expanded: boolean;
  renaming: boolean;
  highlighted: boolean;
  onToggle: () => void;
  onStartRename: () => void;
  renameDraft: string | null;
  onRename: (name: string) => void;
  onCancelRename: () => void;
  onDelete: () => void;
  onIcon: (icon: string | null) => void;
  /** The folder's default priority menu. */
  priorityOptions: DropdownOption[];
  onPriority: (value: string) => void;
  dropProps: DropProps;
}> = ({
  folder,
  count,
  expanded,
  renaming,
  highlighted,
  onToggle,
  onStartRename,
  renameDraft,
  onRename,
  onCancelRename,
  onDelete,
  onIcon,
  priorityOptions,
  onPriority,
  dropProps,
}) => {
  const { t } = useTranslation();
  const pending = React.useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(pending.current), []);
  return (
    <div
      data-row-size="1"
      className="row-1 flex items-center px-1.5"
      data-folder={folder.name}
      {...dropProps}
    >
      <div
        className={`group flex h-8 min-w-0 flex-1 cursor-pointer items-center gap-1.5 rounded-[5px] px-2.5 transition-colors duration-150 ${
          highlighted
            ? "bg-[color-mix(in_srgb,var(--accent)_12%,transparent)] ring-1 ring-accent ring-inset"
            : "hover:bg-hover"
        }`}
        onClick={onToggle}
      >
        <button
          type="button"
          aria-expanded={expanded}
          aria-label={t(
            expanded
              ? "settings.dictionary.collapseFolder"
              : "settings.dictionary.expandFolder",
            { name: folder.name },
          )}
          className="me-2 grid size-4 shrink-0 cursor-pointer place-items-center rounded-sm text-text2 focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent rtl:-scale-x-100"
        >
          <ChevronRight
            size={16}
            strokeWidth={1.75}
            aria-hidden="true"
            className={`transition-transform duration-150 ease-out motion-reduce:transition-none ${
              expanded ? "rotate-90" : ""
            }`}
          />
        </button>
        <span className="me-1 grid w-6 shrink-0 place-items-center">
          <FolderIconPicker
            name={folder.name}
            icon={folder.icon}
            onIcon={onIcon}
          />
        </span>
        {renaming ? (
          <FolderNameInput
            initial={renameDraft ?? folder.name}
            onCommit={onRename}
            onCancel={onCancelRename}
          />
        ) : (
          <span
            dir="auto"
            className="min-w-0 flex-1 truncate text-[13px] font-medium"
            // A click on the name waits out a possible double-click (rename).
            onClick={(e) => {
              e.stopPropagation();
              clearTimeout(pending.current);
              pending.current = setTimeout(onToggle, 220);
            }}
            onDoubleClick={(e) => {
              e.stopPropagation();
              clearTimeout(pending.current);
              onStartRename();
            }}
          >
            {folder.name}
          </span>
        )}
        <span className="me-0.5 shrink-0 text-end text-[11px] text-text2 tabular-nums">
          {count}
        </span>
        <span
          className="flex items-center gap-0.5"
          onClick={(e) => e.stopPropagation()}
        >
          <Dropdown
            icon={<PriorityMarks level={folder.priority ?? "medium"} />}
            ariaLabel={t("settings.dictionary.folderPriority", {
              name: folder.name,
            })}
            options={priorityOptions}
            selectedValue={folder.priority ?? NO_PRIORITY}
            onSelect={onPriority}
          />
          <IconButton
            onClick={onStartRename}
            title={t("settings.dictionary.renameFolder", { name: folder.name })}
          >
            <Pencil size={16} />
          </IconButton>
          <IconButton
            className="ms-2 -me-1.5"
            onClick={onDelete}
            title={t("settings.dictionary.deleteFolder", { name: folder.name })}
          >
            <Trash2 size={16} />
          </IconButton>
        </span>
      </div>
    </div>
  );
};

const capitalize = (text: string) => text[0].toUpperCase() + text.slice(1);

/** "today 2:32 PM" and "yesterday 5:47 PM"; older days keep their name. */
/** Why a recent correction was made, for each kind of rewrite. */
const CHANGE_REASON: Record<ChangeKind, string> = {
  alias: "settings.dictionary.reasons.alias",
  close_match: "settings.dictionary.reasons.closeMatch",
  spelling: "settings.dictionary.reasons.spelling",
  name: "settings.dictionary.reasons.name",
  split: "settings.dictionary.reasons.split",
  learned: "settings.dictionary.reasons.learned",
};

/** A very long word cut short, so the time after it stays in view. */
const shortWord = (word: string) => {
  const letters = [...word];
  return letters.length > 24 ? `${letters.slice(0, 23).join("")}…` : word;
};

const whenLabel = (
  ms: number,
  lang: string,
  t: ReturnType<typeof useTranslation>["t"],
) => {
  const seconds = ms / 1000;
  const days = Math.round(
    (new Date().setHours(0, 0, 0, 0) - new Date(ms).setHours(0, 0, 0, 0)) /
      86_400_000,
  );
  const label = formatDayLabel(seconds, lang);
  return t("settings.dictionary.whenAt", {
    day: days <= 1 ? label.toLocaleLowerCase(lang) : label,
    time: formatTime(seconds, lang),
  });
};

type DictionarySection = "words" | "numbers" | "punctuation" | "patterns";
const SECTIONS: DictionarySection[] = [
  "words",
  "numbers",
  "punctuation",
  "patterns",
];
const SECTION_ID = "dictionary-section";

export const DictionarySettings: React.FC = () => {
  const { t, i18n } = useTranslation();
  const { getSetting, updateSetting, refreshSettings } = useSettings();
  const saveDictionary = useSettingsStore((s) => s.saveDictionary);
  const [newWord, setNewWord] = useState("");
  const [newHeard, setNewHeard] = useState("");
  const [editing, setEditing] = useState<string | null>(null);
  const [editWordText, setEditWordText] = useState("");
  const [editHeardText, setEditHeardText] = useState("");
  // Whether the mode was picked in the menu, even the one it already showed.
  const [editPicked, setEditPicked] = useState(false);
  // The mode chosen in the editor, null while the entry's own shows.
  const [editMode, setEditMode] = useState<AliasReplace | null>(null);
  const exampleLng = useExampleLocale();
  const [editOnlyWithText, setEditOnlyWithText] = useState("");
  const [addFolder, setAddFolder] = useState<string>(NO_FOLDER);
  const [section, setSection] = useState<DictionarySection>("words");
  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [confirmDelete, setConfirmDelete] = useState(false);
  // Read at startup and kept, so the page's sections are there from its
  // first frame; read again on each visit and when history changes.
  const counts = usePageDataStore((s) => s.dictionaryCounts);
  const everydayList = usePageDataStore((s) => s.everydayAliases);
  // Those among the phrases typed in the editor, which aren't saved yet.
  const [everydayTyped, setEverydayTyped] = useState<string[]>([]);
  const everyday = useMemo(
    () => new Set([...everydayList, ...everydayTyped]),
    [everydayList, everydayTyped],
  );
  const recent = usePageDataStore((s) => s.recentWordChanges);
  const learned = usePageDataStore((s) => s.learned);
  const loadLearned = usePageDataStore((s) => s.loadLearned);
  const forgetInStore = usePageDataStore((s) => s.forgetLearned);
  const retryForgetting = usePageDataStore((s) => s.retryForgetting);
  const loadStats = usePageDataStore((s) => s.loadDictionaryStats);
  // Folders only group the list. `creatingFolder` holds the proposed name and
  // the words to file in it.
  const [creatingFolder, setCreatingFolder] = useState<{
    name: string;
    words: string[];
  } | null>(null);
  // Counts the folders started, so a failed save restores only the newest.
  const creations = useRef(0);
  // The words that go into the folder being named, when it was asked for
  // from a Move To menu.
  // `draft` is a new name that wasn't saved, to show in the field again.
  const [renaming, setRenaming] = useState<{
    folder: string;
    draft: string | null;
  } | null>(null);
  const [dragWords, setDragWords] = useState<string[] | null>(null);
  const [dropOver, setDropOver] = useState<string | null>(null);
  // Where the pointer is while words are dragged, for the chip under it.
  const [dragAt, setDragAt] = useState<{ x: number; y: number } | null>(null);
  // Ends the drag in progress: removes its window listeners.
  const stopDragging = useRef<(() => void) | null>(null);
  useEffect(() => () => stopDragging.current?.(), []);
  const [priorityFilter, setPriorityFilter] = useState<"all" | WordPriority>(
    "all",
  );
  const [sortMode, setSortMode] = useState<"name" | "high" | "low">("name");

  const customWords = getSetting("custom_words");
  const wordAliases = getSetting("word_aliases");
  const closeMatch = getSetting("close_match_mode") ?? "when_unsure";
  const markReplaced = getSetting("mark_replaced_words") ?? false;
  const learnEdits = getSetting("learn_from_edits") ?? true;
  const suggestions = getSetting("suggested_swaps") ?? [];
  // The recording pill's edit box is macOS only.
  const isMac = osType() === "macos";
  const namesByContext = getSetting("names_by_context") ?? true;
  const askEnabled = getSetting("ask_when_unsure") ?? false;
  const askSensitivity = getSetting("ask_sensitivity") ?? "balanced";
  const answerSecs = getSetting("unsure_answer_secs") ?? 30;
  const cardLimitSecs = getSetting("unsure_card_limit_secs") ?? 2;
  const storedFolders = getSetting("dictionary_folders");
  const folders = useMemo(
    () => normalizeFolders(storedFolders),
    [storedFolders],
  );
  const anyCollapsed = folders.some((f) => f.collapsed);

  const storedMeta = getSetting("dictionary_meta");
  const lists = useMemo<DictionaryLists>(
    () => ({
      custom_words: customWords ?? [],
      word_aliases: wordAliases ?? [],
    }),
    [customWords, wordAliases],
  );
  const entries = useMemo(
    () =>
      buildEntries(lists, learned, {
        meta: storedMeta ?? [],
        folders,
      }),
    [lists, learned, storedMeta, folders],
  );
  const conflicts = useMemo(() => findConflicts(lists), [lists]);
  const pairs = useMemo(() => conflictPairs(conflicts), [conflicts]);

  // Answers happen in another window, so read again when this one regains focus.
  useEffect(() => {
    void loadLearned();
    const onFocus = () => void loadLearned();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [loadLearned]);

  /** Forgets every learned pair of the given entries, then reads again. */
  const forgetPairs = async (pairs: { heard: string; meant: string }[]) => {
    if (pairs.length > 0) await forgetInStore(pairs);
  };

  useEffect(() => {
    void loadStats();
    const unlisten = events.historyUpdatePayload.listen(() => {
      void loadStats();
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [loadStats]);

  const countFor = useCallback(
    (word: string) =>
      counts.find((c) => c.word === word) ??
      counts.find((c) => c.word.toLowerCase() === word.toLowerCase()),
    [counts],
  );

  /** Saves the lists with the details and folders that go with them. A change
   * to more than one of them is one write, saved whole or not at all. */
  const saveEntries = async (
    next: DictionaryLists,
    meta?: WordMeta[],
    folders?: Folder[],
    renamed?: { to: string; questions: SuggestedSwap[] },
  ): Promise<boolean> => {
    const before = currentLists();
    const change: DictionaryChange = {};
    if (next.custom_words !== before.custom_words)
      change.custom_words = next.custom_words;
    if (next.word_aliases !== before.word_aliases)
      change.word_aliases = next.word_aliases;
    if (meta) change.dictionary_meta = meta;
    if (folders) change.dictionary_folders = folders;
    if (Object.keys(change).length === 0) return saveDictionary(change);
    const saved = await saveDictionary(change, renamed);
    if (saved) void retryForgetting();
    void loadStats();
    return saved;
  };

  const editFolders = (change: (current: Folder[]) => Folder[]) =>
    saveDictionary({ dictionary_folders: change(currentFolders()) });

  const editMeta = (change: (current: WordMeta[]) => WordMeta[]) =>
    void saveDictionary({ dictionary_meta: change(currentMeta()) });

  const setPriority = (words: string[], priority: WordPriority) =>
    editMeta((m) => setPriorityFor(m, words, priority));

  /** The learned pairs, read again: one can have been learned since the page
   * opened. */
  const freshLearned = async () => {
    await loadLearned();
    return usePageDataStore.getState().learned;
  };

  /** Saves `next`, where the entries `gone` are deleted: their details, folder
   * places and learned pairs go with them. `mergedInto` is the entry that took
   * them over, if one did: then `known` are the pairs it could take over, and
   * one learned later stays. */
  const saveWithout = async (
    next: DictionaryLists,
    gone: string[],
    mergedInto?: string,
    known?: LearnedEntry[],
  ) => {
    const folders = currentFolders();
    const saved = await saveEntries(
      next,
      removeMeta(currentMeta(), gone),
      gone.some((w) => folderOf(folders, w) !== null)
        ? removeWordsFromFolders(folders, gone)
        : undefined,
      mergedInto === undefined
        ? undefined
        : {
            to: mergedInto,
            questions: gone.flatMap((word) =>
              questionsFor(next, known ?? [], word, mergedInto),
            ),
          },
    );
    if (!saved) return false;
    // Every pair that leads to a deleted word: its row leaves out the ones
    // another word's rule wins over.
    const removed = (known ?? (await freshLearned()))
      .filter((item) =>
        gone.some((w) => item.meant.toLowerCase() === w.toLowerCase()),
      )
      .map(({ heard, meant }) => ({ heard, meant }));
    await forgetPairs(removed);
    return true;
  };

  const word = normalizeWord(newWord);
  const conflictMessage = (c: ProposedConflict) =>
    t(`settings.dictionary.conflict${capitalize(c.kind)}`, { other: c.other });
  // What the new entry would clash with, shown as it is typed.
  const addClash = word
    ? proposedConflict(lists, word, splitHeard(newHeard))
    : null;
  // The folder a new word goes into; it stays picked for the next word.
  const addTarget = folders.some((f) => f.name === addFolder)
    ? addFolder
    : NO_FOLDER;
  /** Empties the new word fields once saved, keeping what was typed since. */
  const clearAdded = async (save: Promise<boolean>) => {
    const sent = { word: newWord, heard: newHeard };
    if (!(await save)) return;
    setNewWord((now) => (now === sent.word ? "" : now));
    setNewHeard((now) => (now === sent.heard ? "" : now));
  };
  const add = () => {
    if (!word || addClash) return;
    const known = entries.some(
      (e) => e.word.toLowerCase() === word.toLowerCase(),
    );
    void clearAdded(
      saveEntries(
        addWord(currentLists(), word, splitHeard(newHeard)),
        known ? undefined : noteOrigin(currentMeta(), word, "you", Date.now()),
        addTarget === NO_FOLDER
          ? undefined
          : moveWordsToFolder(currentFolders(), [word], addTarget),
      ),
    );
  };
  const mergeAdd = () => {
    if (!addClash) return;
    void clearAdded(
      saveEntries(
        mergeInto(currentLists(), addClash.other, word, splitHeard(newHeard)),
      ),
    );
  };

  const modeFor = (entry: DictionaryEntry): AliasReplace =>
    replaceMode(entry, everyday);

  const fieldsOf = (entry: DictionaryEntry): EntryFields => ({
    word: entry.word,
    heard: entry.heard,
    replace: modeFor(entry),
    onlyWith: entry.onlyWith ?? [],
  });
  // The entry as it was when the editor opened, and which opening this is.
  const opened = useRef<EntryFields | null>(null);
  const editSession = useRef(0);
  // The opening whose save is under way: its editor takes no input meanwhile.
  const [savingSession, setSavingSession] = useState<number | null>(null);
  const whileSaving = async (session: number, save: () => Promise<void>) => {
    setSavingSession(session);
    try {
      await save();
    } finally {
      setSavingSession((current) => (current === session ? null : current));
    }
  };

  // The phrases its fields were filled with, so their own commas part nothing.
  const [editKnown, setEditKnown] = useState<
    Pick<EntryFields, "heard" | "onlyWith">
  >({ heard: [], onlyWith: [] });

  const startEdit = (entry: DictionaryEntry) => {
    opened.current = fieldsOf(entry);
    setEditKnown(opened.current);
    editSession.current += 1;
    setEditMode(null);
    setEditPicked(false);
    setEditing(entry.word);
    setEditWordText(entry.word);
    setEditHeardText(entry.heard.join(", "));
    setEditOnlyWithText((entry.onlyWith ?? []).join(", "));
  };
  // Until one is chosen, the mode follows the phrases as typed and the entry,
  // whose priority or folder can change while the editor is open. The first context word moves a rule
  // that waits for doubt to By Context, so the word alone is enough.
  const editedEntry = entries.find((e) => e.word === editing);
  const editHeard = splitHeard(editHeardText, editKnown.heard);
  const typedKey = editing === null ? "[]" : JSON.stringify(editHeard);
  useEffect(() => {
    const typed: string[] = JSON.parse(typedKey);
    if (typed.length === 0) return;
    let current = true;
    commands
      .getEverydayAliases(typed)
      .then((found) => {
        if (current && Array.isArray(found))
          setEverydayTyped(found.map((phrase) => phrase.toLowerCase()));
      })
      .catch(() => {}); // The rule shown follows the saved phrases alone.
    return () => {
      current = false;
    };
  }, [typedKey]);
  const entryMode = editedEntry
    ? modeFor({ ...editedEntry, heard: editHeard })
    : "always";
  const firstContext =
    editOnlyWithText.trim() !== "" && !editedEntry?.onlyWith?.length;
  const editReplace =
    editMode ??
    (entryMode === "when_unsure" && firstContext ? "by_context" : entryMode);
  const editOnlyWith = (text: string) => {
    if (editMode === "when_unsure" && !editOnlyWithText.trim() && text.trim())
      setEditMode("by_context");
    setEditOnlyWithText(text);
  };
  const cancelEdit = () => setEditing(null);
  // Left as it was, a word keeps its spelling, whatever is in it.
  const editedWord =
    editWordText === editing ? editing : normalizeWord(editWordText);
  const editClash =
    editing !== null && editedWord
      ? editConflict(lists, editing, editedWord, editHeard, learned)
      : null;
  /** The entry being edited as the lists have it now. */
  const currentEntry = () =>
    buildEntries(currentLists(), learned, {
      meta: currentMeta(),
      folders: currentFolders(),
    }).find((e) => e.word === editing);
  /** The typed fields, applied to `entry` as it is now. `before` is the entry
   * as this editor opened it: another one can open while a save waits. */
  const rebased = (
    before: EntryFields | null,
    entry: DictionaryEntry | undefined,
  ): EntryFields => {
    const typed: EntryFields = {
      word: editedWord,
      heard: editHeard,
      replace: editReplace,
      onlyWith: splitHeard(editOnlyWithText, editKnown.onlyWith),
    };
    return entry && before ? rebaseEdit(before, fieldsOf(entry), typed) : typed;
  };
  /** Closes the editor, unless another one has been opened since. */
  const closeEditor = (session: number) => {
    if (session === editSession.current) setEditing(null);
  };

  // The editor stays open, with what was typed, until the edit is saved.
  const mergeEdit = async () => {
    if (editing === null || !editClash) return;
    const session = editSession.current;
    const before = opened.current;
    await whileSaving(session, async () => {
      const known = await freshLearned();
      const lists = currentLists();
      const entry = currentEntry();
      const { heard } = rebased(before, entry);
      const saved = await saveWithout(
        mergeInto(removeWord(lists, editing), editClash.other, editedWord, [
          ...heard,
          ...learnedSince(lists, entry, known),
        ]),
        [editing],
        editClash.other,
        known,
      );
      if (saved) closeEditor(session);
    });
  };
  const saveEdit = async () => {
    if (editing === null || !editedWord || editClash) return;
    const session = editSession.current;
    const before = opened.current;
    await whileSaving(session, async () => {
      const known = await freshLearned();
      const lists = currentLists();
      // An entry added meanwhile can have taken the name or a phrase; the
      // editor stays open and shows it.
      if (editConflict(lists, editing, editedWord, editHeard, known)) return;
      const entry = currentEntry();
      const next = rebased(before, entry);
      const folders = currentFolders();
      const renamed = editing.toLowerCase() !== next.word.toLowerCase();
      const edited = editWord(
        lists,
        editing,
        next.word,
        renamed
          ? [...next.heard, ...learnedSince(lists, entry, known)]
          : next.heard,
        modeToSave(entry, entryMode, next, editPicked),
        next.onlyWith,
      );
      const saved = await saveEntries(
        edited,
        editing === editedWord
          ? undefined
          : renameMeta(currentMeta(), editing, editedWord),
        editing === editedWord || folderOf(folders, editing) === null
          ? undefined
          : renameWordInFolders(folders, editing, editedWord),
        editing === editedWord
          ? undefined
          : {
              to: editedWord,
              questions: renamed
                ? questionsFor(edited, known, editing, editedWord)
                : [],
            },
      );
      if (!saved) return;
      if (entry) {
        await forgetPairs(
          staleLearnedPairs(entry, known, next.word, next.heard),
        );
      }
      closeEditor(session);
    });
  };

  // A fix typed twice in the Ghost Bar waits here; nothing changes until
  // the person adds it.
  const acceptSuggestion = async (
    swap: SuggestedSwap,
    insteadOf: string[] = [],
  ) => {
    const result = await commands.acceptSuggestedSwap(
      swap.heard,
      swap.word,
      insteadOf,
    );
    if (result.status !== "ok") {
      console.error("Failed to save the suggestion:", result.error);
      notify({ title: t("errors.settingNotSaved") });
      return false;
    }
    const added = result.data;
    if (!added) {
      notify({
        title: t("settings.dictionary.suggestedClash", {
          heard: swap.heard,
          word: swap.word,
        }),
      });
    }
    await refreshSettings();
    void loadStats();
    return added;
  };

  const dismissSuggestion = async (swap: SuggestedSwap) => {
    await commands.dismissSuggestedSwap(swap.heard, swap.word);
    await refreshSettings();
  };

  // A learned or suggested word for a phrase another entry already rewrites
  // is a question: which word should the phrase become?
  const plainSuggestions = suggestions.filter(
    (swap) => catchersOf(lists, swap.heard, swap.word).length === 0,
  );
  const clashes = openClashes(lists, suggestions, learned);
  const namesOf = (words: string[]) =>
    new Intl.ListFormat(i18n.language, { type: "unit" }).format(words);
  const keepCurrent = async (clash: OpenClash) => {
    await forgetPairs(clash.learned);
    if (clash.suggested) await dismissSuggestion(clash);
  };
  const useClashWord = async (clash: OpenClash) => {
    // Worked out first: accepting takes the phrase from the entry that has it.
    const lost = outvoted(lists, learned, clash.heard, clash.word);
    if (await acceptSuggestion(clash, clash.current)) await forgetPairs(lost);
    if (clash.learned.length > 0) await loadLearned();
  };

  const undo = async (change: RecentWordChange) => {
    try {
      const result = await commands.undoWordChange(
        change.entry_id,
        change.from,
        change.to,
        change.at ?? null,
      );
      if (result.status !== "ok") throw new Error(String(result.error));
      if (result.data === false)
        notify({ title: t("settings.dictionary.undoError") });
      await refreshSettings();
    } catch (error) {
      console.error("Failed to undo word change:", error);
      notify({ title: t("settings.dictionary.undoFailed") });
    }
    void loadStats();
  };

  const needle = filter.trim().toLowerCase();
  const textFiltering = needle !== "" && entries.length > FILTER_FROM;
  const matched = entries.filter(
    (e) =>
      (priorityFilter === "all" || e.priority === priorityFilter) &&
      (!textFiltering ||
        e.word.toLowerCase().includes(needle) ||
        e.heard.some((h) => h.toLowerCase().includes(needle))),
  );
  const shown =
    sortMode === "name" ? matched : sortByPriority(matched, sortMode === "low");

  const filtering = textFiltering || priorityFilter !== "all";
  const { groups, unfiled } = groupEntries(shown, folders, filtering);
  // What is on screen: words in a closed folder are out of sight.
  const visible = [
    ...unfiled,
    ...groups.flatMap((g) => (g.expanded ? g.entries : [])),
  ];

  const selectedEntries = entries.filter((e) => selected.has(e.word));
  const selectedWords = selectedEntries.map((e) => e.word);
  const shownSelected = visible.filter((e) => selected.has(e.word)).length;
  const allShownSelected =
    visible.length > 0 && shownSelected === visible.length;
  const canSetReplace = selectedEntries.some((e) => e.heard.length > 0);

  const hasSelection = selectedEntries.length > 0;
  const clearSelection = () => {
    setSelected(new Set());
    setConfirmDelete(false);
  };
  // Escape clears the selection, unless the dialog or the inline editor has it.
  useEffect(() => {
    if (!hasSelection || confirmDelete || editing !== null) return;
    const onKey = (e: KeyboardEvent) => {
      // A dialog that just closed on this key has claimed it.
      if (
        e.key === "Escape" &&
        !e.defaultPrevented &&
        !isComposingKeyEvent(e)
      ) {
        setSelected(new Set());
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [hasSelection, confirmDelete, editing]);
  const toggleSelected = (word: string) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (!next.delete(word)) next.add(word);
      return next;
    });
  const toggleAll = () =>
    setSelected((prev) => {
      const next = new Set(prev);
      for (const e of visible) {
        if (allShownSelected) next.delete(e.word);
        else next.add(e.word);
      }
      return next;
    });
  const applyReplace = (value: string) =>
    void saveEntries(
      setReplaceFor(
        currentLists(),
        selectedWords,
        value as AliasReplace,
        selectedEntries,
      ),
    );
  const deleteSelected = () => {
    void saveWithout(removeWords(currentLists(), selectedWords), selectedWords);
    clearSelection();
  };

  const closeMatchOptions: { value: CloseMatchMode; label: string }[] = [
    { value: "off", label: t("settings.dictionary.closeMatchOff") },
    {
      value: "when_unsure",
      label: t("settings.dictionary.closeMatchWhenUnsure"),
    },
    { value: "always", label: t("settings.dictionary.closeMatchAlways") },
  ];

  const priorityOptions: DropdownOption[] = PRIORITIES.map((p) => ({
    value: p,
    label: t(`settings.dictionary.priority${capitalize(p)}`),
  }));
  const priorityFilterOptions: DropdownOption[] = [
    { value: "all", label: t("settings.dictionary.priorityAll") },
    ...PRIORITIES.map((p) => ({
      value: p,
      label: t(`settings.dictionary.priorityOnly${capitalize(p)}`),
    })),
  ];
  const sortOptions: DropdownOption[] = [
    { value: "name", label: t("settings.dictionary.sortName") },
    { value: "high", label: t("settings.dictionary.sortHigh") },
    { value: "low", label: t("settings.dictionary.sortLow") },
  ];
  const folderPriorityOptions: DropdownOption[] = [
    { value: NO_PRIORITY, label: t("settings.dictionary.folderPriorityNone") },
    ...PRIORITIES.map((p) => ({
      value: p,
      label: t(`settings.dictionary.priorityOnly${capitalize(p)}`),
    })),
  ];

  /** What the warning on a row says, from that row's side of the conflict. */
  const conflictNoteFor = (word: string, first = false): string | null => {
    const all = conflictsOf(conflicts, word);
    const mine = first ? all.slice(0, 1) : all;
    if (mine.length === 0) return null;
    const is = (a: string, b: string) =>
      a.trim().toLowerCase() === b.trim().toLowerCase();
    return mine
      .map((c: Conflict) => {
        if (c.kind === "same") {
          return t("settings.dictionary.conflictSame", {
            other: is(c.entry, word) ? c.other : c.entry,
          });
        }
        return is(c.entry, word)
          ? t("settings.dictionary.conflictIsWord", { other: c.other })
          : t("settings.dictionary.conflictReplaced", { other: c.entry });
      })
      .join(" ");
  };

  /** The notice's explanation: the loop spelled out, else the one clash. */
  const conflictPairNote = (pair: ConflictPair): string | null => {
    const is = (a: string, b: string) =>
      a.trim().toLowerCase() === b.trim().toLowerCase();
    const heardBy = (word: string) =>
      pair.conflicts.find((c) => c.kind === "heard" && is(c.entry, word));
    const a = heardBy(pair.first);
    const b = heardBy(pair.second);
    if (a?.heard && b?.heard) {
      return t("settings.dictionary.conflictLoop", {
        a: pair.first,
        x: a.heard,
        b: pair.second,
        y: b.heard,
      });
    }
    return conflictNoteFor(pair.first, true);
  };

  const originNoteFor = (entry: DictionaryEntry): string | null => {
    if (!entry.origin || entry.addedAt == null) return null;
    const added = new Date(entry.addedAt);
    const date = new Intl.DateTimeFormat(i18n.language, {
      month: "short",
      day: "numeric",
      ...(added.getFullYear() === new Date().getFullYear()
        ? {}
        : { year: "numeric" }),
    }).format(added);
    return t(`settings.dictionary.origin${capitalize(entry.origin)}`, { date });
  };

  /** Keeps one side of a conflict and folds the other into it. */
  const resolvePair = async (pair: ConflictPair, keep: "first" | "second") => {
    const [kept, gone] =
      keep === "first" ? [pair.first, pair.second] : [pair.second, pair.first];
    const known = await freshLearned();
    await saveWithout(
      resolveConflict(currentLists(), pair, keep, known),
      [gone],
      kept,
      known,
    );
  };

  const sortedFolders = [...folders].sort((a, b) =>
    a.name.localeCompare(b.name, undefined, { sensitivity: "base" }),
  );
  const moveOptions: DropdownOption[] = [
    ...sortedFolders.map((f) => ({ value: f.name, label: f.name })),
    ...(folders.length > 0
      ? [{ value: NO_FOLDER, label: t("settings.dictionary.notInFolder") }]
      : []),
    {
      value: NEW_FOLDER,
      // Drawn like the Model Scores language menu's Add Language.
      label: (
        <span className="flex items-center gap-2">
          <Plus className="size-4 text-text2" aria-hidden="true" />
          {t("settings.dictionary.newFolder")}
        </span>
      ),
      separatorBefore: folders.length > 0,
      disabled: creatingFolder !== null,
    },
  ];
  const startNewFolder = (words: string[]) => {
    creations.current += 1;
    setCreatingFolder({
      name: uniqueFolderName(
        currentFolders(),
        t("settings.dictionary.newFolder"),
      ),
      words,
    });
  };
  const moveTo = async (words: string[], target: string) => {
    if (target === NEW_FOLDER) {
      startNewFolder(words);
      return;
    }
    const dest = target === NO_FOLDER ? null : target;
    const current = currentFolders();
    const moving = words.filter((w) => folderOf(current, w) !== dest);
    if (moving.length === 0) return;
    if (!(await editFolders((f) => moveWordsToFolder(f, moving, dest)))) return;
    const word = moving[0];
    const count = moving.length;
    let title: string;
    if (dest === null) {
      title =
        count === 1
          ? t("settings.dictionary.movedWordOut", { word })
          : t("settings.dictionary.movedCountOut", { count });
    } else {
      title =
        count === 1
          ? t("settings.dictionary.movedWordTo", { word, folder: dest })
          : t("settings.dictionary.movedCountTo", { count, folder: dest });
    }
    notify({ title, level: "done" });
  };

  // Rows move with pointer events, not HTML drag and drop: the window's
  // native file drop handler takes every drag over the webview, so a drop
  // never reaches the page.
  const startDrag = (e: React.PointerEvent, word: string) => {
    if (e.button !== 0 || stopDragging.current) return;
    // React passes up events from a row's open menu, which is portaled out.
    if (!e.currentTarget.contains(e.target as Node)) return;
    const control = (e.target as HTMLElement).closest(
      "input, button, select, textarea, a, [role=button], [role=combobox]",
    );
    if (control) return;
    const words = selected.has(word) ? [...selected] : [word];
    const from = { x: e.clientX, y: e.clientY };
    let at = from;
    let started = false;
    let over: string | null = null;
    let frame = 0;
    // The list scrolls with the page, so dragging near its edge scrolls it.
    let scroller: HTMLElement | null = e.currentTarget.parentElement;
    while (
      scroller &&
      !/(auto|scroll)/.test(getComputedStyle(scroller).overflowY)
    ) {
      scroller = scroller.parentElement;
    }

    const hitTest = () => {
      const under = document.elementFromPoint(at.x, at.y);
      over =
        under?.closest<HTMLElement>("[data-drop-target]")?.dataset.dropTarget ??
        null;
      setDropOver(over);
    };
    const autoScroll = () => {
      frame = 0;
      if (!started || !scroller) return;
      const box = scroller.getBoundingClientRect();
      const edge = 48;
      let step = 0;
      if (at.y < box.top + edge) step = -Math.ceil((box.top + edge - at.y) / 4);
      else if (at.y > box.bottom - edge)
        step = Math.ceil((at.y - (box.bottom - edge)) / 4);
      if (step === 0) return;
      const before = scroller.scrollTop;
      scroller.scrollTop += step;
      if (scroller.scrollTop !== before) hitTest();
      frame = requestAnimationFrame(autoScroll);
    };
    const finish = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", finish);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("scroll", onScroll, true);
      cancelAnimationFrame(frame);
      document.body.style.removeProperty("user-select");
      document.documentElement.classList.remove("dragging-words");
      stopDragging.current = null;
      setDragWords(null);
      setDropOver(null);
      setDragAt(null);
    };
    const onMove = (ev: PointerEvent) => {
      at = { x: ev.clientX, y: ev.clientY };
      if (!started) {
        if (Math.hypot(at.x - from.x, at.y - from.y) < 4) return;
        started = true;
        window.getSelection()?.removeAllRanges();
        document.body.style.userSelect = "none";
        document.documentElement.classList.add("dragging-words");
        setDragWords(words);
      }
      setDragAt(at);
      hitTest();
      if (!frame) frame = requestAnimationFrame(autoScroll);
    };
    // A wheel scroll moves the list under a still pointer.
    const onScroll = () => {
      if (started) hitTest();
    };
    const onUp = (ev: PointerEvent) => {
      let target: string | null = null;
      if (started) {
        at = { x: ev.clientX, y: ev.clientY };
        hitTest();
        target = over;
      }
      finish();
      if (target !== null) void moveTo(words, target);
    };
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") finish();
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", finish);
    window.addEventListener("keydown", onKey);
    window.addEventListener("scroll", onScroll, true);
    stopDragging.current = finish;
  };
  // Keeps the chip beside the pointer and inside the window: it flips to the
  // pointer's other side near the right or bottom edge.
  const placeChip = (chip: HTMLDivElement | null) => {
    if (!chip || !dragAt) return;
    const gap = 4;
    const { width, height } = chip.getBoundingClientRect();
    let left = dragAt.x + 12;
    if (left + width > window.innerWidth - gap) left = dragAt.x - 12 - width;
    let top = dragAt.y + 10;
    if (top + height > window.innerHeight - gap) top = dragAt.y - 10 - height;
    chip.style.left = `${Math.max(gap, left)}px`;
    chip.style.top = `${Math.max(gap, top)}px`;
  };
  /** Marks a folder (by name) or the unfiled area (NO_FOLDER) as a drop target. */
  const dropProps = (target: string): DropProps => ({
    "data-drop-target": target,
  });

  const rowProps = (entry: DictionaryEntry, home: string | null) => ({
    entry,
    count: countFor(entry.word),
    mode: modeFor(entry),
    unsure: unsurePhrases(entry, everyday),
    selected: selected.has(entry.word),
    onToggle: () => toggleSelected(entry.word),
    onEdit: () => (editing === entry.word ? cancelEdit() : startEdit(entry)),
    onDelete: () => {
      void saveWithout(removeWord(currentLists(), entry.word), [entry.word]);
    },
    priorityOptions,
    onPriority: (value: WordPriority) => setPriority([entry.word], value),
    conflictNote: conflictNoteFor(entry.word),
    originNote: originNoteFor(entry),
    ...(folders.length > 0
      ? {
          moveOptions,
          moveValue: home ?? NO_FOLDER,
          onMove: (value: string) => void moveTo([entry.word], value),
          dragging: dragWords?.includes(entry.word) ?? false,
          onDragStart: (e: React.PointerEvent) => startDrag(e, entry.word),
          dropProps: dropProps(home ?? NO_FOLDER),
        }
      : {}),
  });

  const askOptions: { value: AskSensitivity; label: string }[] = [
    { value: "less", label: t("settings.dictionary.askLess") },
    { value: "balanced", label: t("settings.dictionary.askBalanced") },
    { value: "more", label: t("settings.dictionary.askMore") },
  ];

  const secondsLabel = (secs: number) =>
    secs === 60
      ? t("settings.dictionary.askMinute")
      : t("settings.dictionary.askSeconds", { count: secs });
  const answerTimeOptions = [10, 20, 30, 60].map((secs) => ({
    value: String(secs),
    label: secondsLabel(secs),
  }));
  const cardLimitOptions = [1, 2, 3, 5].map((secs) => ({
    value: String(secs),
    label: secondsLabel(secs),
  }));
  const replaceOptions: {
    value: AliasReplace;
    label: string;
    description: string;
  }[] = [
    {
      value: "always",
      label: t("settings.dictionary.replaceAlways"),
      description: t("settings.dictionary.replaceAlwaysHint"),
    },
    {
      value: "when_unsure",
      label: t("settings.dictionary.replaceWhenUnsure"),
      description: t("settings.dictionary.replaceWhenUnsureHint"),
    },
    {
      value: "by_context",
      label: t("settings.dictionary.replaceByContext"),
      description: t("settings.dictionary.replaceByContextHint"),
    },
  ];

  const renderEntry = (entry: DictionaryEntry, home: string | null) => {
    const row = <WordRow {...rowProps(entry, home)} indent={home !== null} />;
    if (editing !== entry.word)
      return <React.Fragment key={entry.word}>{row}</React.Fragment>;
    // The fields open below the row, lined up with the word: the row's start
    // padding, the checkbox and the priority menu, less the fields' own 16px.
    return (
      <div key={entry.word} data-editing="">
        {row}
        <DropDown>
          <div className={home !== null ? "ps-[84px]" : "ps-16"}>
            {editFields}
          </div>
        </DropDown>
      </div>
    );
  };

  const editFields = editing !== null && (
    <fieldset
      className="min-w-0"
      disabled={savingSession === editSession.current}
    >
      <WordFields
        word={editWordText}
        heard={editHeardText}
        onWord={setEditWordText}
        onHeard={setEditHeardText}
        onEnter={saveEdit}
        onEscape={cancelEdit}
        autoFocus
        stacked
        conflict={
          editClash && {
            message: conflictMessage(editClash),
            mergeLabel: t("settings.dictionary.mergeInto", {
              name: editClash.other,
            }),
            onMerge: mergeAdds(
              removeWord(lists, editing),
              editClash.other,
              editedWord,
              editHeard,
            )
              ? mergeEdit
              : null,
          }
        }
        extra={
          editHeard.length > 0 && (
            <>
              <span
                aria-hidden="true"
                className="col-start-1 row-start-3 mt-1 text-xs text-text2"
              >
                {t("settings.dictionary.replaceLabel")}
              </span>
              <div
                role="group"
                className="col-start-1 row-start-4 grid justify-self-start"
                aria-label={t("settings.dictionary.replaceLabel")}
              >
                <Dropdown
                  options={replaceOptions}
                  selectedValue={editReplace}
                  onSelect={(value) => {
                    setEditMode(value as AliasReplace);
                    setEditPicked(true);
                  }}
                />
              </div>
              <span className="col-start-3 row-start-3 mt-1 flex items-center gap-1 text-xs text-text2">
                <span aria-hidden="true">
                  {t("settings.dictionary.onlyWithLabel")}
                </span>
                <InfoTooltip text={t("settings.dictionary.onlyWithHint")} />
              </span>
              <Input
                type="text"
                data-only-with
                className="col-start-3 row-start-4 w-full min-w-0"
                value={editOnlyWithText}
                onChange={(e) => editOnlyWith(e.target.value)}
                onKeyDown={(e) => {
                  if (isComposingKeyEvent(e.nativeEvent)) return;
                  if (e.key === "Enter") {
                    e.preventDefault();
                    saveEdit();
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    cancelEdit();
                  }
                }}
                placeholder={t("settings.dictionary.onlyWithPlaceholder", {
                  lng: exampleLng,
                })}
                aria-label={t("settings.dictionary.onlyWithLabel")}
              />
            </>
          )
        }
      >
        <Button variant="secondary" onClick={cancelEdit}>
          {t("settings.dictionary.cancel")}
        </Button>
        <Button disabled={!editedWord || !!editClash} onClick={saveEdit}>
          {t("settings.dictionary.save")}
        </Button>
      </WordFields>
    </fieldset>
  );

  const lang = i18n.language;

  return (
    <SettingsPage
      title={t("settings.dictionary.title")}
      // Across from the title, so the page's sections start where every
      // other page's do.
      aside={
        <SegmentedControl
          ariaLabel={t("settings.dictionary.sections.label")}
          idPrefix={SECTION_ID}
          value={section}
          onChange={(value) => setSection(value as DictionarySection)}
          options={SECTIONS.map((value) => ({
            value,
            label: t(`settings.dictionary.sections.${value}`),
          }))}
        />
      }
    >
      <div
        role="tabpanel"
        aria-labelledby={`${SECTION_ID}-tab-${section}`}
        className="flex flex-col gap-5"
      >
        {section === "words" && (
          <>
            <SettingsGroup title={t("settings.dictionary.addTitle")}>
              <WordFields
                word={newWord}
                heard={newHeard}
                onWord={setNewWord}
                onHeard={setNewHeard}
                onEnter={add}
                conflict={
                  addClash && {
                    message: conflictMessage(addClash),
                    mergeLabel: t("settings.dictionary.mergeInto", {
                      name: addClash.other,
                    }),
                    onMerge: mergeAdds(
                      lists,
                      addClash.other,
                      word,
                      splitHeard(newHeard),
                    )
                      ? mergeAdd
                      : null,
                  }
                }
              >
                {folders.length > 0 && (
                  <Dropdown
                    className="shrink-0"
                    icon={
                      <FolderInput
                        size={16}
                        aria-hidden="true"
                        className={
                          addTarget === NO_FOLDER ? undefined : "text-accent"
                        }
                      />
                    }
                    ariaLabel={
                      addTarget === NO_FOLDER
                        ? t("settings.dictionary.addToFolder")
                        : t("settings.dictionary.addToFolderNamed", {
                            name: addTarget,
                          })
                    }
                    options={[
                      {
                        value: NO_FOLDER,
                        label: t("settings.dictionary.notInFolder"),
                      },
                      ...sortedFolders.map((f) => ({
                        value: f.name,
                        label: f.name,
                      })),
                    ]}
                    selectedValue={addTarget}
                    onSelect={setAddFolder}
                  />
                )}
                <Button
                  variant="secondary"
                  className="min-w-16"
                  disabled={!word || !!addClash}
                  onClick={add}
                >
                  {t("settings.dictionary.add")}
                </Button>
              </WordFields>
            </SettingsGroup>

            {clashes.length > 0 && (
              <SettingsGroup
                title={t("settings.dictionary.clashTitle")}
                description={t("settings.dictionary.clashHint")}
              >
                {clashes.map((clash) => {
                  // Several names need the width of the row: the question
                  // goes under the phrase, and the button leaves them to it.
                  const several = clash.current.length > 1;
                  const question = t("settings.dictionary.clashChoice", {
                    current: namesOf(clash.current),
                    word: clash.word,
                  });
                  const keep = t("settings.dictionary.keepWord", {
                    word: namesOf(clash.current),
                  });
                  const use = t("settings.dictionary.useWord", {
                    word: clash.word,
                  });
                  return (
                    <div
                      key={`${clash.heard}|${clash.word}`}
                      data-clash
                      data-row-size={several ? "2" : "1"}
                      className={`${several ? "row-2" : "row-1"} flex items-center gap-2 px-4`}
                    >
                      <div
                        className={`flex min-w-0 flex-1 ${several ? "flex-col" : "items-center gap-1.5"}`}
                      >
                        <span
                          dir="auto"
                          title={clash.heard}
                          className={`truncate text-text2 ${several ? "" : "max-w-[45%] shrink-0"}`}
                        >
                          {clash.heard}
                        </span>
                        {!several && (
                          <ArrowRight
                            className="size-4 shrink-0 text-muted rtl:rotate-180"
                            aria-hidden="true"
                          />
                        )}
                        <span title={question} className="truncate">
                          {question}
                        </span>
                      </div>
                      <Button
                        variant="ghost"
                        className="max-w-44 shrink-0"
                        title={keep}
                        aria-label={keep}
                        onClick={() => void keepCurrent(clash)}
                      >
                        <span className="truncate">
                          {several ? t("settings.dictionary.keepWords") : keep}
                        </span>
                      </Button>
                      <Button
                        variant="secondary"
                        className="max-w-44 shrink-0"
                        title={use}
                        onClick={() => void useClashWord(clash)}
                      >
                        <span className="truncate">{use}</span>
                      </Button>
                    </div>
                  );
                })}
              </SettingsGroup>
            )}

            {plainSuggestions.length > 0 && (
              <SettingsGroup
                title={t("settings.dictionary.suggestedTitle")}
                description={t("settings.dictionary.suggestedHint")}
              >
                {plainSuggestions.map((swap) => (
                  <div
                    key={`${swap.heard}|${swap.word}`}
                    data-suggestion
                    data-row-size="1"
                    className="row-1 flex items-center gap-2 px-4"
                  >
                    <div className="flex min-w-0 flex-1 items-center gap-1.5">
                      <span dir="auto" className="truncate text-text2">
                        {swap.heard}
                      </span>
                      <ArrowRight
                        className="size-4 shrink-0 text-muted rtl:rotate-180"
                        aria-hidden="true"
                      />
                      <span dir="auto" className="truncate">
                        {swap.word}
                      </span>
                    </div>
                    <Button
                      variant="ghost"
                      onClick={() => void dismissSuggestion(swap)}
                    >
                      {t("settings.dictionary.dismiss")}
                    </Button>
                    <Button
                      variant="secondary"
                      className="min-w-16"
                      onClick={() => void acceptSuggestion(swap)}
                    >
                      {t("settings.dictionary.add")}
                    </Button>
                  </div>
                ))}
              </SettingsGroup>
            )}

            {entries.length > 0 && (
              <SettingsGroup
                title={t("settings.dictionary.yourWords")}
                actions={
                  <div className="flex items-center gap-2">
                    {entries.length > 1 && (
                      <>
                        <Dropdown
                          options={priorityFilterOptions}
                          selectedValue={priorityFilter}
                          onSelect={(value) =>
                            setPriorityFilter(value as "all" | WordPriority)
                          }
                        />
                        <Dropdown
                          options={sortOptions}
                          selectedValue={sortMode}
                          onSelect={(value) =>
                            setSortMode(value as "name" | "high" | "low")
                          }
                        />
                      </>
                    )}
                    {entries.length > FILTER_FROM && (
                      <Input
                        type="search"
                        className="w-40"
                        value={filter}
                        onChange={(e) => setFilter(e.target.value)}
                        placeholder={t("settings.dictionary.filter")}
                        aria-label={t("settings.dictionary.filter")}
                      />
                    )}
                    {folders.length > 0 && (
                      <IconButton
                        title={t(
                          anyCollapsed
                            ? "settings.dictionary.expandAll"
                            : "settings.dictionary.collapseAll",
                        )}
                        onClick={() =>
                          editFolders((f) =>
                            setAllFoldersCollapsed(f, !anyCollapsed),
                          )
                        }
                      >
                        {anyCollapsed ? (
                          <ChevronsUpDown size={16} />
                        ) : (
                          <ChevronsDownUp size={16} />
                        )}
                      </IconButton>
                    )}
                    <IconButton
                      title={t("settings.dictionary.newFolder")}
                      disabled={creatingFolder !== null}
                      onClick={() => startNewFolder([])}
                    >
                      <FolderPlus size={16} />
                    </IconButton>
                  </div>
                }
                header={
                  hasSelection && (
                    <>
                      <label className="flex h-5 min-w-0 flex-1 cursor-pointer items-center gap-3">
                        <input
                          type="checkbox"
                          className="size-4 shrink-0 cursor-pointer accent-accent"
                          checked={allShownSelected}
                          ref={(el) => {
                            if (el) {
                              el.indeterminate =
                                shownSelected > 0 && !allShownSelected;
                            }
                          }}
                          onChange={
                            allShownSelected ? clearSelection : toggleAll
                          }
                          aria-label={t("settings.dictionary.selectAll")}
                        />
                        <span className="truncate text-sm font-semibold">
                          {t("settings.dictionary.selectedCount", {
                            count: selectedEntries.length,
                          })}
                        </span>
                      </label>
                      <div className="flex items-center gap-2 self-center">
                        <Dropdown
                          className="shrink-0"
                          options={moveOptions}
                          selectedValue={null}
                          triggerLabel={t("settings.dictionary.moveTo")}
                          onSelect={(value) =>
                            void moveTo(selectedWords, value)
                          }
                        />
                        <Dropdown
                          className="shrink-0"
                          options={priorityOptions}
                          selectedValue={null}
                          triggerLabel={t("settings.dictionary.setPriority")}
                          onSelect={(value) =>
                            setPriority(selectedWords, value as WordPriority)
                          }
                        />
                        <Dropdown
                          className="shrink-0"
                          options={replaceOptions}
                          selectedValue={null}
                          triggerLabel={t("settings.dictionary.setReplace")}
                          disabled={!canSetReplace}
                          onSelect={applyReplace}
                        />
                        <Button
                          variant="secondary"
                          className="shrink-0 enabled:!text-neg"
                          onClick={() => setConfirmDelete(true)}
                        >
                          {t("settings.dictionary.deleteSelected")}
                        </Button>
                      </div>
                    </>
                  )
                }
              >
                {pairs.length > 0 && (
                  <section
                    aria-label={t("settings.dictionary.conflictsTitle")}
                    data-conflicts=""
                    className="flex flex-col gap-2 bg-[color-mix(in_srgb,var(--warn)_10%,transparent)] px-4 py-3"
                  >
                    <div className="flex items-center gap-1.5 text-sm font-medium">
                      <TriangleAlert
                        size={16}
                        strokeWidth={1.75}
                        className="text-warn"
                        aria-hidden="true"
                      />
                      {t("settings.dictionary.conflictsTitle")}
                    </div>
                    {pairs.map((pair) => (
                      <div
                        key={`${pair.first}|${pair.second}`}
                        data-conflict-pair=""
                        className="flex flex-wrap items-center gap-x-3 gap-y-1.5"
                      >
                        <div className="min-w-0 flex-1 basis-56">
                          <div className="truncate text-sm">
                            {t("settings.dictionary.conflictPair", {
                              a: pair.first,
                              b: pair.second,
                            })}
                          </div>
                          <div className="mt-0.5 text-xs text-text2">
                            {conflictPairNote(pair)}
                          </div>
                        </div>
                        <div className="flex shrink-0 items-center gap-2">
                          {([pair.first, pair.second] as const).map(
                            (word, i) => (
                              <Button
                                key={word}
                                variant="secondary"
                                className="max-w-48"
                                title={word}
                                aria-label={t("settings.dictionary.keepNamed", {
                                  word,
                                })}
                                onClick={() =>
                                  resolvePair(
                                    pair,
                                    i === 0 ? "first" : "second",
                                  )
                                }
                              >
                                <span className="block truncate">
                                  {t("settings.dictionary.keepNamed", { word })}
                                </span>
                              </Button>
                            ),
                          )}
                        </div>
                      </div>
                    ))}
                  </section>
                )}
                {creatingFolder !== null && (
                  <div className="px-1.5 py-0.5">
                    <div className="flex h-8 items-center gap-1.5 rounded-[5px] px-2.5">
                      <span
                        className="me-2 size-4 shrink-0"
                        aria-hidden="true"
                      />
                      <span className="me-1 grid w-6 shrink-0 place-items-center">
                        <FolderGlyph
                          size={16}
                          strokeWidth={1.75}
                          className="text-text2"
                          aria-hidden="true"
                        />
                      </span>
                      <FolderNameInput
                        initial={creatingFolder.name}
                        onCommit={(name) => {
                          const { words } = creatingFolder;
                          const creation = creations.current;
                          setCreatingFolder(null);
                          if (name.trim()) {
                            void editFolders((f) => {
                              const made = uniqueFolderName(f, name.trim());
                              const added = createFolder(f, name);
                              return words.length > 0
                                ? moveWordsToFolder(added, words, made)
                                : added;
                            }).then((saved) => {
                              // The field comes back with the typed name.
                              if (!saved && creations.current === creation)
                                setCreatingFolder({ name, words });
                            });
                          }
                        }}
                        onCancel={() => setCreatingFolder(null)}
                      />
                    </div>
                  </div>
                )}
                {/* Loose words first, so a closed folder at the end never looks
              like it holds them. */}
                {unfiled.map((entry) => renderEntry(entry, null))}
                {groups.map((group) => (
                  <React.Fragment key={`folder:${group.folder.name}`}>
                    <FolderHeader
                      folder={group.folder}
                      count={group.entries.length}
                      expanded={group.expanded}
                      renaming={renaming?.folder === group.folder.name}
                      highlighted={dropOver === group.folder.name}
                      onToggle={() =>
                        editFolders((f) =>
                          setFolderCollapsed(
                            f,
                            group.folder.name,
                            !group.folder.collapsed,
                          ),
                        )
                      }
                      renameDraft={renaming?.draft ?? null}
                      onStartRename={() =>
                        setRenaming({ folder: group.folder.name, draft: null })
                      }
                      onIcon={(icon) =>
                        editFolders((f) =>
                          setFolderIcon(f, group.folder.name, icon),
                        )
                      }
                      onRename={(name) => {
                        setRenaming(null);
                        void editFolders((f) =>
                          renameFolder(f, group.folder.name, name),
                        ).then((saved) => {
                          if (saved) return;
                          const folder = group.folder.name;
                          setRenaming((now) => now ?? { folder, draft: name });
                        });
                      }}
                      onCancelRename={() => setRenaming(null)}
                      onDelete={() =>
                        editFolders((f) => deleteFolder(f, group.folder.name))
                      }
                      priorityOptions={folderPriorityOptions}
                      onPriority={(value) =>
                        editFolders((f) =>
                          setFolderPriority(
                            f,
                            group.folder.name,
                            value === NO_PRIORITY
                              ? null
                              : (value as WordPriority),
                          ),
                        )
                      }
                      dropProps={dropProps(group.folder.name)}
                    />
                    {group.expanded &&
                      group.entries.map((entry) =>
                        renderEntry(entry, group.folder.name),
                      )}
                  </React.Fragment>
                ))}
                {dragWords && folders.length > 0 && (
                  <div className="px-1.5 py-1" {...dropProps(NO_FOLDER)}>
                    <div
                      className={`flex h-8 items-center justify-center rounded-[5px] border border-dashed border-edge text-[13px] text-text2 ${
                        dropOver === NO_FOLDER
                          ? "bg-[color-mix(in_srgb,var(--accent)_12%,transparent)] ring-1 ring-accent ring-inset"
                          : ""
                      }`}
                    >
                      {t("settings.dictionary.notInFolder")}
                    </div>
                  </div>
                )}
                {dragWords &&
                  dragAt &&
                  createPortal(
                    <div
                      ref={placeChip}
                      data-drag-chip=""
                      className="pointer-events-none fixed z-[9999] max-w-[240px] truncate rounded-[10px] bg-group px-2.5 py-1 font-ui text-[13px] text-text shadow-[0_0_0_0.5px_var(--edge),0_8px_24px_rgba(0,0,0,0.28)]"
                    >
                      {dragWords.length === 1
                        ? dragWords[0]
                        : t("settings.dictionary.dragCount", {
                            count: dragWords.length,
                          })}
                    </div>,
                    document.body,
                  )}
              </SettingsGroup>
            )}

            <Dialog
              open={confirmDelete}
              title={t("settings.dictionary.deleteSelectedTitle", {
                count: selectedEntries.length,
              })}
              closeLabel={t("common.close")}
              onOpenChange={setConfirmDelete}
              footer={
                <>
                  <Button
                    variant="secondary"
                    onClick={() => setConfirmDelete(false)}
                  >
                    {t("settings.dictionary.cancel")}
                  </Button>
                  <Button variant="danger" onClick={deleteSelected}>
                    {t("settings.dictionary.deleteSelected")}
                  </Button>
                </>
              }
            >
              <p className="text-sm text-text2">
                {selectedWords.slice(0, 8).join(", ")}
                {selectedWords.length > 8 ? "…" : ""}
              </p>
            </Dialog>

            <SettingsGroup title={t("settings.dictionary.automatic")}>
              <SettingContainer
                settingKeys={["close_match_mode"]}
                title={t("settings.dictionary.closeMatch")}
                description={t("settings.dictionary.closeMatchHint")}
                grouped
              >
                <Dropdown
                  options={closeMatchOptions}
                  selectedValue={closeMatch}
                  onSelect={(value) =>
                    void updateSetting(
                      "close_match_mode",
                      value as CloseMatchMode,
                    )
                  }
                />
              </SettingContainer>
              <SettingContainer
                settingKeys={["names_by_context"]}
                title={t("settings.dictionary.namesByContext")}
                description={t("settings.dictionary.namesByContextHint")}
                grouped
                control="free"
              >
                <Switch
                  checked={namesByContext}
                  ariaLabel={t("settings.dictionary.namesByContext")}
                  onChange={(checked) =>
                    void updateSetting("names_by_context", checked)
                  }
                />
              </SettingContainer>
              <SettingContainer
                settingKeys={["mark_replaced_words"]}
                title={t("settings.dictionary.markReplaced")}
                description={t("settings.dictionary.markReplacedHint")}
                grouped
                control="free"
              >
                <Switch
                  checked={markReplaced}
                  ariaLabel={t("settings.dictionary.markReplaced")}
                  onChange={(checked) =>
                    void updateSetting("mark_replaced_words", checked)
                  }
                />
              </SettingContainer>
              {isMac && (
                <SettingContainer
                  settingKeys={["learn_from_edits"]}
                  title={t("settings.dictionary.learnEdits")}
                  description={t("settings.dictionary.learnEditsHint")}
                  grouped
                  control="free"
                >
                  <Switch
                    checked={learnEdits}
                    ariaLabel={t("settings.dictionary.learnEdits")}
                    onChange={(checked) =>
                      void updateSetting("learn_from_edits", checked)
                    }
                  />
                </SettingContainer>
              )}
              <WordCorrectionThreshold grouped={true} />
            </SettingsGroup>

            <SettingsGroup title={t("settings.dictionary.cleanupTitle")}>
              <FillerWordRemoval grouped={true} />
              <RestartRemoval grouped={true} />
            </SettingsGroup>

            <SettingsGroup title={t("settings.dictionary.askTitle")}>
              <SettingContainer
                settingKeys={["ask_when_unsure"]}
                title={t("settings.dictionary.askToggle")}
                description={t("settings.dictionary.askToggleHint")}
                grouped
                control="free"
              >
                <Switch
                  checked={askEnabled}
                  ariaLabel={t("settings.dictionary.askToggle")}
                  onChange={(checked) =>
                    void updateSetting("ask_when_unsure", checked)
                  }
                />
              </SettingContainer>
              <SettingContainer
                settingKeys={["ask_sensitivity"]}
                title={t("settings.dictionary.askHowOften")}
                description={t("settings.dictionary.askHowOftenHint")}
                grouped
                disabled={!askEnabled}
              >
                <Dropdown
                  options={askOptions}
                  selectedValue={askSensitivity}
                  disabled={!askEnabled}
                  onSelect={(value) =>
                    void updateSetting(
                      "ask_sensitivity",
                      value as AskSensitivity,
                    )
                  }
                />
              </SettingContainer>
              <SettingContainer
                settingKeys={["unsure_answer_secs"]}
                title={t("settings.dictionary.askAnswerTime")}
                description={t("settings.dictionary.askAnswerTimeHint")}
                grouped
                disabled={!askEnabled}
              >
                <Dropdown
                  options={answerTimeOptions}
                  selectedValue={String(answerSecs)}
                  disabled={!askEnabled}
                  onSelect={(value) =>
                    void updateSetting("unsure_answer_secs", Number(value))
                  }
                />
              </SettingContainer>
              <SettingContainer
                settingKeys={["unsure_card_limit_secs"]}
                title={t("settings.dictionary.askCardLimit")}
                description={t("settings.dictionary.askCardLimitHint")}
                grouped
                disabled={!askEnabled}
              >
                <Dropdown
                  options={cardLimitOptions}
                  selectedValue={String(cardLimitSecs)}
                  disabled={!askEnabled}
                  onSelect={(value) =>
                    void updateSetting("unsure_card_limit_secs", Number(value))
                  }
                />
              </SettingContainer>
            </SettingsGroup>

            {recent.length > 0 && (
              <>
                <SettingsGroup
                  title={t("settings.dictionary.recent")}
                  actions={
                    <span className="text-[11px] text-text2">
                      {t("settings.dictionary.thisWeek")}
                    </span>
                  }
                >
                  {recent.map((change) => (
                    <div
                      key={`${change.entry_id}|${change.from}|${change.to}|${change.at}`}
                      data-row-size="2"
                      className="row-2 flex items-center gap-2 px-4"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="flex min-w-0 items-center gap-1.5">
                          <span dir="auto" className="truncate text-text2">
                            {change.from}
                          </span>
                          <ArrowRight
                            className="size-4 shrink-0 text-muted rtl:rotate-180"
                            aria-hidden="true"
                          />
                          <span dir="auto" className="truncate">
                            {change.to}
                          </span>
                        </div>
                        <div className="mt-0.5 truncate text-xs text-text2">
                          {t(CHANGE_REASON[change.kind], {
                            word: shortWord(change.to),
                            when: whenLabel(change.timestamp, lang, t),
                          })}
                        </div>
                      </div>
                      <Button
                        variant="secondary"
                        className="min-w-16"
                        title={t("settings.dictionary.undoTitle")}
                        onClick={() => void undo(change)}
                      >
                        {t("settings.dictionary.undo")}
                      </Button>
                    </div>
                  ))}
                </SettingsGroup>
                <p className={noteClass}>
                  {t("settings.dictionary.recentNote")}
                </p>
              </>
            )}
          </>
        )}
        {section === "numbers" && <NumbersSection />}
        {section === "punctuation" && <PunctuationSection />}
        {section === "patterns" && <PatternsSection />}
      </div>
      <RestoreDefaults />
    </SettingsPage>
  );
};
