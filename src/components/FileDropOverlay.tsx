import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { GhostGlyph } from "./icons/GhostIcon";
import {
  transcribeFiles,
  useFileDragStore,
} from "./settings/history/transcribeFiles";

interface FileDropOverlayProps {
  // Called as files are dropped, to show them on the Transcribe files page.
  onDropped: () => void;
  // The page draws its own drop target, so the full-window prompt stays off.
  quiet?: boolean;
}

// Files dropped anywhere on the window are transcribed.
export const FileDropOverlay: React.FC<FileDropOverlayProps> = ({
  onDropped,
  quiet = false,
}) => {
  const { t } = useTranslation();
  const [dragging, setDragging] = useState(false);

  useEffect(() => {
    useFileDragStore.setState({ dragging });
  }, [dragging]);

  useEffect(() => {
    const unlisten = getCurrentWebview().onDragDropEvent(async (event) => {
      const { payload } = event;
      if (payload.type === "enter") {
        setDragging(payload.paths.length > 0);
      } else if (payload.type === "leave") {
        setDragging(false);
      } else if (payload.type === "drop") {
        setDragging(false);
        if (payload.paths.length === 0) return;
        // The Transcribe files page shows each file while it's read.
        onDropped();
        await transcribeFiles(payload.paths);
      }
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [onDropped]);

  if (!dragging || quiet) return null;

  return (
    <div className="fixed inset-0 z-50 p-3 bg-canvas/85 pointer-events-none">
      <div className="h-full w-full flex flex-col items-center justify-center gap-2 rounded-xl border-2 border-dashed border-logo-primary text-center">
        <GhostGlyph width={44} height={44} />
        <p className="text-base font-semibold">
          {t("settings.history.dropTitle")}
        </p>
        <p className="text-sm text-ink-2">
          {t("settings.history.dropDescription")}
        </p>
      </div>
    </div>
  );
};
