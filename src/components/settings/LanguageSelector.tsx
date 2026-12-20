import React, {
  useState,
  useRef,
  useEffect,
  useMemo,
  useCallback,
} from "react";
import { createPortal } from "react-dom";
import { Check } from "lucide-react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { SettingContainer } from "../ui/SettingContainer";
import { InfoTooltip } from "../ui/InfoTooltip";
import { Tooltip } from "../ui/Tooltip";
import { useAnchoredMenu } from "../ui/useAnchoredMenu";
import { LanguageDetectorDownload } from "./LanguageDetectorDownload";
import { LanguageFlag } from "../shared/LanguageFlag";
import { useSettings } from "../../hooks/useSettings";
import { isComposingKeyEvent } from "../../lib/utils/keyboard";
import { useLanguageDetector } from "../../hooks/useLanguageDetector";
import { languageIdentity } from "@/lib/models/core";
import {
  commands,
  type AutoUnavailableReason,
  type LanguageStatus,
} from "@/bindings";
import {
  LANGUAGES,
  languageList,
  languageName,
  languagesOf,
  searchLanguages,
} from "../../lib/constants/languages";

interface LanguageSelectorProps {
  grouped?: boolean;
  /** The model whose language status is shown. */
  modelId: string;
  supportedLanguages?: string[];
}

export const LanguageSelector: React.FC<LanguageSelectorProps> = ({
  grouped = false,
  modelId,
  supportedLanguages,
}) => {
  const { t, i18n } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const [isOpen, setIsOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);

  // The persisted *intent* (auto | code). What's shown is what transcription
  // will actually use, which the backend resolves from the same policy.
  const intent = getSetting("selected_language") || "auto";
  const spoken = getSetting("spoken_languages");
  const detectionMode = getSetting("language_detection");
  const spokenKey = spoken?.join(",");
  const [status, setStatus] = useState<LanguageStatus | null>(null);
  const detector = useLanguageDetector();

  useEffect(() => {
    let cancelled = false;
    const refresh = () =>
      commands.getLanguageStatus(modelId).then((next) => {
        if (!cancelled) setStatus(next);
      });
    refresh();
    // The language detector arriving changes what Auto does.
    const unlisten = listen("model-download-complete", refresh);
    return () => {
      cancelled = true;
      unlisten.then((stop) => stop());
    };
  }, [modelId, intent, spokenKey, detectionMode]);

  const selectedLanguage =
    status === null
      ? languageIdentity(intent)
      : status.kind === "auto"
        ? "auto"
        : status.kind === "detector_missing"
          ? languageIdentity(status.fallback)
          : languageIdentity(status.language);

  const close = useCallback(() => {
    setIsOpen(false);
    setSearchQuery("");
  }, []);
  // Drawn outside the settings pane, so the pane never clips or scrolls it.
  useAnchoredMenu(
    isOpen && !isUpdating("selected_language"),
    triggerRef,
    menuRef,
    close,
    "drop",
  );

  useEffect(() => {
    if (isOpen) searchInputRef.current?.focus({ preventScroll: true });
  }, [isOpen]);

  // The languages they speak lead, in the order they added them.
  const availableLanguages = useMemo(() => {
    const all = supportedLanguages?.length
      ? languagesOf(supportedLanguages)
      : LANGUAGES;
    const rank = (code: string) => {
      // "en-GB" picked leads with English.
      const i =
        spoken?.findIndex(
          (c) => languageIdentity(c) === languageIdentity(code),
        ) ?? -1;
      return i < 0 ? Infinity : i;
    };
    return [...all].sort((a, b) => {
      const ra = rank(a.code);
      const rb = rank(b.code);
      return ra === rb ? 0 : ra < rb ? -1 : 1;
    });
  }, [supportedLanguages, spoken]);

  const ui = i18n.language;
  const autoLabel = t("settings.general.language.auto");
  const autoUnavailableNote = (reason: AutoUnavailableReason): string => {
    switch (reason.kind) {
      case "one_language":
        return t("settings.general.language.autoUnavailable.oneLanguage");
      case "undetectable":
        return t("settings.general.language.autoUnavailable.undetectable", {
          languages: languageList(reason.languages.map(languageIdentity), ui),
        });
      case "no_match":
        return t("settings.general.language.autoUnavailable.noMatch");
    }
  };
  // Auto is always listed; when it can't work here it stays visible, muted,
  // with the reason in a tooltip, so it's clear why it isn't in use. Without
  // the detector it's offered as a download instead.
  const autoNote =
    status?.kind === "auto_unavailable"
      ? autoUnavailableNote(status.reason)
      : status?.kind === "detector_missing"
        ? t("settings.general.language.detectorMissing")
        : undefined;
  const filteredLanguages = useMemo(() => {
    const showAuto = autoLabel
      .toLowerCase()
      .includes(searchQuery.trim().toLowerCase());
    return [
      ...(showAuto
        ? [
            {
              value: "auto",
              label: autoLabel,
              disabled: autoNote !== undefined,
              note: autoNote,
            },
          ]
        : []),
      ...searchLanguages(searchQuery, ui, availableLanguages).map((l) => ({
        value: l.code,
        label: languageName(l.code, ui),
        disabled: false,
        note: undefined,
      })),
    ];
  }, [searchQuery, ui, autoLabel, autoNote, availableLanguages]);

  const selectedLanguageName =
    selectedLanguage === "auto"
      ? autoLabel
      : languageName(selectedLanguage, ui);

  const handleLanguageSelect = async (languageCode: string) => {
    await updateSetting("selected_language", languageCode);
    setIsOpen(false);
    setSearchQuery("");
  };

  const handleToggle = () => {
    if (isUpdating("selected_language")) return;
    setIsOpen(!isOpen);
  };

  const handleSearchChange = (event: React.ChangeEvent<HTMLInputElement>) => {
    setSearchQuery(event.target.value);
  };

  const handleKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (isComposingKeyEvent(event.nativeEvent)) return;
    const first = filteredLanguages.find((language) => !language.disabled);
    if (event.key === "Enter" && first) {
      // Select first selectable filtered language on Enter
      handleLanguageSelect(first.value);
    } else if (event.key === "Escape") {
      setIsOpen(false);
      setSearchQuery("");
    }
  };

  return (
    <SettingContainer
      title={t("settings.general.language.title")}
      description={t("settings.general.language.description")}
      grouped={grouped}
    >
      <div className="flex items-center">
        <div className="relative w-full">
          <button
            ref={triggerRef}
            type="button"
            className={`h-6 w-full px-2 text-sm bg-[var(--control)] shadow-[var(--control-shadow)] border border-transparent rounded-[5px] text-start flex items-center justify-between gap-1 transition-colors duration-150 ${
              isUpdating("selected_language")
                ? "opacity-50 cursor-not-allowed"
                : "hover:bg-[color-mix(in_srgb,var(--control),var(--text)_7%)] cursor-pointer"
            }`}
            onClick={handleToggle}
            disabled={isUpdating("selected_language")}
          >
            <span className="flex min-w-0 items-center">
              <LanguageFlag code={selectedLanguage} />
              <span className="truncate">{selectedLanguageName}</span>
            </span>
            <svg
              className="size-4 shrink-0 text-text2"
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

          {isOpen &&
            !isUpdating("selected_language") &&
            createPortal(
              <div
                ref={menuRef}
                className="invisible fixed z-[60] flex w-[240px] flex-col overflow-hidden rounded-[10px] bg-group shadow-[0_0_0_0.5px_var(--edge),0_8px_24px_rgba(0,0,0,0.28)]"
              >
                {/* Search input */}
                <div className="p-2 border-b border-edge">
                  <input
                    ref={searchInputRef}
                    type="text"
                    value={searchQuery}
                    onChange={handleSearchChange}
                    onKeyDown={handleKeyDown}
                    placeholder={t(
                      "settings.general.language.searchPlaceholder",
                    )}
                    className="w-full h-6 px-2 text-sm bg-[var(--field)] border-[0.5px] border-[var(--field-border)] shadow-[var(--field-shadow)] text-text rounded-[5px] focus:outline-hidden focus:border-accent focus:ring-2 focus:ring-[color-mix(in_srgb,var(--accent)_30%,transparent)]"
                  />
                </div>

                <div className="max-h-48 min-h-0 overflow-y-auto overscroll-contain">
                  {filteredLanguages.length === 0 ? (
                    <div className="px-2 py-2 text-sm text-ink-3 text-center">
                      {t("settings.general.language.noResults")}
                    </div>
                  ) : (
                    filteredLanguages.map((language) =>
                      language.value === "auto" &&
                      status?.kind === "detector_missing" ? (
                        detector.downloading ? (
                          <div
                            key={language.value}
                            className="flex items-center justify-between gap-2 px-2 py-1 text-sm text-ink-3"
                          >
                            <span className="flex min-w-0 items-center">
                              <LanguageFlag code={language.value} />
                              <span className="truncate">{language.label}</span>
                            </span>
                            <LanguageDetectorDownload
                              downloading
                              percent={detector.percent}
                              onCancel={detector.cancel}
                            />
                          </div>
                        ) : (
                          // Like a model not downloaded yet: choosing it downloads it.
                          <Tooltip
                            key={language.value}
                            title={t(
                              "settings.general.language.detectorMissingTitle",
                            )}
                            text={language.note}
                            className="w-full"
                          >
                            <button
                              type="button"
                              onClick={detector.download}
                              className="group flex w-full items-center justify-between gap-2 px-2 py-1 text-sm text-ink-3 transition-colors duration-150 hover:bg-hover hover:text-text"
                            >
                              <span className="flex min-w-0 items-center">
                                <LanguageFlag code={language.value} />
                                <span className="truncate">
                                  {language.label}
                                </span>
                              </span>
                              <LanguageDetectorDownload
                                downloading={false}
                                percent={0}
                              />
                            </button>
                          </Tooltip>
                        )
                      ) : language.disabled ? (
                        <div
                          key={language.value}
                          className="flex items-center justify-between gap-2 px-2 py-1 text-sm text-ink-3"
                        >
                          <span className="flex min-w-0 items-center">
                            <LanguageFlag code={language.value} />
                            <span className="truncate">{language.label}</span>
                          </span>
                          {language.note && (
                            <InfoTooltip
                              title={t(
                                "settings.general.language.autoUnavailable.title",
                              )}
                              text={language.note}
                            />
                          )}
                        </div>
                      ) : (
                        <button
                          key={language.value}
                          type="button"
                          className={`flex w-full items-center gap-2 px-2 py-1 text-sm text-start transition-colors duration-150 hover:bg-hover ${
                            selectedLanguage === language.value
                              ? "font-medium"
                              : ""
                          }`}
                          onClick={() => handleLanguageSelect(language.value)}
                        >
                          <span className="flex min-w-0 flex-1 items-center">
                            <LanguageFlag code={language.value} />
                            <span className="truncate">{language.label}</span>
                          </span>
                          {selectedLanguage === language.value && (
                            <Check
                              size={16}
                              strokeWidth={2.2}
                              aria-hidden="true"
                              className="shrink-0 text-accent"
                            />
                          )}
                        </button>
                      ),
                    )
                  )}
                </div>
              </div>,
              document.body,
            )}
        </div>
      </div>
      {isUpdating("selected_language") && (
        <div className="absolute inset-0 bg-wash rounded flex items-center justify-center">
          <div className="w-4 h-4 border-2 border-logo-primary border-t-transparent rounded-full animate-spin"></div>
        </div>
      )}
    </SettingContainer>
  );
};
