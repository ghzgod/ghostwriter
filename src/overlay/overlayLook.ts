// The Ghost Bar's chosen background, turned into what the overlay draws with.

export const DEFAULT_OVERLAY_COLOR = "#1c1c1e";
export const DEFAULT_OVERLAY_OPACITY = 94;
export const MIN_OVERLAY_OPACITY = 40;

// Above this relative luminance the text turns dark.
const LIGHT_LUMINANCE = 0.4;

export interface OverlayLook {
  /** The card background, with the chosen opacity. */
  background: string;
  /** The same color fully opaque, for cut-outs that must match the card. */
  solid: string;
  /** True when the background is light enough that text must be dark. */
  light: boolean;
}

/** `#rrggbb` (any case) as three 0 to 255 channels, or null. */
export function parseHexColor(value: unknown): [number, number, number] | null {
  if (typeof value !== "string") return null;
  const match = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(value);
  if (!match) return null;
  return [
    parseInt(match[1], 16),
    parseInt(match[2], 16),
    parseInt(match[3], 16),
  ];
}

/** Opacity in percent: a missing or non-numeric value is the default. */
export function clampOpacity(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    return DEFAULT_OVERLAY_OPACITY;
  }
  return Math.min(100, Math.max(MIN_OVERLAY_OPACITY, Math.round(value)));
}

/** WCAG relative luminance, 0 (black) to 1 (white). */
export function relativeLuminance([r, g, b]: [number, number, number]) {
  const lin = (channel: number) => {
    const c = channel / 255;
    return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** True when a color is light enough that what sits on it must be dark. */
export function isLightColor(rgb: [number, number, number]): boolean {
  return relativeLuminance(rgb) > LIGHT_LUMINANCE;
}

export function overlayLook(color: unknown, opacity: unknown): OverlayLook {
  const rgb =
    parseHexColor(color) ?? (parseHexColor(DEFAULT_OVERLAY_COLOR) as number[]);
  const [r, g, b] = rgb;
  const alpha = clampOpacity(opacity) / 100;
  return {
    background: `rgba(${r}, ${g}, ${b}, ${alpha})`,
    solid: `rgb(${r}, ${g}, ${b})`,
    light: isLightColor([r, g, b]),
  };
}
