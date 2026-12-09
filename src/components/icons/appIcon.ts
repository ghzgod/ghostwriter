import { isLightColor, parseHexColor } from "@/overlay/overlayLook";
import { GHOST, WAVE } from "./GhostIcon";

export const DEFAULT_APP_ICON_COLOR = "#2c2c2e";

/** The wave when no accent is given: system blue. */
const FALLBACK_WAVE = "#0a84ff";

export interface AppIconColors {
  tile: string;
  ghost: string;
  wave: string;
}

/**
 * The three icon colors for a tile color: a light ghost on a dark tile, a dark
 * ghost on a light one. `wave` is the accent, already resolved to a color the
 * SVG can draw (`#rrggbb` or `rgb(...)`).
 */
export function appIconColors(
  tile: string,
  wave: string = FALLBACK_WAVE,
): AppIconColors {
  const rgb = parseHexColor(tile);
  const valid = rgb ? tile.toLowerCase() : DEFAULT_APP_ICON_COLOR;
  const light = isLightColor(
    rgb ?? (parseHexColor(DEFAULT_APP_ICON_COLOR) as [number, number, number]),
  );
  return { tile: valid, ghost: light ? "#1c1c1e" : "#f5f5f7", wave };
}

/** The icon as a standalone SVG on the macOS icon grid: an 824 tile centered in a 1024 canvas. */
function appIconSvg({ tile, ghost, wave }: AppIconColors, size: number) {
  // The in-app GhostIcon draws on a 1024 tile with radius 230; scaled to the
  // 824 grid tile that is the grid's radius of about 185.
  const scale = 824 / 1024;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 1024 1024">
<defs>
<linearGradient id="sheen" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity=".22"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient>
<linearGradient id="shade" x1="0" y1="0" x2="0" y2="1"><stop offset=".55" stop-color="#000" stop-opacity="0"/><stop offset="1" stop-color="#000" stop-opacity=".1"/></linearGradient>
<filter id="drop" x="-20%" y="-20%" width="140%" height="150%">
<feGaussianBlur in="SourceAlpha" stdDeviation="14" result="blur"/>
<feOffset in="blur" dy="12" result="off"/>
<feComponentTransfer in="off" result="shadow"><feFuncA type="linear" slope=".38"/></feComponentTransfer>
<feMerge><feMergeNode in="shadow"/><feMergeNode in="SourceGraphic"/></feMerge>
</filter>
</defs>
<g transform="translate(100 100) scale(${scale})">
<rect width="1024" height="1024" rx="230" fill="${tile}" filter="url(#drop)"/>
<rect width="1024" height="1024" rx="230" fill="url(#sheen)"/>
<rect x="2" y="2" width="1020" height="1020" rx="228" fill="none" stroke="#fff" stroke-opacity=".14" stroke-width="4"/>
<g transform="translate(512 520) scale(1.22) translate(-512 -494)">
<path d="${GHOST}" transform="translate(0 24)" fill="#000" opacity=".18"/>
<path d="${GHOST}" fill="${ghost}"/>
<path d="${GHOST}" fill="url(#shade)"/>
<path d="${WAVE}" stroke="${wave}" stroke-width="42" stroke-linecap="round" fill="none"/>
</g>
</g>
</svg>`;
}

/** Renders the icon to PNG bytes, `size` pixels square. */
export async function renderAppIconPng(
  colors: AppIconColors,
  size = 512,
): Promise<Uint8Array> {
  const svg = appIconSvg(colors, size);
  const image = new Image(size, size);
  await new Promise<void>((resolve, reject) => {
    image.onload = () => resolve();
    image.onerror = () => reject(new Error("The app icon SVG did not load"));
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
  });
  const canvas = document.createElement("canvas");
  canvas.width = size;
  canvas.height = size;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("No 2D canvas for the app icon");
  ctx.drawImage(image, 0, 0, size, size);
  const blob = await new Promise<Blob | null>((resolve) =>
    canvas.toBlob(resolve, "image/png"),
  );
  if (!blob) throw new Error("The app icon could not be encoded");
  return new Uint8Array(await blob.arrayBuffer());
}
