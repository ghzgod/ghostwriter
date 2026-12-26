import { open } from "@tauri-apps/plugin-dialog";
import { create } from "zustand";
import { notify, useNoticeStore } from "@/stores/noticeStore";
import i18n from "@/i18n";
import { commands } from "@/bindings";

// What the file picker offers. Dropped files of any type are still tried.
const MEDIA_EXTENSIONS = [
  "mp3",
  "m4a",
  "aac",
  "wav",
  "flac",
  "ogg",
  "oga",
  "opus",
  "aif",
  "aiff",
  "mp4",
  "m4v",
  "mov",
  "webm",
];

const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

export interface FileRead {
  id: number;
  name: string;
}

// Files being read before they're added to History, newest first. A long
// file takes a while to read, and History shows these in the meantime.
export const useFileReadsStore = create<{ reads: FileRead[] }>()(() => ({
  reads: [],
}));

// True while files are being dragged over the window, set by FileDropOverlay.
export const useFileDragStore = create<{ dragging: boolean }>()(() => ({
  dragging: false,
}));

let nextReadId = 0;

// Adds each file to History and queues it to be transcribed. Resolves to
// how many were added.
export const transcribeFiles = async (paths: string[]): Promise<number> => {
  const reads = paths.map((path) => ({
    id: nextReadId++,
    name: fileName(path),
  }));
  // Reversed: each file lands in History above the one before it.
  useFileReadsStore.setState((state) => ({
    reads: [...[...reads].reverse(), ...state.reads],
  }));
  let added = 0;
  for (const [index, path] of paths.entries()) {
    // Keyed by file, so each bad file keeps its own row.
    const key = `file:${path}`;
    const { id, name } = reads[index];
    // One file's failure never stops the rest.
    try {
      // Its audio is read in full before it appears in History.
      const result = await commands.transcribeFile(path);
      if (result.status === "ok") {
        added += 1;
        useNoticeStore.getState().clearLocal(key);
      } else {
        console.error(`Failed to transcribe ${path}:`, result.error);
        notify({
          title: i18n.t("settings.history.fileUnsupported", { name }),
          key,
        });
      }
    } catch (error) {
      // The call itself failed, which says nothing about the file.
      console.error(`Failed to transcribe ${path}:`, error);
      notify({
        title: i18n.t("settings.history.fileNotAdded", { name }),
        key,
      });
    } finally {
      useFileReadsStore.setState((state) => ({
        reads: state.reads.filter((read) => read.id !== id),
      }));
    }
  }
  return added;
};

// Asks for files to transcribe. Resolves to false if nothing was picked.
export const pickAndTranscribeFiles = async (): Promise<boolean> => {
  const selected = await open({
    multiple: true,
    directory: false,
    filters: [
      {
        name: i18n.t("settings.history.mediaFiles"),
        extensions: MEDIA_EXTENSIONS,
      },
    ],
  });
  if (!selected) return false;
  await transcribeFiles(Array.isArray(selected) ? selected : [selected]);
  return true;
};
