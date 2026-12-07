import { appDataDir, join } from "@tauri-apps/api/path";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { commands } from "@/bindings";

/**
 * Shows a model's file in the system file manager. `folder` is the models
 * folder under the app data directory; when the file's own name isn't known
 * (Ghost Edit models), the folder opens instead. If the path can't be built,
 * the app data folder opens, which holds both.
 */
export const revealModel = async (
  folder: "models" | "cleanup-models",
  filename?: string,
): Promise<void> => {
  try {
    const dir = await join(await appDataDir(), folder);
    await revealItemInDir(filename ? await join(dir, filename) : dir);
  } catch (error) {
    console.error("Failed to show the model in the file manager:", error);
    await commands.openAppDataDir();
  }
};
