import React, { useEffect, useMemo, useState } from "react";
import { ArrowRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import {
  commands,
  type ClockStyle,
  type NumberFormat,
  type NumberRule,
  type NumberStyle,
  type PhoneStyle,
} from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { isComposingKeyEvent } from "@/lib/utils/keyboard";
import { useSettingsStore } from "@/stores/settingsStore";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import { Dropdown, type DropdownOption } from "../../ui/Dropdown";
import { Input } from "../../ui/Input";
import { SettingContainer } from "../../ui/SettingContainer";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { Switch } from "../../ui/Switch";
import { noteClass } from "./sectionStyles";
import { useCloseWhenSaved } from "./useCloseWhenSaved";

const DEFAULT_NUMBER_FORMAT: NumberFormat = {
  enabled: true,
  spell_out_up_to: 9,
  ordinals: true,
  money: true,
  percent: true,
  times: true,
  years: true,
  phone_numbers: true,
  style: "language",
  clock: "twelve",
  phone_style: "dash",
  round_large: true,
  keep_as_words: [],
  removed_phrases: [],
  rules: [],
};

/** The saved format over the defaults, so a settings file from an older build still renders. */
const withDefaults = (
  saved: Partial<NumberFormat> | undefined,
): NumberFormat => ({
  ...DEFAULT_NUMBER_FORMAT,
  ...saved,
});

/** The format as it is right now, read fresh so quick successive edits don't clash. */
const currentFormat = (): NumberFormat =>
  withDefaults(useSettingsStore.getState().settings?.number_format);

/** The switches under "Write as Digits", in display order. */
const DIGIT_SWITCHES = [
  ["ordinals", "ordinals"],
  ["money", "money"],
  ["percent", "percent"],
  ["years", "years"],
] as const satisfies readonly (readonly [keyof NumberFormat, string])[];

const SPELL_OUT_CHOICES = [
  [0, "spellNever"],
  [9, "spellNine"],
  [10, "spellTen"],
  [100, "spellHundred"],
] as const;

const NUMBER_STYLES: [NumberStyle, string | null][] = [
  ["language", null],
  ["comma_dot", "1,234.5"],
  ["dot_comma", "1.234,5"],
  ["space_comma", "1 234,5"],
  ["plain", "1234.5"],
];

const PHONE_STYLES: [PhoneStyle, string][] = [
  ["dash", "555-1234"],
  ["space", "555 1234"],
  ["dot", "555.1234"],
];

/** The same phrase, whatever its case or padding. */
const phraseKey = (text: string) =>
  text.trim().replace(/\s+/g, " ").toLowerCase();

const save = (change: Partial<NumberFormat>) =>
  useSettingsStore
    .getState()
    .updateSetting("number_format", { ...currentFormat(), ...change });

const AddRuleDialog: React.FC<{
  open: boolean;
  existing: NumberRule[];
  onAdd: (rule: NumberRule) => Promise<boolean>;
  onClose: () => void;
}> = ({ open, existing, onAdd, onClose }) => {
  const { t } = useTranslation();
  const [said, setSaid] = useState("");
  const [typed, setTyped] = useState("");

  const canAdd =
    said.trim() !== "" &&
    typed.trim() !== "" &&
    !existing.some((rule) => phraseKey(rule.said) === phraseKey(said));

  const close = () => {
    setSaid("");
    setTyped("");
    onClose();
  };
  const closeWhenSaved = useCloseWhenSaved([said, typed], close);
  const add = () => {
    if (!canAdd) return;
    void closeWhenSaved(() =>
      onAdd({ said: said.trim(), typed: typed.trim() }),
    );
  };
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== "Enter" || isComposingKeyEvent(e.nativeEvent)) return;
    e.preventDefault();
    add();
  };

  return (
    <Dialog
      open={open}
      title={t("settings.dictionary.numbers.ruleDialogTitle")}
      closeLabel={t("common.close")}
      onOpenChange={(next) => !next && close()}
      footer={
        <>
          <Button variant="secondary" onClick={close}>
            {t("settings.dictionary.cancel")}
          </Button>
          <Button variant="primary" disabled={!canAdd} onClick={add}>
            {t("settings.dictionary.add")}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3 text-sm">
        <label className="flex flex-col gap-1">
          <span className="text-text2">
            {t("settings.dictionary.numbers.ruleSaidLabel")}
          </span>
          <Input
            type="text"
            className="w-full"
            value={said}
            autoFocus
            onChange={(e) => setSaid(e.target.value)}
            onKeyDown={onKeyDown}
            placeholder={t("settings.dictionary.numbers.ruleSaidPlaceholder")}
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="text-text2">
            {t("settings.dictionary.numbers.ruleTypedLabel")}
          </span>
          <Input
            type="text"
            className="w-full"
            value={typed}
            onChange={(e) => setTyped(e.target.value)}
            onKeyDown={onKeyDown}
            placeholder={t("settings.dictionary.numbers.ruleTypedPlaceholder")}
          />
        </label>
      </div>
    </Dialog>
  );
};

const AddPhraseDialog: React.FC<{
  open: boolean;
  existing: string[];
  onAdd: (phrase: string) => Promise<boolean>;
  onClose: () => void;
}> = ({ open, existing, onAdd, onClose }) => {
  const { t } = useTranslation();
  const [phrase, setPhrase] = useState("");

  const canAdd =
    phrase.trim() !== "" &&
    !existing.some((other) => phraseKey(other) === phraseKey(phrase));

  const close = () => {
    setPhrase("");
    onClose();
  };
  const closeWhenSaved = useCloseWhenSaved(phrase, close);
  const add = () => {
    if (!canAdd) return;
    void closeWhenSaved(() => onAdd(phrase.trim().replace(/\s+/g, " ")));
  };
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== "Enter" || isComposingKeyEvent(e.nativeEvent)) return;
    e.preventDefault();
    add();
  };

  return (
    <Dialog
      open={open}
      title={t("settings.dictionary.numbers.keepDialogTitle")}
      closeLabel={t("common.close")}
      onOpenChange={(next) => !next && close()}
      footer={
        <>
          <Button variant="secondary" onClick={close}>
            {t("settings.dictionary.cancel")}
          </Button>
          <Button variant="primary" disabled={!canAdd} onClick={add}>
            {t("settings.dictionary.add")}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3 text-sm">
        <label className="flex flex-col gap-1">
          <span className="text-text2">
            {t("settings.dictionary.numbers.keepLabel")}
          </span>
          <Input
            type="text"
            className="w-full"
            value={phrase}
            autoFocus
            onChange={(e) => setPhrase(e.target.value)}
            onKeyDown={onKeyDown}
            placeholder={t("settings.dictionary.numbers.keepPlaceholder")}
          />
        </label>
      </div>
    </Dialog>
  );
};

/** How numbers are written: style, switches, your own rules and phrases to leave as words. */
export const NumbersSection: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting } = useSettings();
  const [addingRule, setAddingRule] = useState(false);
  const [addingPhrase, setAddingPhrase] = useState(false);
  const [builtin, setBuiltin] = useState<string[]>([]);
  const format = withDefaults(getSetting("number_format"));

  useEffect(() => {
    let alive = true;
    void commands.getBuiltinNumberPhrases().then((phrases) => {
      if (alive) setBuiltin(phrases);
    });
    return () => {
      alive = false;
    };
  }, []);

  const removedKeys = useMemo(
    () => new Set(format.removed_phrases.map(phraseKey)),
    [format.removed_phrases],
  );
  const phrases = useMemo(() => {
    const seen = new Set<string>();
    const all: string[] = [];
    for (const phrase of [
      ...builtin.filter((p) => !removedKeys.has(phraseKey(p))),
      ...format.keep_as_words,
    ]) {
      const key = phraseKey(phrase);
      if (seen.has(key)) continue;
      seen.add(key);
      all.push(phrase);
    }
    return all.sort((a, b) => a.localeCompare(b));
  }, [builtin, removedKeys, format.keep_as_words]);

  const removePhrase = (phrase: string) => {
    const current = currentFormat();
    const key = phraseKey(phrase);
    const isBuiltin = builtin.some((p) => phraseKey(p) === key);
    const alreadyRemoved = current.removed_phrases.some(
      (p) => phraseKey(p) === key,
    );
    void save({
      keep_as_words: current.keep_as_words.filter((p) => phraseKey(p) !== key),
      removed_phrases:
        isBuiltin && !alreadyRemoved
          ? [...current.removed_phrases, phrase]
          : current.removed_phrases,
    });
  };

  const spellOptions: DropdownOption[] = SPELL_OUT_CHOICES.map(
    ([value, name]) => ({
      value: String(value),
      label: t(`settings.dictionary.numbers.${name}`),
    }),
  );
  const styleOptions: DropdownOption[] = NUMBER_STYLES.map(
    ([value, label]) => ({
      value,
      label: label ?? t("settings.dictionary.numbers.styleLanguage"),
    }),
  );
  const off = t("settings.dictionary.numbers.off");
  const timeOptions: DropdownOption[] = [
    { value: "twelve", label: "3:30 PM" },
    { value: "twenty_four", label: "15:30" },
    { value: "off", label: off },
  ];
  const phoneOptions: DropdownOption[] = [
    ...PHONE_STYLES.map(([value, label]) => ({ value, label })),
    { value: "off", label: off },
  ];
  const largeOptions: DropdownOption[] = [
    { value: "words", label: t("settings.dictionary.numbers.largeWords") },
    { value: "digits", label: "2,000,000" },
  ];

  const spellValue = SPELL_OUT_CHOICES.some(
    ([value]) => value === format.spell_out_up_to,
  )
    ? String(format.spell_out_up_to)
    : "9";

  return (
    <>
      <SettingsGroup title={t("settings.dictionary.numbers.title")}>
        <SettingContainer
          title={t("settings.dictionary.numbers.enabled")}
          description={t("settings.dictionary.numbers.enabledHint")}
          grouped
          settingKeys={["number_format.enabled"]}
          control="free"
        >
          <Switch
            checked={format.enabled}
            ariaLabel={t("settings.dictionary.numbers.enabled")}
            onChange={(checked) => void save({ enabled: checked })}
          />
        </SettingContainer>
      </SettingsGroup>

      {format.enabled && (
        <>
          <SettingsGroup title={t("settings.dictionary.numbers.styleTitle")}>
            <SettingContainer
              title={t("settings.dictionary.numbers.spellOutUpTo")}
              description={t("settings.dictionary.numbers.spellOutUpToHint")}
              grouped
              settingKeys={["number_format.spell_out_up_to"]}
            >
              <Dropdown
                options={spellOptions}
                selectedValue={spellValue}
                onSelect={(value) =>
                  void save({ spell_out_up_to: Number(value) })
                }
              />
            </SettingContainer>
            <SettingContainer
              title={t("settings.dictionary.numbers.numberStyle")}
              description={t("settings.dictionary.numbers.numberStyleHint")}
              grouped
              settingKeys={["number_format.style"]}
            >
              <Dropdown
                options={styleOptions}
                selectedValue={format.style}
                onSelect={(value) => void save({ style: value as NumberStyle })}
              />
            </SettingContainer>
            <SettingContainer
              title={t("settings.dictionary.numbers.times")}
              description={t("settings.dictionary.numbers.timesHint")}
              grouped
              settingKeys={["number_format.times", "number_format.clock"]}
            >
              <Dropdown
                options={timeOptions}
                selectedValue={format.times ? format.clock : "off"}
                onSelect={(value) =>
                  void save(
                    value === "off"
                      ? { times: false }
                      : { times: true, clock: value as ClockStyle },
                  )
                }
              />
            </SettingContainer>
            <SettingContainer
              title={t("settings.dictionary.numbers.phoneNumbers")}
              description={t("settings.dictionary.numbers.phoneNumbersHint")}
              grouped
              settingKeys={[
                "number_format.phone_numbers",
                "number_format.phone_style",
              ]}
            >
              <Dropdown
                options={phoneOptions}
                selectedValue={
                  format.phone_numbers ? format.phone_style : "off"
                }
                onSelect={(value) =>
                  void save(
                    value === "off"
                      ? { phone_numbers: false }
                      : {
                          phone_numbers: true,
                          phone_style: value as PhoneStyle,
                        },
                  )
                }
              />
            </SettingContainer>
            <SettingContainer
              title={t("settings.dictionary.numbers.largeNumbers")}
              description={t("settings.dictionary.numbers.largeNumbersHint")}
              grouped
              settingKeys={["number_format.round_large"]}
            >
              <Dropdown
                options={largeOptions}
                selectedValue={format.round_large ? "words" : "digits"}
                onSelect={(value) =>
                  void save({ round_large: value === "words" })
                }
              />
            </SettingContainer>
          </SettingsGroup>

          <SettingsGroup title={t("settings.dictionary.numbers.digitsTitle")}>
            {DIGIT_SWITCHES.map(([key, name]) => (
              <SettingContainer
                key={key}
                title={t(`settings.dictionary.numbers.${name}`)}
                description={t(`settings.dictionary.numbers.${name}Hint`)}
                grouped
                settingKeys={[`number_format.${key}`]}
                control="free"
              >
                <Switch
                  checked={format[key]}
                  ariaLabel={t(`settings.dictionary.numbers.${name}`)}
                  onChange={(checked) => void save({ [key]: checked })}
                />
              </SettingContainer>
            ))}
          </SettingsGroup>

          <SettingsGroup title={t("settings.dictionary.numbers.rulesTitle")}>
            {format.rules.map((rule) => (
              <div
                key={phraseKey(rule.said)}
                data-row-size="1"
                className="row-1 flex items-center gap-2 px-4"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex min-w-0 items-center gap-1.5">
                    <span dir="auto" className="truncate text-text2">
                      {rule.said}
                    </span>
                    <ArrowRight
                      className="size-4 shrink-0 text-muted rtl:rotate-180"
                      aria-hidden="true"
                    />
                    <span dir="auto" className="truncate">
                      {rule.typed}
                    </span>
                  </div>
                </div>
                <Button
                  variant="secondary"
                  className="min-w-16"
                  onClick={() =>
                    void save({
                      rules: currentFormat().rules.filter(
                        (other) =>
                          phraseKey(other.said) !== phraseKey(rule.said),
                      ),
                    })
                  }
                >
                  {t("settings.dictionary.numbers.remove")}
                </Button>
              </div>
            ))}
            <div data-row-size="1" className="row-1 flex items-center px-4">
              <Button variant="secondary" onClick={() => setAddingRule(true)}>
                {t("settings.dictionary.numbers.ruleAdd")}
              </Button>
            </div>
          </SettingsGroup>

          <SettingsGroup
            title={t("settings.dictionary.numbers.keepTitle")}
            description={t("settings.dictionary.numbers.keepNote")}
          >
            {phrases.map((phrase) => (
              <div
                key={phraseKey(phrase)}
                data-row-size="1"
                className="row-1 flex items-center gap-2 px-4"
              >
                <span dir="auto" className="min-w-0 flex-1 truncate">
                  {phrase}
                </span>
                <Button
                  variant="secondary"
                  className="min-w-16"
                  onClick={() => removePhrase(phrase)}
                >
                  {t("settings.dictionary.numbers.remove")}
                </Button>
              </div>
            ))}
            <div
              data-row-size="1"
              className="row-1 flex items-center gap-2 px-4"
            >
              <Button variant="secondary" onClick={() => setAddingPhrase(true)}>
                {t("settings.dictionary.numbers.keepAdd")}
              </Button>
              {format.removed_phrases.length > 0 && (
                <Button
                  variant="secondary"
                  onClick={() => void save({ removed_phrases: [] })}
                >
                  {t("settings.dictionary.numbers.keepRestore")}
                </Button>
              )}
            </div>
          </SettingsGroup>
        </>
      )}

      <p className={noteClass}>{t("settings.dictionary.numbers.coverage")}</p>

      <AddRuleDialog
        open={addingRule}
        existing={format.rules}
        onAdd={(rule) => save({ rules: [...currentFormat().rules, rule] })}
        onClose={() => setAddingRule(false)}
      />
      <AddPhraseDialog
        open={addingPhrase}
        existing={phrases}
        onAdd={(phrase) =>
          save({
            keep_as_words: [...currentFormat().keep_as_words, phrase],
          })
        }
        onClose={() => setAddingPhrase(false)}
      />
    </>
  );
};
