import React from "react";
import { useTranslation } from "react-i18next";

type ModelStatus =
  | "ready"
  | "loading"
  | "downloading"
  | "verifying"
  | "error"
  | "unloaded"
  | "none";

const DOT: Record<ModelStatus, string> = {
  ready: "bg-pos",
  loading: "bg-warn",
  downloading: "bg-warn",
  verifying: "bg-warn",
  error: "bg-neg",
  unloaded: "bg-muted",
  none: "bg-muted",
};

/** A 6px dot for the model's state; its words are the tooltip and the label. */
export const StatusDot: React.FC<{ status: ModelStatus }> = ({ status }) => {
  const { t } = useTranslation();
  const word = t(`modelSelector.status.${status}`);
  return (
    <span
      role="img"
      data-status={status}
      title={word}
      aria-label={word}
      className={`inline-block size-[6px] flex-none rounded-full ${DOT[status]}`}
    />
  );
};

interface ModelStatusButtonProps {
  status: ModelStatus;
  displayText: string;
  isDropdownOpen: boolean;
  onClick: () => void;
  className?: string;
}

const ModelStatusButton: React.FC<ModelStatusButtonProps> = ({
  status,
  displayText,
  isDropdownOpen,
  onClick,
  className = "",
}) => {
  const { t } = useTranslation();
  return (
    <button
      onClick={onClick}
      aria-haspopup="menu"
      aria-expanded={isDropdownOpen}
      className={`flex h-4 w-full max-w-full items-center gap-2 hover:text-text transition-colors ${className}`}
      title={t("modelSelector.statusTitle", {
        status: t(`modelSelector.status.${status}`),
      })}
    >
      <StatusDot status={status} />
      {/* One line, so the sidebar's bottom band is the footer's height. */}
      <span className="min-w-0 flex-1 truncate text-start" title={displayText}>
        {displayText}
      </span>
      <svg
        className="size-4 flex-none"
        fill="none"
        stroke="currentColor"
        viewBox="0 0 24 24"
        aria-hidden="true"
      >
        <path
          strokeLinecap="round"
          strokeLinejoin="round"
          strokeWidth={2.25}
          d="M8 9.5l4-4 4 4M8 14.5l4 4 4-4"
        />
      </svg>
    </button>
  );
};

export default ModelStatusButton;
