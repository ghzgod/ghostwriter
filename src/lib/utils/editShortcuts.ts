import { readText } from "@tauri-apps/plugin-clipboard-manager";
import { osType } from "./os";

/** Clipboard text as it goes into a one-line field: whitespace runs to one space. */
export function oneLine(text: string): string {
  return text.replace(/\s+/g, " ");
}

/**
 * The edit shortcuts a text field gets from the Edit menu. The pill and the
 * Ask When Unsure card take keys without making Ghostwriter the active app,
 * so the menu never sees them and the field handles them itself. Paste types
 * the clipboard as plain text on one line, so Undo can take it back. Only on
 * macOS: elsewhere these windows take focus and the system handles the keys.
 * Returns true when the key was one of them.
 */
export function editShortcut(
  e: Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey">,
  field: HTMLElement,
  selectAll: () => void,
): boolean {
  if (!e.metaKey || e.ctrlKey || e.altKey || osType() !== "macos") {
    return false;
  }
  switch (e.key.toLowerCase()) {
    case "a":
      selectAll();
      return true;
    case "c":
      document.execCommand("copy");
      return true;
    case "x":
      document.execCommand("cut");
      return true;
    case "v":
      readText()
        .then((text) => {
          if (!text) return;
          field.focus();
          document.execCommand("insertText", false, oneLine(text));
        })
        .catch(() => {});
      return true;
    case "z":
      document.execCommand(e.shiftKey ? "redo" : "undo");
      return true;
    default:
      return false;
  }
}
