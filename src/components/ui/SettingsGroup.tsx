import React, {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { ChevronLeft } from "lucide-react";
import { InfoTooltip } from "./InfoTooltip";
import { PageRegistryProvider } from "./settingsReset";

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
  /** Every group is titled, so each page reads page title, then section titles. */
  title: string;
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
      {header ? (
        <div className="mb-2 flex h-5 items-start gap-2 ps-4 pe-4">
          {header}
        </div>
      ) : actions ? (
        <div className="mb-2 flex h-5 items-start gap-2 ps-4 pe-4">
          <h2 className="flex-1 text-sm leading-5 font-semibold whitespace-nowrap text-text">
            {title}
          </h2>
          {/* Centred on the 20px row, so a taller button overhangs both sides and the row stays a plain heading's height. */}
          <div className="self-center">{actions}</div>
        </div>
      ) : (
        <h2 className="mb-2 ms-4 text-sm leading-5 font-semibold text-text">
          {title}
        </h2>
      )}
      {description && (
        <p className="-mt-1 mb-2 ms-4 text-xs text-text2">{description}</p>
      )}
      {/* Only the rows share widths; a pop-up in the title row keeps its own. */}
      <GroupWidthsContext.Provider value={groupWidths}>
        <div className="rounded-[10px] bg-group shadow-[var(--group-shadow)]">
          {/* Dividers start at the row text, as in System Settings. */}
          <div
            className={`inset-rows${lock ? " [&>*]:opacity-50" : ""}`}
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
  /** What the page is, behind an info button beside the title. */
  info?: string;
  /** The title is for assistive tech only (About draws its own header). */
  hideTitle?: boolean;
  /**
   * A sub-page's way back. The arrow hangs in the gutter before the title, so
   * the title starts where every other page's title starts.
   */
  back?: { label: string; onClick: () => void };
  children: React.ReactNode;
}> = ({ title, aside, info, hideTitle = false, back, children }) => {
  const toolbar = useContext(ToolbarSlotContext);
  const header = (
    <>
      <div className="relative flex min-w-0 items-center gap-1.5">
        {back && (
          // Outside the h1: on macOS the title ignores the pointer so the
          // window drags through it, and a button inside would too.
          <button
            type="button"
            onClick={back.onClick}
            aria-label={back.label}
            title={back.label}
            className="absolute end-full top-1/2 grid size-6 -translate-y-1/2 cursor-pointer place-items-center rounded-[5px] text-accent hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent"
          >
            <ChevronLeft className="size-4 rtl:rotate-180" aria-hidden="true" />
          </button>
        )}
        <h1
          className={
            toolbar
              ? "pointer-events-none text-[15px] font-semibold"
              : "settings-page-title font-semibold"
          }
        >
          {title}
        </h1>
        {info && <InfoTooltip text={info} placement="below" />}
      </div>
      {aside}
    </>
  );
  return (
    <PageRegistryProvider>
      <div className="settings-page">
        {toolbar ? (
          hideTitle ? (
            <h1 className="sr-only">{title}</h1>
          ) : (
            createPortal(header, toolbar)
          )
        ) : hideTitle ? (
          <h1 className="sr-only">{title}</h1>
        ) : (
          <div className="mb-5 flex min-h-7 items-center justify-between">
            {header}
          </div>
        )}
        <div className="flex flex-col gap-5">{children}</div>
      </div>
    </PageRegistryProvider>
  );
};
