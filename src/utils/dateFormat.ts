/** Local calendar day of a Unix timestamp in seconds, as a sortable key. */
export const dayKey = (timestamp: number): string => {
  const d = new Date(timestamp * 1000);
  return `${d.getFullYear()}-${d.getMonth() + 1}-${d.getDate()}`;
};

/** Time of day only ("2:32 PM"), in the user's locale. */
export const formatTime = (timestamp: number, locale: string): string => {
  try {
    return new Intl.DateTimeFormat(locale, {
      hour: "numeric",
      minute: "2-digit",
    }).format(new Date(timestamp * 1000));
  } catch {
    return String(timestamp);
  }
};

/** Date with its year ("Mar 4, 2026"), in the user's locale. */
export const formatShortDate = (timestamp: number, locale: string): string => {
  try {
    return new Intl.DateTimeFormat(locale, {
      month: "short",
      day: "numeric",
      year: "numeric",
    }).format(new Date(timestamp * 1000));
  } catch {
    return String(timestamp);
  }
};

/** Full date and time ("Mar 4, 2026, 2:32 PM"), in the user's locale. */
export const formatDateTime = (timestamp: number, locale: string): string => {
  try {
    return new Intl.DateTimeFormat(locale, {
      dateStyle: "medium",
      timeStyle: "short",
    }).format(new Date(timestamp * 1000));
  } catch {
    return String(timestamp);
  }
};

/** "Today", "Yesterday", or the weekday and date, localized. */
export const formatDayLabel = (timestamp: number, locale: string): string => {
  try {
    const date = new Date(timestamp * 1000);
    const days = Math.round(
      (new Date().setHours(0, 0, 0, 0) - new Date(date).setHours(0, 0, 0, 0)) /
        86_400_000,
    );
    if (days === 0 || days === 1) {
      const word = new Intl.RelativeTimeFormat(locale, {
        numeric: "auto",
      }).format(-days, "day");
      return word.charAt(0).toLocaleUpperCase(locale) + word.slice(1);
    }
    return new Intl.DateTimeFormat(locale, {
      weekday: "long",
      month: "long",
      day: "numeric",
      year: days > 300 ? "numeric" : undefined,
    }).format(date);
  } catch {
    return String(timestamp);
  }
};
