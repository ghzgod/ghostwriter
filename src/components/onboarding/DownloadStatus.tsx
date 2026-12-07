import React, { useRef } from "react";
import { useTranslation } from "react-i18next";
import { DoneMark } from "@/components/shared/DoneMark";
import { ProgressRing } from "@/components/shared/ProgressRing";
import { BYTES_PER_MB, formatBytes, formatModelSize } from "@/lib/utils/format";
import type { CatalogModel } from "@/lib/models/catalog";
import { useOnboardingStore } from "./onboardingStore";
import type { DownloadState, useOnboardingModels } from "./useOnboardingModels";

type Active = Extract<DownloadState, { state: "downloading" }>;

const SECONDS_PER_MINUTE = 60;

/** Turns raw download numbers into the words the screens print. */
export const useDownloadWords = () => {
  const { t, i18n } = useTranslation();
  // formatModelSize reads 0 as "unknown", so a started download counts one byte.
  const sizeText = (n: number) => formatBytes(Math.max(n, 1));

  const percent = (d: Active) => Math.min(99, Math.floor(d.progress * 100));

  const sizes = (d: Active, catalogMb: number | undefined) => ({
    done: sizeText(d.downloaded),
    total: d.total > 0 ? sizeText(d.total) : formatModelSize(catalogMb),
  });

  const time = (etaSeconds: number | null) => {
    if (etaSeconds === null || etaSeconds === undefined) return null;
    const inMinutes = etaSeconds >= SECONDS_PER_MINUTE;
    const amount = inMinutes ? etaSeconds / SECONDS_PER_MINUTE : etaSeconds;
    return new Intl.NumberFormat(i18n.language, {
      style: "unit",
      unit: inMinutes ? "minute" : "second",
      unitDisplay: "short",
    }).format(Math.ceil(amount));
  };

  const speed = (bytesPerSec: number | null) => {
    if (bytesPerSec === null || bytesPerSec === undefined) return null;
    const speedText = (bytesPerSec / BYTES_PER_MB).toFixed(1);
    return t("modelSelector.downloadSpeed", { speed: speedText });
  };

  return { percent, sizes, time, speed };
};

interface Line {
  icon: React.ReactNode;
  title: string;
  detail: string | null;
  tone: string;
}

const WarningBadge = () => (
  <span
    aria-hidden="true"
    className="grid size-[16px] shrink-0 place-items-center rounded-full bg-warning text-[11px] font-bold leading-none text-background"
  >
    !
  </span>
);

interface StatusProps {
  models: ReturnType<typeof useOnboardingModels>;
  model: CatalogModel | undefined;
}

/**
 * The download line in the footer. Only the headline is announced, and "ready"
 * appears only for a download that ran during this screen's life.
 */
export const DownloadStatus: React.FC<StatusProps> = ({ models, model }) => {
  const { t } = useTranslation();
  const words = useDownloadWords();
  const inertPreview = useOnboardingStore((s) => s.preview);
  const download = inertPreview
    ? ({ state: "none" } as const)
    : models.downloadState(model);

  // Written while rendering, so "ready" shows in the very render the download ends.
  const sawProgress = useRef(false);
  if (download.state === "downloading" || download.state === "checking")
    sawProgress.current = true;

  const hidden =
    !model ||
    download.state === "none" ||
    (download.state === "ready" && !sawProgress.current);
  if (hidden) return null;

  const name = model.name;
  const describe = (): Line => {
    switch (download.state) {
      case "downloading": {
        const { done, total } = words.sizes(
          download,
          models.infoFor(model)?.size_mb,
        );
        const left = words.time(download.etaSeconds);
        return {
          icon: <ProgressRing value={download.progress} size={20} />,
          title: t("onboarding.download.downloading", { name }),
          detail: left
            ? t("onboarding.download.progressLeft", { done, total, time: left })
            : t("onboarding.download.progress", { done, total }),
          tone: "text-text",
        };
      }
      case "checking":
        return {
          icon: <ProgressRing value={1} size={20} />,
          title: t("onboarding.download.checkingName", { name }),
          detail: t("onboarding.download.checkingDetail"),
          tone: "text-text",
        };
      case "failed":
        return {
          icon: <WarningBadge />,
          title: t("onboarding.download.stopped", { name }),
          detail: t("onboarding.download.retryDetail"),
          tone: "text-warning",
        };
      default:
        return {
          icon: <DoneMark />,
          title: t("onboarding.download.ready", { name }),
          detail: null,
          tone: "text-moss",
        };
    }
  };
  const { icon, title, detail, tone } = describe();

  return (
    <div className="flex min-w-0 items-center gap-[10px] text-start">
      {icon}
      <div className="min-w-0 leading-[1.35]">
        <div
          role="status"
          className={`truncate text-small font-medium ${tone}`}
        >
          {title}
        </div>
        {detail !== null && (
          <div className="truncate text-label tabular-nums text-ink-3">
            {detail}
          </div>
        )}
      </div>
    </div>
  );
};
