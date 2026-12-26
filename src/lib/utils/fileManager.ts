import type { OSType } from "./keyboard";

/**
 * The labels for showing one file in the system's file manager, which goes by
 * a different name on each system. Folders just say "Open Folder" everywhere.
 */
export const revealKeys = (os: OSType) => {
  if (os === "macos")
    return {
      label: "common.showInFinder",
      named: "common.showNamedInFinder",
    } as const;
  if (os === "windows")
    return {
      label: "common.showInFileExplorer",
      named: "common.showNamedInFileExplorer",
    } as const;
  return {
    label: "common.showInFolder",
    named: "common.showNamedInFolder",
  } as const;
};
