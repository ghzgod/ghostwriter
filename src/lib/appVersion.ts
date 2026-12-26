import { getVersion } from "@tauri-apps/api/app";

let known = "";

/** The running version, once: it can't change while the app is open. */
export const loadAppVersion = async (): Promise<string> =>
  (known ||= await getVersion());

/**
 * The running version if it has loaded, else "". Loaded at startup, so a page
 * can draw with it at once instead of growing when it arrives.
 */
export const knownAppVersion = (): string => known;
