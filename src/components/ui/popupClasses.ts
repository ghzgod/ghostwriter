/** The one look of a pop-up list, shared by the listbox and the menu. */
export const WRAPPER_CLASS = "relative";

export const LIST_CLASS =
  "invisible fixed z-[60] overflow-y-auto overscroll-contain rounded-[10px] bg-group p-1 shadow-[0_0_0_0.5px_var(--edge),0_8px_24px_rgba(0,0,0,0.28)]";

export const ITEM_CLASS =
  "flex w-full items-center gap-2 rounded-[5px] px-2 text-sm text-start transition-colors duration-150";

/** Shows only for keyboard focus, so pointer use looks as before. */
export const ITEM_FOCUS_CLASS =
  "focus:outline-hidden focus-visible:bg-hover focus-visible:outline-2 focus-visible:outline-solid focus-visible:-outline-offset-2 focus-visible:outline-accent";
