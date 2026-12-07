import { desktopOs, osType } from "../lib/utils/os";
import { type OSType } from "../lib/utils/keyboard";

/** The current OS for keyboard handling; anything but a desktop OS is "unknown". */
export const useOsType = (): OSType => desktopOs(osType()) ?? "unknown";
