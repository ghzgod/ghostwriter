import React, { useEffect, useRef, useState } from "react";
import { ArrowRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import {
  commands,
  type BuiltinMark,
  type BuiltinMarkEdit,
  type CustomMark,
  type MarkSpacing,
} from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { isComposingKeyEvent } from "@/lib/utils/keyboard";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import { ResetButton } from "../../ui/ResetButton";
import { useRowReset } from "../../ui/settingsReset";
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

/** A mark being added or edited; `fixedSpacing` hides the spacing choice. */
interface MarkDraft {
  said: string;
  typed: string;
  spacing: MarkSpacing;
}

const isLineBreak = (typed: string) => /^\n+$/.test(typed);

const AddMarkDialog: React.FC<{
  open: boolean;
  mode?: "add" | "edit";
  initial?: MarkDraft;
  fixedSpacing?: boolean;
  /** Phrases already taken, other than the one being edited. */
  taken: string[];
  onSave: (mark: MarkDraft) => void;
  onClose: () => void;
}> = ({
  open,
  mode = "add",
  initial,
  fixedSpacing = false,
  taken,
  onSave,
  onClose,
}) => {
  const { t } = useTranslation();
  const [said, setSaid] = useState("");
  const [typed, setTyped] = useState("");
  const [spacing, setSpacing] = useState<MarkSpacing>("before");
  // A line break cannot be typed into a text field: it is kept as it is.
  const lockedTyped = initial !== undefined && isLineBreak(initial.typed);

  // The fields start from the mark when the dialog opens, not on every render.
  const start = useRef(initial);
  start.current = initial;
  useEffect(() => {
    if (!open) return;
    setSaid(start.current?.said ?? "");
    setTyped(start.current?.typed ?? "");
    setSpacing(start.current?.spacing ?? "before");
  }, [open]);

  const canSave =
    said.trim() !== "" &&
    typed.trim() !== "" &&
    !taken.some((phrase) => markKey(phrase) === markKey(said));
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
    if (!canSave) return;
    onSave({
      said: said.trim(),
      typed: lockedTyped ? (initial?.typed ?? typed) : typed.trim(),
      spacing,
    });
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
      title={t(
        mode === "edit"
          ? "settings.dictionary.marks.editTitle"
          : "settings.dictionary.marks.dialogTitle",
      )}
      closeLabel={t("common.close")}
      onOpenChange={(next) => !next && close()}
      footer={
        <>
          <Button variant="secondary" onClick={close}>
            {t("settings.dictionary.cancel")}
          </Button>
          <Button variant="primary" disabled={!canSave} onClick={add}>
            {t(
              mode === "edit"
                ? "settings.dictionary.marks.save"
                : "settings.dictionary.add",
            )}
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
            value={
              lockedTyped ? t("settings.dictionary.marks.lineBreak") : typed
            }
            disabled={lockedTyped}
            onChange={(e) => setTyped(e.target.value)}
            onKeyDown={onKeyDown}
            placeholder={t("settings.dictionary.marks.typedPlaceholder")}
          />
        </label>
        {!fixedSpacing && (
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
        )}
      </div>
    </Dialog>
  );
};

/** What the dialog is open for. */
type Target =
  | { kind: "add" }
  | { kind: "custom"; index: number }
  | { kind: "builtin"; id: string };

const isDefaultEdit = (edit: BuiltinMarkEdit, mark: BuiltinMark) =>
  edit.enabled &&
  edit.said.trim().toLowerCase() === mark.id &&
  edit.typed === mark.typed;

/** Spoken marks: the built-in ones, quoting, and the user's own. */
export const PunctuationSection: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting } = useSettings();
  const [target, setTarget] = useState<Target | null>(null);
  const [builtins, setBuiltins] = useState<BuiltinMark[]>([]);
  const spokenPunctuation = getSetting("spoken_punctuation") ?? true;
  const quoteDirectSpeech = getSetting("quote_direct_speech") ?? true;
  const customMarks = getSetting("custom_marks") ?? [];
  const edits = getSetting("builtin_mark_edits") ?? [];
  // Takes part in the page's Restore Defaults.
  useRowReset(t("settings.dictionary.marks.title"), ["builtin_mark_edits"]);

  useEffect(() => {
    let live = true;
    void commands.getBuiltinMarks().then((list) => {
      if (live) setBuiltins(list);
    });
    return () => {
      live = false;
    };
  }, []);

  const editOf = (mark: BuiltinMark): BuiltinMarkEdit => ({
    enabled: true,
    ...mark,
    said: mark.id,
    ...edits.find((edit) => edit.id === mark.id),
  });
  const isEdited = (mark: BuiltinMark) =>
    edits.some((edit) => edit.id === mark.id && !isDefaultEdit(edit, mark));
  const writeEdit = (mark: BuiltinMark, next: BuiltinMarkEdit | null) => {
    const rest = edits.filter((edit) => edit.id !== mark.id);
    void updateSetting(
      "builtin_mark_edits",
      next && !isDefaultEdit(next, mark) ? [...rest, next] : rest,
    );
  };

  const building = target?.kind === "builtin";
  const editedBuiltin =
    target?.kind === "builtin"
      ? builtins.find((mark) => mark.id === target.id)
      : undefined;
  const editedCustom =
    target?.kind === "custom" ? customMarks[target.index] : undefined;
  const initial: MarkDraft | undefined = editedBuiltin
    ? {
        said: editOf(editedBuiltin).said,
        typed: editOf(editedBuiltin).typed,
        spacing: "before",
      }
    : editedCustom
      ? {
          said: editedCustom.said,
          typed: editedCustom.typed,
          spacing: editedCustom.spacing ?? "before",
        }
      : undefined;
  // Phrases in use, other than the mark being edited.
  const taken = [
    ...customMarks
      .filter((mark) => mark !== editedCustom)
      .map((mark) => mark.said),
    ...builtins
      .filter((mark) => mark !== editedBuiltin && editOf(mark).enabled)
      .map((mark) => editOf(mark).said),
  ];
  const save = (draft: MarkDraft) => {
    if (editedBuiltin) {
      writeEdit(editedBuiltin, {
        ...editOf(editedBuiltin),
        said: draft.said,
        typed: draft.typed,
      });
    } else if (target?.kind === "custom") {
      void updateSetting(
        "custom_marks",
        customMarks.map((mark) =>
          mark === editedCustom
            ? { said: draft.said, typed: draft.typed, spacing: draft.spacing }
            : mark,
        ),
      );
    } else {
      void updateSetting("custom_marks", [
        ...customMarks,
        { said: draft.said, typed: draft.typed, spacing: draft.spacing },
      ]);
    }
  };
  const typedText = (typed: string) =>
    isLineBreak(typed) ? t("settings.dictionary.marks.lineBreak") : typed;

  return (
    <>
      <SettingsGroup title={t("settings.dictionary.marks.title")}>
        <SettingContainer
          title={t("settings.dictionary.marks.say")}
          description={t("settings.dictionary.marks.sayHint")}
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
        {builtins.map((mark) => {
          const edit = editOf(mark);
          return (
            <div
              key={mark.id}
              data-testid="builtin-mark"
              data-row-size="1"
              className="row-1 flex items-center gap-2 px-4"
            >
              <div
                className={`flex min-w-0 flex-1 items-center gap-1.5${spokenPunctuation ? "" : " opacity-50"}`}
              >
                <span className="w-36 shrink-0 truncate text-text2">
                  {edit.said}
                </span>
                <ArrowRight
                  className="size-4 shrink-0 text-muted"
                  aria-hidden="true"
                />
                <span className="truncate">{typedText(edit.typed)}</span>
              </div>
              <Button
                variant="secondary"
                className="min-w-16"
                disabled={!spokenPunctuation}
                onClick={() => setTarget({ kind: "builtin", id: mark.id })}
              >
                {t("settings.dictionary.marks.edit")}
              </Button>
              {isEdited(mark) && (
                <ResetButton
                  onClick={() => writeEdit(mark, null)}
                  disabled={!spokenPunctuation}
                  ariaLabel={t("settings.dictionary.marks.restore", {
                    said: mark.id,
                  })}
                  title={t("settings.dictionary.marks.restore", {
                    said: mark.id,
                  })}
                />
              )}
              <Switch
                checked={edit.enabled}
                disabled={!spokenPunctuation}
                ariaLabel={edit.said}
                onChange={(checked) =>
                  writeEdit(mark, { ...edit, enabled: checked })
                }
              />
            </div>
          );
        })}
        <SettingContainer
          title={t("settings.dictionary.marks.quote")}
          description={t("settings.dictionary.marks.quoteHint")}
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
        {customMarks.map((mark, index) => (
          <div
            key={markKey(mark.said)}
            data-row-size="2"
            className="row-2 flex items-center gap-2 px-4"
          >
            <div className="min-w-0 flex-1">
              <div className="flex min-w-0 items-center gap-1.5">
                <span className="truncate text-text2">{mark.said}</span>
                <ArrowRight
                  className="size-4 shrink-0 text-muted"
                  aria-hidden="true"
                />
                <span className="truncate">{typedText(mark.typed)}</span>
              </div>
              <div className="mt-0.5 truncate text-xs text-text2">
                {t(
                  `settings.dictionary.marks.${MARK_SPACING_KEYS[mark.spacing ?? "before"]}`,
                )}
              </div>
            </div>
            <Button
              variant="secondary"
              className="min-w-16"
              onClick={() => setTarget({ kind: "custom", index })}
            >
              {t("settings.dictionary.marks.edit")}
            </Button>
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
        <div data-row-size="1" className="row-1 flex items-center px-4">
          <Button
            variant="secondary"
            onClick={() => setTarget({ kind: "add" })}
          >
            {t("settings.dictionary.marks.add")}
          </Button>
        </div>
      </SettingsGroup>
      <p className={noteClass}>{t("settings.dictionary.marks.note")}</p>
      <AddMarkDialog
        open={target !== null}
        mode={target === null || target.kind === "add" ? "add" : "edit"}
        initial={initial}
        fixedSpacing={building}
        taken={taken}
        onSave={save}
        onClose={() => setTarget(null)}
      />
    </>
  );
};
