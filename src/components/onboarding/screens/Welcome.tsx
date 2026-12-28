import { useEffect, useState, type FC } from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "@/hooks/useSettings";
import { getSupportedLanguage } from "@/i18n";
import { languageList } from "@/lib/constants/languages";
import { ALL_ASR, isWeakLanguage } from "@/lib/models/catalog";
import { modelMatchesLanguage } from "@/lib/models/core";
import { CHINESE_SCRIPTS, isChinese } from "@/lib/utils/languageSuggestions";
import { Mascot } from "../../shared/Mascot";
import * as languagePicker from "../../shared/LanguagePicker";
import { Radio } from "../../ui/Radio";
import { Button } from "../../ui/Button";
import { AppLanguageMenu } from "../AppLanguageMenu";
import { useOnboardingStore } from "../onboardingStore";
import { OnboardingShell, ScreenHeader } from "../OnboardingShell";

type ScriptOption = (typeof CHINESE_SCRIPTS)[number];

// Only the first visit of the session gets the wave.
let mascotHasWaved = false;

const FOCUS_DELAY_MS = 50;

const SCRIPT_BUTTON =
  "inline-flex h-[34px] cursor-pointer items-center gap-[8px] rounded-control border-[1.5px] bg-background ps-[10px] pe-[14px] text-small font-semibold text-text";

interface ScriptChoiceProps {
  option: ScriptOption;
  chosen: boolean;
  onChoose: () => void;
}

const ScriptChoice: FC<ScriptChoiceProps> = ({ option, chosen, onChoose }) => {
  const { t } = useTranslation();
  const border = chosen
    ? "border-plum-pick"
    : "border-line-strong hover:border-ink-3";
  return (
    <button
      type="button"
      role="radio"
      aria-checked={chosen}
      onClick={onChoose}
      className={`${SCRIPT_BUTTON} ${border}`}
    >
      <Radio checked={chosen} />
      <span>
        <span lang={option.lang} className="font-cjk-subset">
          {option.native}
        </span>{" "}
        {t(`onboarding.welcome.chinese.${option.id}`)}
      </span>
    </button>
  );
};

/** The hint under the picker: what to do, or which languages lack a good model. */
const useLanguageHint = (languages: string[], uiLanguage: string) => {
  const { t } = useTranslation();
  const weak = languages.filter(isWeakLanguage);
  if (languages.length === 0)
    return { text: t("onboarding.welcome.hint.pickOne"), warn: false };
  if (weak.length === 0) return { text: "", warn: false };
  return {
    warn: true,
    text: t("onboarding.welcome.hint.weak", {
      count: weak.length,
      languages: languageList(weak, uiLanguage),
    }),
  };
};

type Picker = ReturnType<typeof languagePicker.useLanguagePicker>;

/** The bordered panel: a search field over a scrolling grid of languages. */
const LanguageBox: FC<{ picker: Picker }> = ({ picker }) => {
  const { t } = useTranslation();
  return (
    <div className="mt-lead flex min-h-0 w-full flex-1 flex-col overflow-hidden rounded-panel border-[1.5px] border-line-strong bg-background">
      <languagePicker.LanguageSearchField
        inputClassName="min-w-[120px] text-body"
        className="border-b border-line"
        picker={picker}
      />
      <div
        className="grid min-h-0 flex-1 grid-cols-3 content-start gap-[2px] overflow-y-auto p-[6px] pb-[14px] text-start [mask-image:linear-gradient(to_bottom,black_calc(100%-40px),transparent_calc(100%-6px))]"
        aria-label={t("onboarding.welcome.languagesLabel")}
        role="group"
      >
        <languagePicker.LanguageOptions
          emptyClassName="p-[24px]"
          noMatch={t("onboarding.welcome.noMatch", { query: picker.query })}
          picker={picker}
        />
      </div>
    </div>
  );
};

interface WelcomeProps {
  progress: { index: number; count: number };
  onContinue: () => void;
}

/** Screen 1: greeting, spoken languages, and the Chinese script. */
export const Welcome: FC<WelcomeProps> = ({ progress, onContinue }) => {
  const { t, i18n } = useTranslation();
  const { updateSetting } = useSettings();
  const { languages, script, modelId, chosenId, preview, set } =
    useOnboardingStore();
  const [waves] = useState(() => !mascotHasWaved);
  const uiLanguage = i18n.language;

  const picker = languagePicker.useLanguagePicker({
    languages,
    onChange: (next) => {
      // A model chosen for other languages stops counting once they change.
      const ifItSuits = (id: string | null) => {
        const model = ALL_ASR.find((m) => m.id === id);
        const suits =
          !model || next.every((code) => modelMatchesLanguage(model, code));
        return suits ? id : null;
      };
      set({
        languages: next,
        modelId: ifItSuits(modelId),
        chosenId: ifItSuits(chosenId),
      });
    },
  });

  useEffect(() => {
    mascotHasWaved = true;
    const timer = setTimeout(
      () => picker.inputRef.current?.focus({ preventScroll: true }),
      FOCUS_DELAY_MS,
    );
    return () => clearTimeout(timer);
  }, []);

  const hint = useLanguageHint(languages, uiLanguage);
  const chineseSelected = languages.filter(isChinese);

  const menuLanguage = getSupportedLanguage(uiLanguage) || "en";
  const switchMenuLanguage = (code: string) => {
    i18n.changeLanguage(code);
    // A preview shows the change but never stores it.
    if (!preview) updateSetting("app_language", code);
  };

  return (
    <OnboardingShell
      progress={progress}
      pill={
        <AppLanguageMenu value={menuLanguage} onChange={switchMenuLanguage} />
      }
      hint={hint.text}
      hintTone={hint.warn ? "warning" : "quiet"}
      primary={
        <Button
          variant="primary"
          size="lg"
          disabled={languages.length === 0}
          onClick={onContinue}
        >
          {t("onboarding.shell.continue")}
        </Button>
      }
    >
      <div className="flex h-full min-h-0 flex-col items-center px-gutter pt-[6px] pb-[4px] text-center">
        <div className="mb-[10px] inline-flex leading-none">
          <Mascot size={54} animation={waves ? "wave" : null} />
        </div>
        <ScreenHeader
          title={t("onboarding.welcome.title")}
          sub={t("onboarding.welcome.subtitle")}
        />

        <LanguageBox picker={picker} />

        {chineseSelected.length > 0 && (
          <div className="w-full animate-rise pt-[12px] text-start">
            <p className="mt-0 mb-[8px] text-small font-semibold text-text">
              {t("onboarding.welcome.chinese.question", {
                languages: languageList(chineseSelected, uiLanguage),
              })}
            </p>
            <div
              role="radiogroup"
              aria-label={t("onboarding.welcome.chinese.label")}
              className="flex flex-wrap gap-[8px]"
            >
              {CHINESE_SCRIPTS.map((option) => (
                <ScriptChoice
                  key={option.id}
                  option={option}
                  chosen={script === option.id}
                  onChoose={() => set({ script: option.id })}
                />
              ))}
            </div>
          </div>
        )}
      </div>
    </OnboardingShell>
  );
};
