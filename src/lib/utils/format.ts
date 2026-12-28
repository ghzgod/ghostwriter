import i18next from "i18next";

/** Bytes in a megabyte (MiB), as model sizes and download speeds count them. */
export const BYTES_PER_MB = 1024 * 1024;

/** Bytes in a megabyte as Finder counts them (decimal), for file sizes. */
const BYTES_PER_DECIMAL_MB = 1_000_000;

/** In a right-to-left page "640 MB" is held together, or it reads "MB 640". */
const inReadingOrder = (size: string): string =>
  typeof document !== "undefined" && document.documentElement.dir === "rtl"
    ? `\u2066${size}\u2069`
    : size;

export const formatModelSize = (sizeMb: number | null | undefined): string => {
  if (!sizeMb || !Number.isFinite(sizeMb) || sizeMb <= 0) {
    return "Unknown size";
  }

  if (sizeMb >= 1024) {
    const sizeGb = sizeMb / 1024;
    const formatter = new Intl.NumberFormat(i18next.language, {
      minimumFractionDigits: sizeGb >= 10 ? 0 : 1,
      maximumFractionDigits: sizeGb >= 10 ? 0 : 1,
    });
    return inReadingOrder(`${formatter.format(sizeGb)} GB`);
  }

  const formatter = new Intl.NumberFormat(i18next.language, {
    minimumFractionDigits: sizeMb >= 100 ? 0 : 1,
    maximumFractionDigits: sizeMb >= 100 ? 0 : 1,
  });

  return inReadingOrder(`${formatter.format(sizeMb)} MB`);
};

/** A byte count as "42 MB" or "1.4 GB", in decimal megabytes like Finder. */
export const formatBytes = (bytes: number | null | undefined): string =>
  formatModelSize(bytes ? bytes / BYTES_PER_DECIMAL_MB : bytes);
