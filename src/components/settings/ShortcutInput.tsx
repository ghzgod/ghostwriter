import React, {
  useContext,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";
import { formatKeyCombination } from "../../lib/utils/keyboard";
import { Keycaps } from "../shared/Keycaps";
import { ResetButton } from "../ui/ResetButton";
import { SettingContainer } from "../ui/SettingContainer";
import { GroupWidthsContext } from "../ui/SettingsGroup";
import { useSettings } from "../../hooks/useSettings";
import { useOsType } from "../../hooks/useOsType";
import {
  notifyBindingError,
  useShortcutCapture,
} from "../../hooks/useShortcutCapture";
import { usePressAway } from "../../hooks/usePressAway";

/** The narrowest a shortcut field gets. */
const MIN_WIDTH = 120;

interface ShortcutInputProps {
  grouped?: boolean;
  shortcutId: string;
  disabled?: boolean;
}

/**
 * A binding's shortcut; click to record a new one. Clicking elsewhere cancels;
 * Escape is recorded like any key (Cancel's default is Escape).
 */
export const ShortcutInput: React.FC<ShortcutInputProps> = ({
  grouped = false,
  shortcutId,
  disabled = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, resetBinding, isUpdating, isLoading } = useSettings();
  const osType = useOsType();
  const { capturing, partial, start, cancel } = useShortcutCapture(
    shortcutId,
    osType,
    // Only Paste Last can be two quick presses.
    { doubleTap: shortcutId === "paste_last" },
  );
  const shortcutRef = useRef<HTMLDivElement | null>(null);

  const bindings = getSetting("bindings") || {};

  usePressAway(capturing, shortcutRef, cancel);

  const binding = bindings[shortcutId];
  const label = capturing
    ? partial
      ? formatKeyCombination(partial, osType)
      : t("settings.general.shortcut.pressKeys")
    : binding?.current_binding
      ? formatKeyCombination(binding.current_binding, osType)
      : t("settings.general.shortcut.notSet");
  // What the field draws: keycaps for a binding or the keys so far, words
  // for the prompt and the empty state.
  const keys = capturing ? partial : binding?.current_binding;
  const showReset =
    !capturing &&
    !!binding &&
    binding.current_binding !== binding.default_binding;

  // The field is as wide as its key and reset need, at least MIN_WIDTH, and
  // shares the widest width with the pop-ups in its group so they line up.
  const [natural, setNatural] = useState(MIN_WIDTH);
  useLayoutEffect(() => {
    const el = shortcutRef.current;
    if (!el) return;
    const shared = el.style.minWidth;
    el.style.minWidth = "0px";
    const width = Math.ceil(el.getBoundingClientRect().width);
    el.style.minWidth = shared;
    setNatural(Math.max(MIN_WIDTH, width));
  }, [label, showReset]);
  const group = useContext(GroupWidthsContext);
  const report = group?.report;
  const id = useId();
  useLayoutEffect(() => {
    if (!report) return;
    report(id, natural);
    return () => report(id, null);
  }, [report, id, natural]);
  const width = group?.widthFor(natural) ?? natural;

  // If still loading, show loading state
  if (isLoading) {
    return (
      <SettingContainer
        title={t("settings.general.shortcut.title")}
        description={t("settings.general.shortcut.description")}
        grouped={grouped}
        control="free"
      >
        <div className="text-sm text-ink-3">
          {t("settings.general.shortcut.loading")}
        </div>
      </SettingContainer>
    );
  }

  if (!binding) return null;

  // Get translated name and description for the binding
  const translatedName = t(
    `settings.general.shortcut.bindings.${shortcutId}.name`,
    binding.name,
  );
  const translatedDescription = t(
    `settings.general.shortcut.bindings.${shortcutId}.description`,
    binding.description,
  );

  return (
    <SettingContainer
      title={translatedName}
      description={translatedDescription}
      grouped={grouped}
      disabled={disabled}
      layout="horizontal"
    >
      {/* One field, styled like a menu button: click to record. Reset lives
          inside it, and only shows when the key isn't the default. */}
      <div
        ref={shortcutRef}
        data-value-control=""
        style={{ minWidth: width }}
        className={`flex h-6 items-center rounded-[5px] border text-sm transition-colors duration-150 ${
          capturing
            ? "border-accent bg-[color-mix(in_srgb,var(--accent)_12%,var(--group))]"
            : "border-transparent bg-[var(--control)] shadow-[var(--control-shadow)] hover:bg-[color-mix(in_srgb,var(--control),var(--text)_7%)]"
        }`}
      >
        <button
          type="button"
          disabled={disabled}
          onClick={capturing ? undefined : start}
          aria-label={
            keys
              ? `${translatedName}: ${formatKeyCombination(keys, osType).split(" + ").join(" ")}`
              : `${translatedName}: ${t("settings.general.shortcut.notSet")}`
          }
          className={`h-full min-w-0 flex-1 whitespace-nowrap rounded-[5px] px-2 text-start focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent ${
            capturing
              ? "cursor-default text-text"
              : binding.current_binding
                ? "cursor-pointer text-text"
                : "cursor-pointer text-[color-mix(in_srgb,var(--text2),var(--text)_40%)]"
          }`}
        >
          {keys ? (
            <Keycaps
              binding={keys}
              osType={osType}
              size="field"
              partial={capturing}
              className="-translate-y-px"
            />
          ) : (
            label
          )}
        </button>
        {showReset && (
          <ResetButton
            className="me-px size-[22px] flex-none"
            ariaLabel={t("common.resetSetting", { setting: translatedName })}
            onClick={() =>
              void resetBinding(shortcutId).catch(notifyBindingError)
            }
            disabled={isUpdating(`binding_${shortcutId}`)}
          />
        )}
      </div>
    </SettingContainer>
  );
};
