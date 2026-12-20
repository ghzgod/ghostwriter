import React, { useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight } from "lucide-react";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { MarkdownContent } from "../../whats-new/MarkdownContent";
import {
  findReleaseNotesUpTo,
  type ReleaseNote,
} from "../../whats-new/releaseNotes";

interface VersionRowProps {
  note: ReleaseNote;
  installed: boolean;
  last: boolean;
}

const VersionRow: React.FC<VersionRowProps> = ({ note, installed, last }) => {
  const { t } = useTranslation();
  const panelId = useId();
  const [open, setOpen] = useState(installed);

  return (
    <div>
      <button
        type="button"
        aria-expanded={open}
        aria-controls={panelId}
        onClick={() => setOpen(!open)}
        data-row-size="1"
        className={`row-1 flex w-full cursor-pointer items-center gap-3 px-4 text-start transition-colors duration-150 hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:-outline-offset-2 focus-visible:outline-accent ${
          open && !last
            ? "rounded-none"
            : open
              ? "rounded-t-[10px]"
              : last
                ? "rounded-b-[10px]"
                : ""
        }`}
      >
        <span className="min-w-0 flex-1 truncate">
          <span className="tabular-nums">{note.version}</span>
          {installed && (
            <span className="ms-2 text-xs text-text2">
              {" "}
              {t("settings.about.versionHistory.installed")}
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
            <MarkdownContent markdown={note.markdown} />
          </div>
        )}
      </div>
    </div>
  );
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
          installed={note.version === version}
          last={index === notes.length - 1}
        />
      ))}
    </SettingsGroup>
  );
};
