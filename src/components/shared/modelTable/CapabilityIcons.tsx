import React from "react";
import { useTranslation } from "react-i18next";
import { Tooltip } from "@/components/ui/Tooltip";
import { CAPABILITIES, CAPABILITY_KEYS } from "./capabilities";
import type { TableModel } from "./context";

/** What a model does besides transcribe, as icons after its name. */
export const CapabilityIcons: React.FC<{
  entry: Pick<TableModel, "streaming" | "translate">;
  className?: string;
}> = ({ entry, className = "" }) => {
  const { t } = useTranslation();
  const has = CAPABILITY_KEYS.filter((c) => entry[CAPABILITIES[c].flag]);
  if (!has.length) return null;
  return (
    <span className={`inline-flex shrink-0 items-center ${className}`}>
      {has.map((c) => {
        const { Icon } = CAPABILITIES[c];
        return (
          <Tooltip
            key={c}
            title={t(`modelTable.tags.${c}`)}
            text={t(`modelTable.tags.${c}Title`)}
          >
            <span className="grid size-[18px] place-items-center hover:text-text">
              <Icon
                role="img"
                aria-label={t(`modelTable.tags.${c}`)}
                className="size-4"
              />
            </span>
          </Tooltip>
        );
      })}
    </span>
  );
};
