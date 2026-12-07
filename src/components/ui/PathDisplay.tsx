import React from "react";
import { useTranslation } from "react-i18next";
import { Button } from "./Button";

interface PathDisplayProps {
  onOpen: () => void;
  /** Names the folder for assistive tech, since every row says "Show in Finder". */
  label: string;
  disabled?: boolean;
}

/** The "Open" button of a folder row; the row itself shows the path. */
export const PathDisplay: React.FC<PathDisplayProps> = ({
  onOpen,
  label,
  disabled = false,
}) => {
  const { t } = useTranslation();

  return (
    <Button
      onClick={onOpen}
      variant="secondary"
      size="sm"
      disabled={disabled}
      aria-label={label}
    >
      {t("common.showInFinder")}
    </Button>
  );
};
