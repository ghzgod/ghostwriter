import React, { useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight } from "lucide-react";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { MarkdownContent } from "../../whats-new/MarkdownContent";
import { useUpdateStore } from "@/stores/updateStore";
import {
  findOfferedReleaseNotes,
  findReleaseNotesUpTo,
  type ReleaseNote,
} from "../../whats-new/releaseNotes";

interface VersionRowProps {
  note: ReleaseNote;
  /** Marks the running version, or one an update would bring. */
  mark?: "installed" | "notInstalled";
  /** Whether the row is at the card's top or bottom edge, whose corners are round. */
  first?: boolean;
  last?: boolean;
}

const VersionRow: React.FC<VersionRowProps> = ({ note, mark, first, last }) => {
  const { t } = useTranslation();
  const panelId = useId();
  const [open, setOpen] = useState(mark !== undefined);

  return (
    <div>
      <button
        type="button"
        aria-expanded={open}
        aria-controls={panelId}
        onClick={() => setOpen(!open)}
        data-row-size="1"
        className={`row-1 flex w-full cursor-pointer items-center gap-3 px-4 text-start transition-colors duration-150 hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:-outline-offset-2 focus-visible:outline-accent ${
          first ? "rounded-t-[10px]" : ""
        } ${last && !open ? "rounded-b-[10px]" : ""}`}
      >
        <span className="min-w-0 flex-1 truncate">
          <bdi dir="ltr" className="tabular-nums">
            {note.version}
          </bdi>
          {mark && (
            <span
              className={`ms-2 text-xs ${
                mark === "installed"
                  ? "text-text2"
                  : "font-semibold text-accent-text"
              }`}
            >
              {" "}
              {t(`settings.about.versionHistory.${mark}`)}
            </span>
          )}
        </span>
        <ChevronRight
          className={`-me-[6px] size-4 flex-none text-text2 transition-transform duration-150 motion-reduce:transition-none ${
            open ? "rotate-90" : "rtl:rotate-180"
          }`}
          aria-hidden="true"
        />
      </button>
      <div id={panelId} hidden={!open}>
        {open && (
          <div className="px-4 pt-1 pb-3 text-sm text-text2 [&_li]:text-text2 [&_p]:text-text2">
            {note.markdown ? (
              <MarkdownContent markdown={note.markdown} />
            ) : (
              <p>{t("settings.about.versionHistory.nothingMajor")}</p>
            )}
          </div>
        )}
      </div>
    </div>
  );
};

/** What the offered update brings, one open row per version not installed yet. */
export const OfferedVersions: React.FC<{ version: string }> = ({ version }) => {
  const { updateAvailable, newVersion, offeredNotes } = useUpdateStore();
  const notes = useMemo(
    () =>
      updateAvailable && offeredNotes
        ? findOfferedReleaseNotes(offeredNotes, version, newVersion)
        : [],
    [updateAvailable, offeredNotes, version, newVersion],
  );

  return notes.map((note, index) => (
    <VersionRow
      key={note.version}
      note={note}
      mark="notInstalled"
      last={index === notes.length - 1}
    />
  ));
};

/** One disclosure row per bundled release note, newest first, none newer than the running app. */
export const VersionHistory: React.FC<{ version: string }> = ({ version }) => {
  const { t } = useTranslation();
  const notes = useMemo(
    () => (version ? findReleaseNotesUpTo(version) : []),
    [version],
  );

  if (notes.length === 0) return null;

  return (
    <SettingsGroup title={t("settings.about.versionHistory.title")}>
      {notes.map((note, index) => (
        <VersionRow
          key={note.version}
          note={note}
          first={index === 0}
          mark={note.version === version ? "installed" : undefined}
          last={index === notes.length - 1}
        />
      ))}
    </SettingsGroup>
  );
};
