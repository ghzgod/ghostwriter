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

/** Called just before the update relaunches the app. */
export const rememberOpenWindow = async () => {
  try {
    if (await getCurrentWindow().isVisible())
      localStorage.setItem(KEY, openSection);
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
