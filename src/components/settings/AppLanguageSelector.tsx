import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import {
  SUPPORTED_LANGUAGES,
  getSupportedLanguage,
  type SupportedLanguageCode,
} from "../../i18n";
import { useSettings } from "@/hooks/useSettings";
import { cjkSubsetFont } from "@/lib/utils/cjkFont";
import { LanguageFlag } from "../shared/LanguageFlag";

export const AppLanguageSelector: React.FC<SettingRowProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t, i18n } = useTranslation();
    const { settings, updateSetting } = useSettings();

    const currentLanguage = (getSupportedLanguage(settings?.app_language) ||
      i18n.language) as SupportedLanguageCode;

    const nativeLabel = (lang: (typeof SUPPORTED_LANGUAGES)[number]) => (
      <span className="inline-flex max-w-full items-center">
        <LanguageFlag code={lang.code} />
        <span
          lang={lang.code}
          className={`truncate ${cjkSubsetFont(lang.nativeName)}`}
        >
          {lang.nativeName}
        </span>
      </span>
    );

    // In the menu, the English name sits at the trailing edge in a muted
    // column, as in the "Languages you speak" picker, so every row's names
    // line up whatever the endonym's width. The closed button shows only the
    // language's own name, like a macOS pop-up button.
    const languageOptions = SUPPORTED_LANGUAGES.map((lang) => ({
      value: lang.code,
      label: (
        <span className="flex w-full items-center gap-3">
          {nativeLabel(lang)}
          {/* "English  English" says nothing twice. */}
          <span className="ms-auto shrink-0 text-xs text-text2">
            {lang.name !== lang.nativeName ? lang.name : ""}
          </span>
        </span>
      ),
    }));
    const current = SUPPORTED_LANGUAGES.find((l) => l.code === currentLanguage);

    const handleLanguageChange = (langCode: string) => {
      i18n.changeLanguage(langCode);
      updateSetting("app_language", langCode);
    };

    return (
      <SettingContainer
        settingKeys={["app_language"]}
        title={t("appLanguage.title")}
        description={t("appLanguage.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      >
        <Dropdown
          options={languageOptions}
          selectedValue={currentLanguage}
          onSelect={handleLanguageChange}
          triggerLabel={current && nativeLabel(current)}
        />
      </SettingContainer>
    );
  },
);

AppLanguageSelector.displayName = "AppLanguageSelector";
