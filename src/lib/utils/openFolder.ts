import i18n from "@/i18n";
import { notify } from "@/stores/noticeStore";

type Opened = { status: "ok" } | { status: "error"; error: unknown };

/** Runs a folder-opening command, raising the app's notice if it fails. */
export const openOrNotify = async (
  command: () => Promise<Opened>,
): Promise<void> => {
  let failure: unknown;
  try {
    const result = await command();
    if (result.status === "ok") return;
    failure = result.error;
  } catch (error) {
    failure = error;
  }
  console.error("Failed to open folder:", failure);
  notify({
    title: i18n.t("common.openFolderError"),
    detail: String(failure),
  });
};
