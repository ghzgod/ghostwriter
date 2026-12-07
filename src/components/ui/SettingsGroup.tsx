import React, {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useState,
} from "react";
import { createPortal } from "react-dom";

/**
 * True while the page this group sits on is switched off. Rows dim to 60% and
 * stop taking input, but the card fill, headings and footnotes stay as they are.
 */
export const RowsOffContext = createContext(false);

/**
 * What the trailing controls in one group share (pop-ups, shortcut fields and
 * push buttons): each reports the width it needs, and every one is drawn at
 * the widest, so their leading edges line up down the group as in System
 * Settings.
 */
interface GroupWidths {
  report: (id: string, width: number | null) => void;
  widthFor: (own: number) => number;
}

export const GroupWidthsContext = createContext<GroupWidths | null>(null);

const useGroupWidths = (): GroupWidths => {
  const [widths, setWidths] = useState<Record<string, number>>({});
  const report = useCallback((id: string, width: number | null) => {
    setWidths((prev) => {
      if (width === null) {
        if (!(id in prev)) return prev;
        const next = { ...prev };
        delete next[id];
        return next;
      }
      return prev[id] === width ? prev : { ...prev, [id]: width };
    });
  }, []);
  return useMemo(
    () => ({
      report,
      widthFor: (own) => Math.max(own, ...Object.values(widths)),
    }),
    [report, widths],
  );
};

interface SettingsGroupProps {
  title?: string;
  description?: string;
  /** Trailing content on the title row, e.g. column headings. */
  actions?: React.ReactNode;
  /** When set, replaces the whole title row in place at the same height. */
  header?: React.ReactNode;
  /** The rows dim and lock themselves when the page is off (some stay live). */
  rowsHandleOff?: boolean;
  children: React.ReactNode;
}

/**
 * The toolbar band above the scrolling page (macOS only; App provides the
 * element). While it is set, a page draws its title and aside there instead
 * of at the top of its own content.
 */
export const ToolbarSlotContext = createContext<HTMLElement | null>(null);

/** A heading above a grouped inset list: rows on the raised group surface. */
export const SettingsGroup: React.FC<SettingsGroupProps> = ({
  title,
  description,
  actions,
  header,
  rowsHandleOff = false,
  children,
}) => {
  const off = useContext(RowsOffContext);
  const lock = off && !rowsHandleOff;
  const groupWidths = useGroupWidths();
  return (
    <section>
      {title && header ? (
        <div className="mb-2 flex h-5 items-start gap-2 ps-4 pe-4">
          {header}
        </div>
      ) : title && actions ? (
        <div className="mb-2 flex h-5 items-start gap-2 ps-4 pe-4">
          <h2 className="min-w-0 flex-1 text-sm leading-5 font-semibold text-text">
            {title}
          </h2>
          {/* Centred on the 20px row, so a taller button overhangs both sides and the row stays a plain heading's height. */}
          <div className="self-center">{actions}</div>
        </div>
      ) : (
        title && (
          <h2 className="mb-2 ms-4 text-sm leading-5 font-semibold text-text">
            {title}
          </h2>
        )
      )}
      {description && (
        <p className="-mt-1 mb-2 ms-4 text-xs text-text2">{description}</p>
      )}
      {/* Only the rows share widths; a pop-up in the title row keeps its own. */}
      <GroupWidthsContext.Provider value={groupWidths}>
        <div className="rounded-[10px] bg-group shadow-[var(--group-shadow)]">
          {/* Dividers start at the row text, as in System Settings. */}
          <div
            className={`inset-rows${lock ? " [&>*]:opacity-70" : ""}`}
            {...(lock ? { inert: "" } : {})}
          >
            {children}
          </div>
        </div>
      </GroupWidthsContext.Provider>
    </section>
  );
};

/** A page: a title (and anything across from it), then its groups. */
export const SettingsPage: React.FC<{
  title: React.ReactNode;
  /** Across from the title: a button or select. */
  aside?: React.ReactNode;
  /** The title is for assistive tech only (About draws its own header). */
  hideTitle?: boolean;
  children: React.ReactNode;
}> = ({ title, aside, hideTitle = false, children }) => {
  const toolbar = useContext(ToolbarSlotContext);
  const header = (
    <>
      <h1
        className={
          toolbar
            ? "pointer-events-none text-[15px] font-semibold"
            : "settings-page-title font-semibold"
        }
      >
        {title}
      </h1>
      {aside}
    </>
  );
  return (
    <div className="settings-page">
      {toolbar ? (
        hideTitle ? (
          <h1 className="sr-only">{title}</h1>
        ) : (
          createPortal(header, toolbar)
        )
      ) : (
        <div
          className={
            hideTitle
              ? "sr-only"
              : "mb-5 flex min-h-7 items-center justify-between"
          }
        >
          {header}
        </div>
      )}
      <div className="flex flex-col gap-5">{children}</div>
    </div>
  );
};
