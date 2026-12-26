import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { loadAppVersion } from "@/lib/appVersion";
import { commands } from "@/bindings";
import { GHOST, WAVE } from "../../icons/GhostIcon";
import { formatCount, formatVersion, timeSaved } from "@/lib/utils/usage";
import { formatShortDate } from "@/utils/dateFormat";
import "./splash.css";

const NAME = "Ghostwriter";
const FIRST_LETTER_S = 0.6;
const LETTER_STEP_S = 0.07;

interface Facts {
  words: string;
  saved: string;
  version: string;
  /** Unknown until GitHub has answered once; the row is left out until then. */
  downloads: string | null;
  /** When this computer got the running version; left out if not saved. */
  updated: string | null;
}

/** Longest the facts wait for the download count before showing without it. */
const DOWNLOADS_WAIT_MS = 1500;

const RiderGhost: React.FC<{ className: string; face?: boolean }> = ({
  className,
  face = false,
}) => (
  <svg className={className} viewBox="200 200 620 600" aria-hidden="true">
    <path d={GHOST} fill="currentColor" />
    {face && (
      <g className="face">
        <path
          d={WAVE}
          fill="none"
          stroke="var(--accent)"
          strokeWidth={34}
          strokeLinecap="round"
        />
      </g>
    )}
  </svg>
);

/** Home: the app's mark riding in, its name typed out, and the lifetime facts. */
export const SplashPage: React.FC = () => {
  const { t, i18n } = useTranslation();
  const [facts, setFacts] = useState<Facts | null>(null);

  useEffect(() => {
    let live = true;
    (async () => {
      const [totals, version, updated, downloads] = await Promise.all([
        commands.getUsageTotals().catch(() => null),
        loadAppVersion().catch(() => ""),
        commands.getLastUpdated().catch(() => null),
        // A first read from GitHub can be slow; it is saved for next time.
        Promise.race([
          commands.getDownloadCount().catch(() => null),
          new Promise<null>((done) =>
            setTimeout(() => done(null), DOWNLOADS_WAIT_MS),
          ),
        ]),
      ]);
      if (!live) return;
      const { words, speech_ms } =
        totals?.status === "ok" ? totals.data : { words: 0, speech_ms: 0 };
      const saved = timeSaved(words, speech_ms);
      const text =
        saved.hours > 0 && saved.minutes > 0
          ? t("splash.timeHoursMinutes", { ...saved })
          : saved.hours > 0
            ? t("splash.timeHours", { ...saved })
            : saved.minutes > 0
              ? t("splash.timeMinutes", { ...saved })
              : t("splash.underMinute");
      setFacts({
        words: formatCount(words, i18n.language),
        saved: text,
        version: formatVersion(version),
        updated:
          updated === null ? null : formatShortDate(updated, i18n.language),
        downloads:
          downloads === null ? null : formatCount(downloads, i18n.language),
      });
    })();
    return () => {
      live = false;
    };
  }, [t, i18n.language]);

  const rows: [string, string | undefined][] = [
    [t("splash.wordsWritten"), facts?.words],
    [t("splash.timeSaved"), facts?.saved],
    ...(facts?.downloads
      ? [[t("splash.downloads"), facts.downloads] as [string, string]]
      : []),
    [t("splash.version"), facts?.version],
    ...(facts?.updated
      ? [[t("splash.updated"), facts.updated] as [string, string]]
      : []),
  ];

  return (
    <div className="splash" data-testid="splash">
      <div className="splash-stage">
        <div className="splash-rider" aria-hidden="true">
          <RiderGhost className="echo e2" />
          <RiderGhost className="echo e1" />
          <RiderGhost className="main" face />
        </div>
        <div className="splash-shadow" aria-hidden="true" />
        <h1 className="splash-word" dir="ltr" aria-label={NAME}>
          {NAME.split("").map((letter, i) => (
            <span
              key={i}
              aria-hidden="true"
              style={{
                animationDelay: `${(FIRST_LETTER_S + i * LETTER_STEP_S).toFixed(2)}s`,
              }}
            >
              {letter}
            </span>
          ))}
          <span className="splash-caret" aria-hidden="true" />
        </h1>
        <dl className="splash-facts" data-loading={facts === null}>
          {rows.map(([label, value]) => (
            <div className="splash-fact" key={label}>
              <dt>
                <small>{label}</small>
              </dt>
              <dd>
                <strong data-loading={value === undefined}>
                  <bdi>{value ?? " "}</bdi>
                </strong>
              </dd>
            </div>
          ))}
        </dl>
      </div>
    </div>
  );
};
