import { useEffect } from "react";
import { platform } from "@tauri-apps/plugin-os";
import { commands } from "@/bindings";
import {
  DEFAULT_APP_ICON_COLOR,
  appIconColors,
  renderAppIconPng,
} from "@/components/icons/appIcon";
import { parseHexColor } from "@/overlay/overlayLook";

/** The accent as `rgb(...)`: the browser resolves the CSS variable and system color. */
function resolvedAccent(): string {
  const probe = document.createElement("span");
  probe.style.color = "var(--accent)";
  document.body.appendChild(probe);
  const color = getComputedStyle(probe).color;
  probe.remove();
  return color;
}

/**
 * Applies the App Icon setting in the main window: the in-app icon colors on
 * the document root, and, on macOS, the Dock icon (rendered here, applied by
 * the backend). Pass the stored setting; undefined until settings load.
 */
export function useAppIcon(stored: string | undefined): void {
  const color = (
    parseHexColor(stored) ? (stored as string) : DEFAULT_APP_ICON_COLOR
  ).toLowerCase();

  useEffect(() => {
    const { tile, ghost } = appIconColors(color);
    const style = document.documentElement.style;
    style.setProperty("--icon-tile", tile);
    style.setProperty("--icon-ghost", ghost);
  }, [color]);

  const loaded = stored !== undefined;
  useEffect(() => {
    if (!loaded || platform() !== "macos") return;
    let cancelled = false;
    void (async () => {
      try {
        if (color === DEFAULT_APP_ICON_COLOR) {
          await commands.setAppIcon(null);
          return;
        }
        const png = await renderAppIconPng(
          appIconColors(color, resolvedAccent()),
        );
        if (!cancelled) await commands.setAppIcon(Array.from(png));
      } catch (e) {
        console.warn("Failed to set the app icon:", e);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [color, loaded]);
}
