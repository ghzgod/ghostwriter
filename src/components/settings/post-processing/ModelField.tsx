import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { RefreshCw } from "lucide-react";
import { Dropdown } from "@/components/ui/Dropdown";
import { SettingContainer } from "@/components/ui/SettingContainer";
import { CommitField } from "./CommitField";

interface Props {
  value: string;
  onCommit: (model: string) => void;
  /** The ids the service offers; rejects when it can't be reached. */
  fetchModels: () => Promise<string[]>;
  /** Changes when the list should be fetched again (another service). */
  fetchKey: string;
}

/** A model row: a select filled from the service, with refresh; free text when no list comes back. */
export const ModelField: React.FC<Props> = ({
  value,
  onCommit,
  fetchModels,
  fetchKey,
}) => {
  const { t } = useTranslation();
  const [options, setOptions] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    setBusy(true);
    try {
      setOptions(await fetchModels());
    } catch {
      setOptions([]);
    } finally {
      setBusy(false);
    }
    // fetchKey stands in for the fetcher's identity.
  }, [fetchKey]);
  useEffect(() => {
    void load();
  }, [load]);

  const ids = value && !options.includes(value) ? [value, ...options] : options;
  const label = t("settings.cleanup.model");
  const refreshLabel = t("settings.cleanup.refresh");

  return (
    <SettingContainer
      title={label}
      description={t("settings.cleanup.modelDescription")}
      grouped
      control="free"
    >
      {/* The refresh button hangs left of the field, so the field shares its
          left edge with the Address and API key fields above. */}
      <span className="relative flex w-[240px] items-center">
        <button
          type="button"
          title={refreshLabel}
          aria-label={refreshLabel}
          disabled={busy}
          onClick={() => void load()}
          className="absolute end-full me-2 grid size-6 flex-none cursor-pointer place-items-center rounded-[5px] text-text2 transition-colors duration-150 hover:bg-hover hover:text-text focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent disabled:cursor-default"
        >
          <RefreshCw
            className={`size-4 ${busy ? "animate-spin" : ""}`}
            aria-hidden="true"
          />
        </button>
        {options.length > 0 ? (
          <Dropdown
            stretch
            options={ids.map((id) => ({ value: id, label: id }))}
            selectedValue={value || null}
            onSelect={onCommit}
            placeholder={t("settings.cleanup.modelPlaceholder")}
          />
        ) : (
          <CommitField
            value={value}
            onCommit={onCommit}
            label={label}
            className="w-full"
            placeholder={t("settings.cleanup.modelPlaceholder")}
          />
        )}
      </span>
    </SettingContainer>
  );
};
