import { getCurrentWindow } from "@tauri-apps/api/window";

/**
 * An update relaunches Ghostwriter. When the settings window was open, the
 * relaunched app opens it again on the same page, so installing an update
 * from About or the footer doesn't leave the user looking at nothing.
 */
const KEY = "ghostwriter.reopenAfterUpdate";

let openSection = "general";

/** Called by the app whenever the settings page changes. */
export const noteOpenSection = (section: string) => {
  openSection = section;
};

/** Called when the update failed, so a later start opens as usual. */
export const forgetOpenWindow = () => {
  try {
    localStorage.removeItem(KEY);
  } catch {
    // Without storage nothing was saved.
  }
};

/** Called just before the app restarts for an update. A hidden window stays
 * closed afterward. */
export const rememberOpenWindow = async () => {
  try {
    if (await getCurrentWindow().isVisible())
      localStorage.setItem(KEY, openSection);
    else localStorage.removeItem(KEY);
  } catch {
    // Without a window or storage the app simply starts as it normally does.
  }
};

/** The page to reopen after an update, read once and then forgotten. */
export const takeReopenSection = (): string | null => {
  try {
    const section = localStorage.getItem(KEY);
    localStorage.removeItem(KEY);
    return section;
  } catch {
    return null;
  }
};
