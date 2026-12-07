import { type } from "@tauri-apps/plugin-os";
import type { OSType } from "./keyboard";

/** The OS as the Tauri OS plugin names it ("macos", "windows", "linux", "ios", ...). */
export const osType = () => type();

/** The desktop OS behind a plugin name, or null for anything else. */
export const desktopOs = (os: string): Exclude<OSType, "unknown"> | null =>
  os === "macos" || os === "windows" || os === "linux" ? os : null;
