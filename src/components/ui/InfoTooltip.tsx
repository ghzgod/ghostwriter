import React from "react";
import { useTranslation } from "react-i18next";
import { Tooltip } from "./Tooltip";

interface InfoTooltipProps {
  title?: React.ReactNode;
  text: React.ReactNode;
  placement?: "above" | "below";
  /** The row it explains, so each info button has its own name. */
  name?: string;
}

/** An info icon that explains something in a tooltip. */
export const InfoTooltip: React.FC<InfoTooltipProps> = ({
  title,
  text,
  placement = "above",
  name,
}) => {
  const { t } = useTranslation();
  const subject = name ?? (typeof title === "string" ? title : undefined);

  return (
    <Tooltip title={title} text={text} placement={placement} showOnPress>
      <button
        type="button"
        aria-label={
          subject
            ? t("common.moreInformationAbout", { name: subject })
            : t("common.moreInformation")
        }
        className="grid cursor-help rounded-full text-muted transition-colors duration-150 hover:text-text focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent"
      >
        <svg
          className="size-4"
          fill="none"
          stroke="currentColor"
          viewBox="0 0 24 24"
          aria-hidden="true"
        >
          <path
            strokeLinecap="round"
            strokeLinejoin="round"
            strokeWidth={2}
            d="M13 16h-1v-4h-1m1-4h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"
          />
        </svg>
      </button>
    </Tooltip>
  );
};
