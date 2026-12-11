import React, { useState } from "react";
import { ArrowRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { CustomMark, MarkSpacing } from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { isComposingKeyEvent } from "@/lib/utils/keyboard";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import { Dropdown, type DropdownOption } from "../../ui/Dropdown";
import { Input } from "../../ui/Input";
import { SettingContainer } from "../../ui/SettingContainer";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { Switch } from "../../ui/Switch";
import { noteClass } from "./sectionStyles";

// How a spoken mark sits against its neighbours: the translation key for
// each, in the dialog's order.
const MARK_SPACING_KEYS: Record<MarkSpacing, string> = {
  before: "spacingBefore",
  after: "spacingAfter",
  spaced: "spacingSpaced",
};

/** The same phrase, whatever its case or padding. */
const markKey = (said: string) => said.trim().toLowerCase();

const AddMarkDialog: React.FC<{
  open: boolean;
  existing: CustomMark[];
  onAdd: (mark: CustomMark) => void;
  onClose: () => void;
}> = ({ open, existing, onAdd, onClose }) => {
  const { t } = useTranslation();
  const [said, setSaid] = useState("");
  const [typed, setTyped] = useState("");
  const [spacing, setSpacing] = useState<MarkSpacing>("before");

  const canAdd =
    said.trim() !== "" &&
    typed.trim() !== "" &&
    !existing.some((mark) => markKey(mark.said) === markKey(said));
  const spacingOptions: DropdownOption[] = Object.entries(
    MARK_SPACING_KEYS,
  ).map(([value, name]) => ({
    value,
    label: t(`settings.dictionary.marks.${name}`),
  }));

  const close = () => {
    setSaid("");
    setTyped("");
    setSpacing("before");
    onClose();
  };
  const add = () => {
    if (!canAdd) return;
    onAdd({ said: said.trim(), typed: typed.trim(), spacing });
    close();
  };
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== "Enter" || isComposingKeyEvent(e.nativeEvent)) return;
    e.preventDefault();
    add();
  };

  return (
    <Dialog
      open={open}
      title={t("settings.dictionary.marks.dialogTitle")}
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
            {t("settings.dictionary.marks.saidLabel")}
          </span>
          <Input
            type="text"
            className="w-full"
            value={said}
            autoFocus
            onChange={(e) => setSaid(e.target.value)}
            onKeyDown={onKeyDown}
            placeholder={t("settings.dictionary.marks.saidPlaceholder")}
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="text-text2">
            {t("settings.dictionary.marks.typedLabel")}
          </span>
          <Input
            type="text"
            className="w-full"
            value={typed}
            onChange={(e) => setTyped(e.target.value)}
            onKeyDown={onKeyDown}
            placeholder={t("settings.dictionary.marks.typedPlaceholder")}
          />
        </label>
        <div className="flex items-center justify-between gap-3">
          <span className="text-text2">
            {t("settings.dictionary.marks.spacingLabel")}
          </span>
          <Dropdown
            options={spacingOptions}
            selectedValue={spacing}
            onSelect={(value) => setSpacing(value as MarkSpacing)}
          />
        </div>
      </div>
    </Dialog>
  );
};

/** Spoken marks: the built-in ones, quoting, and the user's own. */
export const PunctuationSection: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting } = useSettings();
  const [addingMark, setAddingMark] = useState(false);
  const spokenPunctuation = getSetting("spoken_punctuation") ?? true;
  const quoteDirectSpeech = getSetting("quote_direct_speech") ?? true;
  const customMarks = getSetting("custom_marks") ?? [];

  return (
    <>
      <SettingsGroup title={t("settings.dictionary.marks.title")}>
        <SettingContainer
          title={t("settings.dictionary.marks.say")}
          description={t("settings.dictionary.marks.sayHint")}
          descriptionMode="inline"
          grouped
          settingKeys={["spoken_punctuation"]}
          control="free"
        >
          <Switch
            checked={spokenPunctuation}
            ariaLabel={t("settings.dictionary.marks.say")}
            onChange={(checked) =>
              void updateSetting("spoken_punctuation", checked)
            }
          />
        </SettingContainer>
        <SettingContainer
          title={t("settings.dictionary.marks.quote")}
          description={t("settings.dictionary.marks.quoteHint")}
          descriptionMode="inline"
          grouped
          settingKeys={["quote_direct_speech"]}
          control="free"
        >
          <Switch
            checked={quoteDirectSpeech}
            ariaLabel={t("settings.dictionary.marks.quote")}
            onChange={(checked) =>
              void updateSetting("quote_direct_speech", checked)
            }
          />
        </SettingContainer>
        {customMarks.map((mark) => (
          <div
            key={markKey(mark.said)}
            className="flex min-h-11 items-center gap-2 px-4 py-2"
          >
            <div className="min-w-0 flex-1">
              <div className="flex min-w-0 items-center gap-1.5">
                <span className="truncate text-text2">{mark.said}</span>
                <ArrowRight
                  className="size-3 shrink-0 text-muted"
                  aria-hidden="true"
                />
                <span className="truncate">
                  {/^\n+$/.test(mark.typed)
                    ? t("settings.dictionary.marks.lineBreak")
                    : mark.typed}
                </span>
              </div>
              <div className="mt-0.5 text-xs text-text2">
                {t(
                  `settings.dictionary.marks.${MARK_SPACING_KEYS[mark.spacing ?? "before"]}`,
                )}
              </div>
            </div>
            <Button
              variant="secondary"
              className="min-w-16"
              onClick={() =>
                void updateSetting(
                  "custom_marks",
                  customMarks.filter((other) => other !== mark),
                )
              }
            >
              {t("settings.dictionary.marks.remove")}
            </Button>
          </div>
        ))}
        <div className="flex min-h-11 items-center px-4 py-2">
          <Button variant="secondary" onClick={() => setAddingMark(true)}>
            {t("settings.dictionary.marks.add")}
          </Button>
        </div>
      </SettingsGroup>
      <p className={noteClass}>{t("settings.dictionary.marks.note")}</p>
      <AddMarkDialog
        open={addingMark}
        existing={customMarks}
        onAdd={(mark) =>
          void updateSetting("custom_marks", [...customMarks, mark])
        }
        onClose={() => setAddingMark(false)}
      />
    </>
  );
};
