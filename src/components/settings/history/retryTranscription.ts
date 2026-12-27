import i18n from "@/i18n";
import { commands } from "@/bindings";
import { notify } from "@/stores/noticeStore";

/** Transcribes an entry again. While an update is about to restart the app
 * nothing starts, and a notice says so. */
export const retryTranscription = async (id: number) => {
  if ((await commands.retryHistoryEntryTranscription(id)) === false)
    notify({ title: i18n.t("settings.history.updateRestarting") });
};
