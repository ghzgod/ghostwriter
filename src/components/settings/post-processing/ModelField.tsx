import React, {
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";
import { RefreshCw } from "lucide-react";
import { Dropdown } from "@/components/ui/Dropdown";
import { SettingContainer } from "@/components/ui/SettingContainer";
import { RowsOffContext } from "@/components/ui/SettingsGroup";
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
  // The list and the service it came from: one service's models are never
  // offered for another.
  const [listed, setListed] = useState<{ key: string; ids: string[] }>({
    key: fetchKey,
    ids: [],
  });
  const options = listed.key === fetchKey ? listed.ids : [];
  const [busy, setBusy] = useState(false);
  // The list waits while the free-text field has focus: swapping it for the
  // dropdown would drop what was typed there.
  const [typing, setTyping] = useState(false);
  const listShown = options.length > 0 && !typing;

  const off = useContext(RowsOffContext);
  const newest = useRef(0);

  const load = useCallback(async () => {
    const mine = ++newest.current;
    setBusy(true);
    const found = await fetchModels().catch(() => []);
    // A later request, for another service, has taken over.
    if (mine !== newest.current) return;
    setListed({ key: fetchKey, ids: found });
    setBusy(false);
    // fetchKey stands in for the fetcher's identity.
  }, [fetchKey]);
  // Nothing is asked of the service, key and all, while Proofreading is off.
  useEffect(() => {
    if (!off) void load();
  }, [load, off]);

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
      <span
        className="relative flex w-[240px] items-center"
        onFocus={(e) =>
          !listShown && setTyping(e.target instanceof HTMLInputElement)
        }
        onBlur={() => setTyping(false)}
      >
        <button
          type="button"
          title={refreshLabel}
          aria-label={refreshLabel}
          disabled={busy || off}
          onClick={() => void load()}
          className="absolute end-full me-2 grid size-6 flex-none cursor-pointer place-items-center rounded-[5px] text-text2 transition-colors duration-150 enabled:hover:bg-hover enabled:hover:text-text focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent disabled:cursor-default"
        >
          <RefreshCw
            className={`size-4 ${busy ? "animate-spin" : ""}`}
            aria-hidden="true"
          />
        </button>
        {listShown ? (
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
