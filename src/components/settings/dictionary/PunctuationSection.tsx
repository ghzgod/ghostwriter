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
import { editPlace } from "./editPlace";
import { noteClass } from "./sectionStyles";
import { useCloseWhenSaved } from "./useCloseWhenSaved";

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
  title: string;
  initial?: MarkDraft;
  fixedSpacing?: boolean;
  /** Phrases already taken, other than the one being edited. */
  taken: string[];
  onSave: (mark: MarkDraft) => Promise<boolean>;
  onClose: () => void;
}> = ({
  open,
  title,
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
    (lockedTyped || typed.trim() !== "") &&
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
  const closeWhenSaved = useCloseWhenSaved([said, typed, spacing], close);
  const add = () => {
    if (!canSave) return;
    void closeWhenSaved(() =>
      onSave({
        said: said.trim(),
        typed: lockedTyped ? (initial?.typed ?? typed) : typed.trim(),
        spacing,
      }),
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
      title={title}
      closeLabel={t("common.close")}
      onOpenChange={(next) => !next && close()}
      footer={
        <>
          <Button variant="secondary" onClick={close}>
            {t("settings.dictionary.cancel")}
          </Button>
          <Button variant="primary" disabled={!canSave} onClick={add}>
            {t(
              initial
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
  | { kind: "custom"; index: number; key: string }
  | { kind: "builtin"; id: string };

const isDefaultEdit = (edit: BuiltinMarkEdit, mark: BuiltinMark) =>
  edit.enabled &&
  edit.said.trim().toLowerCase() === mark.id &&
  edit.typed === mark.typed;

/** Spoken marks: the built-in ones, quoting, the user's own, and symbols. */
export const PunctuationSection: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting } = useSettings();
  const [target, setTarget] = useState<Target | null>(null);
  const [builtins, setBuiltins] = useState<BuiltinMark[]>([]);
  const spokenPunctuation = getSetting("spoken_punctuation") ?? true;
  const spokenSymbols = getSetting("spoken_symbols") ?? true;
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
    id: mark.id,
    said: mark.id,
    typed: mark.typed,
    ...edits.find((edit) => edit.id === mark.id),
  });
  const isEdited = (mark: BuiltinMark) =>
    edits.some((edit) => edit.id === mark.id && !isDefaultEdit(edit, mark));
  const writeEdit = (mark: BuiltinMark, next: BuiltinMarkEdit | null) => {
    const rest = edits.filter((edit) => edit.id !== mark.id);
    return updateSetting(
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
    target?.kind === "custom"
      ? customMarks[
          editPlace(customMarks, target.index, target.key, (mark) =>
            markKey(mark.said),
          )
        ]
      : undefined;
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
  // Phrases in use, other than the mark being edited. An added mark keeps its
  // own phrase even where a built-in one has it too.
  const taken = [
    ...customMarks
      .filter((mark) => mark !== editedCustom)
      .map((mark) => mark.said),
    ...builtins
      .filter((mark) => mark !== editedBuiltin && editOf(mark).enabled)
      .map((mark) => editOf(mark).said),
  ].filter(
    (phrase) => !editedCustom || markKey(phrase) !== markKey(editedCustom.said),
  );
  const save = (draft: MarkDraft) => {
    if (editedBuiltin) {
      return writeEdit(editedBuiltin, {
        ...editOf(editedBuiltin),
        said: draft.said,
        typed: draft.typed,
      });
    } else if (target?.kind === "custom" && editedCustom) {
      const editing = target;
      return updateSetting(
        "custom_marks",
        customMarks.map((mark) =>
          mark === editedCustom
            ? { said: draft.said, typed: draft.typed, spacing: draft.spacing }
            : mark,
        ),
      ).then((saved) => {
        if (saved)
          setTarget((now) =>
            now === editing ? { ...editing, key: markKey(draft.said) } : now,
          );
        return saved;
      });
    } else {
      // A new mark, or one just added that is gone again: its write failed.
      const adding = target;
      const index = customMarks.length;
      return updateSetting("custom_marks", [
        ...customMarks,
        { said: draft.said, typed: draft.typed, spacing: draft.spacing },
      ]).then((saved) => {
        // Typed on while it saved: the next Save updates this mark.
        if (saved)
          setTarget((now) =>
            now === adding
              ? { kind: "custom", index, key: markKey(draft.said) }
              : now,
          );
        return saved;
      });
    }
  };
  const typedText = (typed: string) =>
    isLineBreak(typed) ? t("settings.dictionary.marks.lineBreak") : typed;

  const builtinRow = (mark: BuiltinMark) => {
    const edit = editOf(mark);
    const on = mark.symbol ? spokenSymbols : spokenPunctuation;
    return (
      <div
        key={mark.id}
        data-testid="builtin-mark"
        data-row-size="1"
        className="row-1 flex items-center gap-2 px-4"
      >
        <div
          className={`flex min-w-0 flex-1 items-center gap-1.5${on ? "" : " opacity-50"}`}
        >
          <span dir="auto" className="w-36 shrink-0 truncate text-text2">
            {edit.said}
          </span>
          <ArrowRight
            className="size-4 shrink-0 text-muted rtl:rotate-180"
            aria-hidden="true"
          />
          <span dir="auto" className="truncate">
            {typedText(edit.typed)}
          </span>
        </div>
        <Button
          variant="secondary"
          className="min-w-16"
          disabled={!on}
          onClick={() => setTarget({ kind: "builtin", id: mark.id })}
        >
          {t("settings.dictionary.marks.edit")}
        </Button>
        {isEdited(mark) ? (
          <ResetButton
            className="shrink-0"
            onClick={() => writeEdit(mark, null)}
            disabled={!on}
            ariaLabel={t("settings.dictionary.marks.restore", {
              said: mark.id,
            })}
            title={t("settings.dictionary.marks.restore", {
              said: mark.id,
            })}
          />
        ) : (
          // Its place is kept, so the buttons line up from row to row.
          <span className="size-6 shrink-0" aria-hidden="true" />
        )}
        <Switch
          checked={edit.enabled}
          disabled={!on}
          ariaLabel={edit.said}
          onChange={(checked) => writeEdit(mark, { ...edit, enabled: checked })}
        />
      </div>
    );
  };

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
        {builtins.filter((mark) => !mark.symbol).map(builtinRow)}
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
                <span dir="auto" className="truncate text-text2">
                  {mark.said}
                </span>
                <ArrowRight
                  className="size-4 shrink-0 text-muted rtl:rotate-180"
                  aria-hidden="true"
                />
                <span dir="auto" className="truncate">
                  {typedText(mark.typed)}
                </span>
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
              onClick={() =>
                setTarget({ kind: "custom", index, key: markKey(mark.said) })
              }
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
      <SettingsGroup title={t("settings.dictionary.patterns.spokenSymbols")}>
        <SettingContainer
          title={t("settings.dictionary.marks.saySymbols")}
          description={t("settings.dictionary.marks.saySymbolsHint")}
          grouped
          settingKeys={["spoken_symbols"]}
          control="free"
        >
          <Switch
            checked={spokenSymbols}
            ariaLabel={t("settings.dictionary.marks.saySymbols")}
            onChange={(checked) =>
              void updateSetting("spoken_symbols", checked)
            }
          />
        </SettingContainer>
        {builtins.filter((mark) => mark.symbol).map(builtinRow)}
      </SettingsGroup>
      <p className={noteClass}>{t("settings.dictionary.marks.note")}</p>
      <AddMarkDialog
        open={target !== null}
        title={t(
          editedBuiltin?.symbol
            ? "settings.dictionary.marks.editSymbolTitle"
            : editedBuiltin || editedCustom
              ? "settings.dictionary.marks.editTitle"
              : "settings.dictionary.marks.dialogTitle",
        )}
        initial={initial}
        fixedSpacing={building}
        taken={taken}
        onSave={save}
        onClose={() => setTarget(null)}
      />
    </>
  );
};
