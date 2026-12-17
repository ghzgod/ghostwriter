import React, { Children, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight } from "lucide-react";
import { SettingsGroup } from "./SettingsGroup";

/** Which pages have their More Options open; kept for the session, not saved. */
const openPages = new Map<string, boolean>();

interface MoreOptionsProps {
  /** Names the page, so its open state survives moving between pages. */
  pageId: string;
  children: React.ReactNode;
}

/**
 * The last group on a page: a card whose only visible row is a "More Options"
 * button. Opening it reveals the rarely changed rows inside the same card. The
 * rows stay mounted while it is closed, so Restore Defaults still sees them.
 * A single row is shown as it is: a disclosure that hides one row only adds a
 * click.
 */
export const MoreOptions: React.FC<MoreOptionsProps> = ({
  pageId,
  children,
}) => {
  const { t } = useTranslation();
  const panelId = useId();
  const [open, setOpen] = useState(() => openPages.get(pageId) ?? false);

  if (Children.toArray(children).length < 2)
    return <SettingsGroup>{children}</SettingsGroup>;

  const toggle = () => {
    const next = !open;
    openPages.set(pageId, next);
    setOpen(next);
  };

  return (
    <SettingsGroup>
      <button
        type="button"
        aria-expanded={open}
        aria-controls={panelId}
        onClick={toggle}
        className={`flex min-h-11 w-full cursor-pointer items-center gap-3 px-4 py-2 text-start transition-colors duration-150 hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:-outline-offset-2 focus-visible:outline-accent ${
          open ? "rounded-t-[10px]" : "rounded-[10px]"
        }`}
      >
        <span className="min-w-0 flex-1">
          {t("settings.moreOptions.title")}
        </span>
        <ChevronRight
          className={`-me-[6px] size-4 flex-none text-text2 transition-transform duration-150 motion-reduce:transition-none ${
            open ? "rotate-90" : "rtl:rotate-180"
          }`}
          aria-hidden="true"
        />
      </button>
      <div id={panelId} hidden={!open}>
        <div className="inset-rows">{children}</div>
      </div>
    </SettingsGroup>
  );
};
