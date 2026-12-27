import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowRight,
  ChevronRight,
  CircleCheck,
  CircleX,
  X,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import {
  commands,
  type PartKind,
  type PatternPart,
  type PatternTest,
  type SpokenPattern,
} from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import { Dropdown, type DropdownOption } from "../../ui/Dropdown";
import { InfoTooltip } from "../../ui/InfoTooltip";
import { Input } from "../../ui/Input";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { Switch } from "../../ui/Switch";
import { editPlace } from "./editPlace";
import { noteClass } from "./sectionStyles";
import { useCloseWhenSaved } from "./useCloseWhenSaved";

const P = "settings.dictionary.patterns";

/** The part kinds, in the pop-up's order, with their translation keys. */
const PART_KINDS: Record<PartKind, string> = {
  one_word: "kindOneWord",
  name: "kindName",
  few_words: "kindFewWords",
  number: "kindNumber",
  web_address: "kindWebAddress",
  one_of: "kindOneOf",
};

const SLOT = /\{([^{}\s]+)\}/g;

/** The {slot} names in `said`, once each, in order. */
const slotsIn = (said: string): string[] => [
  ...new Set([...said.matchAll(SLOT)].map((m) => m[1])),
];

/** Text split into literal runs and {slot} runs. */
const splitSlots = (text: string) => {
  const out: { text: string; slot: string | null }[] = [];
  let at = 0;
  for (const m of text.matchAll(SLOT)) {
    if (m.index > at) out.push({ text: text.slice(at, m.index), slot: null });
    out.push({ text: m[0], slot: m[1] });
    at = m.index + m[0].length;
  }
  if (at < text.length) out.push({ text: text.slice(at), slot: null });
  return out;
};

const nameKey = (name: string) => name.trim().toLowerCase();

const blankPattern = (): SpokenPattern => ({
  name: "",
  enabled: true,
  said: "",
  typed: "",
  parts: [],
  spoken_symbols: true,
  lowercase: false,
  only_when: [],
  is_regex: false,
});

/** A pattern's shape in a row: slots as chips, literal words as text. */
const Shape: React.FC<{ text: string; regex: boolean }> = ({ text, regex }) =>
  regex ? (
    <span dir="auto" className="inline-block max-w-full truncate align-bottom">
      {text}
    </span>
  ) : (
    <span dir="auto" className="inline-block max-w-full truncate align-bottom">
      {splitSlots(text).map((run, i) =>
        run.slot ? (
          <span
            key={i}
            className="mx-0.5 rounded-[4px] bg-[color-mix(in_srgb,var(--accent)_14%,transparent)] px-1 font-medium text-accent-text"
          >
            {run.slot}
          </span>
        ) : (
          <span key={i}>{run.text}</span>
        ),
      )}
    </span>
  );

/**
 * A text field whose {slot} words are tinted. The input's own text is clear
 * and a copy behind it carries the tint, so the caret and selection stay native.
 */
const SlotInput: React.FC<{
  value: string;
  onChange: (value: string) => void;
  badSlot?: string | null;
  regex?: boolean;
  autoFocus?: boolean;
  placeholder?: string;
  ariaLabel: string;
  invalid?: boolean;
}> = ({
  value,
  onChange,
  badSlot,
  regex,
  autoFocus,
  placeholder,
  ariaLabel,
  invalid,
}) => {
  const mirror = useRef<HTMLDivElement>(null);
  const syncScroll = (e: React.UIEvent<HTMLInputElement>) => {
    if (mirror.current) mirror.current.scrollLeft = e.currentTarget.scrollLeft;
  };
  return (
    <div className="relative" dir={value ? "auto" : undefined}>
      {!regex && (
        <div
          ref={mirror}
          aria-hidden="true"
          className="pointer-events-none absolute inset-0 overflow-hidden whitespace-pre border-[0.5px] border-transparent px-2 text-sm leading-6 text-text"
        >
          {splitSlots(value).map((run, i) =>
            run.slot ? (
              <span
                key={i}
                className={`rounded-[3px] ${
                  run.slot === badSlot
                    ? "bg-[color-mix(in_srgb,var(--neg)_16%,transparent)] text-neg"
                    : "bg-[color-mix(in_srgb,var(--accent)_14%,transparent)] text-accent-text"
                }`}
              >
                {run.text}
              </span>
            ) : (
              <span key={i}>{run.text}</span>
            ),
          )}
        </div>
      )}
      <Input
        type="text"
        aria-label={ariaLabel}
        aria-invalid={invalid || undefined}
        className={`relative w-full bg-transparent ${
          regex ? "" : "text-transparent caret-[var(--text)]"
        } ${invalid ? "border-neg" : ""}`}
        style={regex ? undefined : { background: "transparent" }}
        value={value}
        autoFocus={autoFocus}
        placeholder={placeholder}
        spellCheck={false}
        onScroll={syncScroll}
        onChange={(e) => {
          onChange(e.target.value);
          syncScroll(e as unknown as React.UIEvent<HTMLInputElement>);
        }}
      />
    </div>
  );
};

/** A label over its field, with the field's explanation behind an info icon. */
/** A labeled field. Its error sits at the end of the label line, so the
 * form below never moves when one appears. */
const Field: React.FC<{
  label: string;
  info?: string;
  error?: string | null;
  children: React.ReactNode;
}> = ({ label, info, error, children }) => (
  <div className="flex flex-col gap-1">
    <div className="flex min-h-5 items-center gap-1 text-text2">
      <span>{label}</span>
      {info && <InfoTooltip text={info} />}
      {error && (
        <span
          role="alert"
          title={error}
          className="ms-auto truncate ps-2 text-xs text-neg"
        >
          {error}
        </span>
      )}
    </div>
    {children}
  </div>
);

const ToggleRow: React.FC<{
  label: string;
  info?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}> = ({ label, info, checked, onChange }) => (
  <div className="flex min-h-10 items-center gap-2 px-3 py-2">
    <span className="flex flex-1 items-center gap-1">
      {label}
      {info && <InfoTooltip text={info} />}
    </span>
    <Switch checked={checked} ariaLabel={label} onChange={onChange} />
  </div>
);

/**
 * A list of words as removable chips, with a field that adds one on Return
 * or a comma. Backspace in the empty field removes the last chip.
 */
const WordChips: React.FC<{
  words: string[];
  onChange: (words: string[]) => void;
  /** Told what is in the field and not a chip yet. */
  onTyping: (text: string) => void;
  ariaLabel: string;
}> = ({ words, onChange, onTyping, ariaLabel }) => {
  const { t } = useTranslation();
  const [entry, setEntryText] = useState("");
  const setEntry = (text: string) => {
    setEntryText(text);
    onTyping(text);
  };
  const commit = (text: string) => {
    const added = text
      .split(",")
      .map((w) => w.trim())
      .filter((w) => w && !words.some((o) => nameKey(o) === nameKey(w)));
    if (added.length > 0) onChange([...words, ...added]);
    setEntry("");
  };
  return (
    <div className="flex min-h-6 flex-wrap items-center gap-1 rounded-[5px] border-[0.5px] border-[var(--field-border)] bg-[var(--field)] px-1 py-px shadow-[var(--field-shadow)] focus-within:border-accent focus-within:ring-2 focus-within:ring-[color-mix(in_srgb,var(--accent)_30%,transparent)]">
      {words.map((word) => (
        <span
          key={nameKey(word)}
          className="inline-flex h-5 items-center gap-0.5 rounded-[4px] bg-[color-mix(in_srgb,var(--text)_8%,transparent)] ps-2 pe-0.5"
        >
          {word}
          <button
            type="button"
            aria-label={t(`${P}.removeWord`, { word })}
            className="grid size-4 cursor-default place-items-center rounded-[3px] text-muted hover:text-text"
            onClick={() => onChange(words.filter((w) => w !== word))}
          >
            <X className="size-4" aria-hidden="true" />
          </button>
        </span>
      ))}
      <input
        type="text"
        aria-label={ariaLabel}
        className="h-5 min-w-24 flex-1 bg-transparent px-1 text-sm text-text outline-none placeholder:text-text2"
        value={entry}
        placeholder={t(`${P}.addWord`)}
        onChange={(e) => {
          const next = e.target.value;
          if (next.includes(",")) commit(next);
          else setEntry(next);
        }}
        onBlur={() => commit(entry)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) {
            e.preventDefault();
            commit(entry);
          } else if (e.key === "Backspace" && entry === "" && words.length) {
            onChange(words.slice(0, -1));
          }
        }}
      />
    </div>
  );
};

const PatternDialog: React.FC<{
  open: boolean;
  initial: SpokenPattern | null;
  isNew: boolean;
  takenNames: string[];
  onSave: (pattern: SpokenPattern) => Promise<boolean>;
  onDelete: () => void;
  onClose: () => void;
}> = ({ open, initial, isNew, takenNames, onSave, onDelete, onClose }) => {
  const { t } = useTranslation();
  // Mounted fresh for each opening (the parent keys it), so the first frame
  // already shows the pattern being edited.
  const [draft, setDraft] = useState<SpokenPattern>(
    () => initial ?? blankPattern(),
  );
  const [onlyWhen, setOnlyWhen] = useState<string[]>(
    () => initial?.only_when ?? [],
  );
  const [oneOf, setOneOf] = useState<Record<string, string[]>>(() =>
    Object.fromEntries(
      (initial?.parts ?? []).map((p) => [p.slot, p.words ?? []]),
    ),
  );
  const [sample, setSample] = useState("");
  const [test, setTest] = useState<PatternTest | null>(null);

  // Words typed into a chip field and not added yet, by field.
  const [typing, setTyping] = useState<Record<string, string>>({});
  const typingIn = (field: string) => (text: string) =>
    setTyping((now) => ({ ...now, [field]: text }));

  const closeWhenSaved = useCloseWhenSaved(
    [draft, onlyWhen, oneOf, Object.values(typing).filter(Boolean)],
    onClose,
  );

  const slots = useMemo(() => slotsIn(draft.said), [draft.said]);
  const kindOf = (slot: string): PartKind =>
    draft.parts?.find((p) => p.slot === slot)?.kind ?? "one_word";

  /** The pattern as it would be saved. */
  const built = useMemo<SpokenPattern>(() => {
    const parts: PatternPart[] = slots.map((slot) => {
      const kind =
        draft.parts?.find((p) => p.slot === slot)?.kind ?? "one_word";
      return {
        slot,
        kind,
        words: kind === "one_of" ? (oneOf[slot] ?? []) : [],
      };
    });
    return {
      ...draft,
      name: draft.name.trim(),
      parts: draft.is_regex ? [] : parts,
      only_when: onlyWhen,
    };
  }, [draft, slots, oneOf, onlyWhen]);

  // Ask the engine what the pattern does to the sample, and what's wrong
  // with it, as the person types.
  useEffect(() => {
    if (!open) return;
    let live = true;
    const timer = window.setTimeout(() => {
      void commands.testSpokenPattern(built, sample).then((result) => {
        if (live) setTest(result);
      });
    }, 120);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [open, built, sample]);

  const problem = test?.problem ?? null;
  const badSlot = problem?.code === "unknown_slot" ? problem.slot : null;
  // While it is saved, a new pattern is already in the list itself.
  const [savingAs, setSavingAs] = useState<string | null>(null);
  const nameTaken =
    nameKey(draft.name) !== savingAs &&
    takenNames.includes(nameKey(draft.name));
  const canSave =
    draft.name.trim() !== "" &&
    !nameTaken &&
    draft.said.trim() !== "" &&
    draft.typed.trim() !== "" &&
    problem === null;

  const problemText = (() => {
    if (!problem) return null;
    switch (problem.code) {
      case "unknown_slot":
        return t(`${P}.problemUnknownSlot`, {
          slot: `{${problem.slot}}`,
        });
      case "bad_regex":
        return t(`${P}.problemBadRegex`);
      default:
        return null;
    }
  })();

  const kindOptions: DropdownOption[] = Object.entries(PART_KINDS).map(
    ([value, key]) => ({ value, label: t(`${P}.${key}`) }),
  );
  const set = (patch: Partial<SpokenPattern>) =>
    setDraft((d) => ({ ...d, ...patch }));
  const setKind = (slot: string, kind: PartKind) =>
    set({
      parts: [
        ...(draft.parts ?? []).filter((p) => p.slot !== slot),
        { slot, kind, words: [] },
      ],
    });

  return (
    <Dialog
      open={open}
      title={isNew ? t(`${P}.addTitle`) : draft.name || t(`${P}.editTitle`)}
      closeLabel={t("common.close")}
      onOpenChange={(next) => !next && onClose()}
      // One size whatever the content: errors, parts and the try-it result
      // scroll inside instead of moving the dialog's edges.
      className="h-[min(40rem,calc(100dvh-3rem))]"
      contentClassName="flex-1 [scrollbar-gutter:stable]"
      footer={
        <>
          {!isNew && (
            <Button
              variant="danger-ghost"
              className="me-auto"
              onClick={onDelete}
            >
              {t(`${P}.delete`)}
            </Button>
          )}
          <Button variant="secondary" onClick={onClose}>
            {t("settings.dictionary.cancel")}
          </Button>
          <Button
            variant="primary"
            disabled={!canSave}
            onClick={() =>
              canSave &&
              void closeWhenSaved(async () => {
                setSavingAs(nameKey(draft.name));
                const saved = await onSave(built);
                setSavingAs(null);
                return saved;
              })
            }
          >
            {t(`${P}.save`)}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3 text-sm">
        <Field
          label={t(`${P}.nameLabel`)}
          error={nameTaken ? t(`${P}.nameTaken`) : null}
        >
          <Input
            type="text"
            className="w-full"
            value={draft.name}
            aria-label={t(`${P}.nameLabel`)}
            autoFocus
            aria-invalid={nameTaken || undefined}
            onChange={(e) => set({ name: e.target.value })}
            placeholder={t(`${P}.namePlaceholder`)}
          />
        </Field>

        <Field
          label={t(`${P}.saidLabel`)}
          info={t(draft.is_regex ? `${P}.saidInfoRegex` : `${P}.saidInfo`)}
        >
          <SlotInput
            ariaLabel={t(`${P}.saidLabel`)}
            value={draft.said}
            regex={draft.is_regex}
            invalid={problem?.code === "bad_regex"}
            placeholder={t(
              draft.is_regex
                ? `${P}.saidPlaceholderRegex`
                : `${P}.saidPlaceholder`,
            )}
            onChange={(said) => set({ said })}
          />
        </Field>

        <Field
          label={t(`${P}.typedLabel`)}
          info={draft.is_regex ? t(`${P}.typedInfoRegex`) : undefined}
          error={problemText}
        >
          <SlotInput
            ariaLabel={t(`${P}.typedLabel`)}
            value={draft.typed}
            badSlot={badSlot}
            invalid={badSlot !== null}
            placeholder={t(`${P}.typedPlaceholder`)}
            onChange={(typed) => set({ typed })}
          />
        </Field>

        <Field label={t(`${P}.partsLabel`)}>
          <div className="divide-y divide-line rounded-[10px] border border-line">
            {!draft.is_regex &&
              slots.map((slot) => (
                <div key={slot} className="flex flex-col gap-2 px-3 py-2">
                  <div className="flex min-h-6 items-center gap-2">
                    <span className="min-w-0 flex-1">
                      <Shape text={`{${slot}}`} regex={false} />
                    </span>
                    <Dropdown
                      options={kindOptions}
                      selectedValue={kindOf(slot)}
                      ariaLabel={t(`${P}.kindLabel`, { slot })}
                      onSelect={(kind) => setKind(slot, kind as PartKind)}
                    />
                  </div>
                  {kindOf(slot) === "one_of" && (
                    <WordChips
                      ariaLabel={t(`${P}.oneOfLabel`, { slot })}
                      words={oneOf[slot] ?? []}
                      onChange={(words) =>
                        setOneOf((o) => ({ ...o, [slot]: words }))
                      }
                      onTyping={typingIn(`one of ${slot}`)}
                    />
                  )}
                </div>
              ))}
            {!draft.is_regex && (
              <ToggleRow
                label={t(`${P}.spokenSymbols`)}
                info={t(`${P}.spokenSymbolsInfo`)}
                checked={draft.spoken_symbols ?? false}
                onChange={(spoken_symbols) => set({ spoken_symbols })}
              />
            )}
            <ToggleRow
              label={t(`${P}.lowercase`)}
              checked={draft.lowercase ?? false}
              onChange={(lowercase) => set({ lowercase })}
            />
            <ToggleRow
              label={t(`${P}.regex`)}
              info={t(`${P}.regexInfo`)}
              checked={draft.is_regex ?? false}
              onChange={(is_regex) => set({ is_regex })}
            />
          </div>
        </Field>

        <Field label={t(`${P}.onlyWhenLabel`)} info={t(`${P}.onlyWhenInfo`)}>
          <WordChips
            ariaLabel={t(`${P}.onlyWhenLabel`)}
            words={onlyWhen}
            onChange={setOnlyWhen}
            onTyping={typingIn("only when")}
          />
        </Field>

        <Field label={t(`${P}.tryLabel`)}>
          <div className="flex flex-col gap-2 rounded-[10px] bg-wash p-3">
            <Input
              type="text"
              className="w-full"
              value={sample}
              aria-label={t(`${P}.tryLabel`)}
              placeholder={t(`${P}.tryPlaceholder`)}
              onChange={(e) => setSample(e.target.value)}
            />
            {sample.trim() !== "" && test && !problem && (
              <div className="flex items-start gap-2" aria-live="polite">
                {test.matched ? (
                  <CircleCheck
                    className="mt-px size-4 shrink-0 text-pos"
                    aria-label={t(`${P}.matched`)}
                  />
                ) : (
                  <CircleX
                    className="mt-px size-4 shrink-0 text-neg"
                    aria-hidden="true"
                  />
                )}
                {test.matched ? (
                  <span className="min-w-0 break-words">
                    {test.pieces.map((piece, i) =>
                      piece.changed ? (
                        <mark
                          key={i}
                          className="rounded-[4px] bg-[color-mix(in_srgb,var(--pos)_18%,transparent)] px-0.5 text-text"
                        >
                          {piece.text}
                        </mark>
                      ) : (
                        <span key={i}>{piece.text}</span>
                      ),
                    )}
                  </span>
                ) : (
                  <span>{t(`${P}.noMatch`)}</span>
                )}
              </div>
            )}
          </div>
        </Field>
      </div>
    </Dialog>
  );
};

/** The person's spoken patterns: what is said, and what is typed for it. */
export const PatternsSection: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting } = useSettings();
  const patterns = getSetting("spoken_patterns") ?? [];
  const [examples, setExamples] = useState<SpokenPattern[]>([]);
  // null: closed; -1: a new pattern; otherwise the index being edited.
  // `opening` keys the dialog, which stays mounted when a saved new pattern
  // turns into an edit of it.
  const [shown, setShown] = useState<{
    index: number;
    key: string;
    opening: number;
  } | null>(null);
  const openings = useRef(0);
  const editing =
    shown && shown.index >= 0
      ? editPlace(patterns, shown.index, shown.key, (p) => nameKey(p.name))
      : (shown?.index ?? null);
  const setEditing = (index: number | null) =>
    setShown(
      index === null
        ? null
        : {
            index,
            key: nameKey(patterns[index]?.name ?? ""),
            opening: (openings.current += 1),
          },
    );
  const [startFrom, setStartFrom] = useState<SpokenPattern | null>(null);

  useEffect(() => {
    void commands.spokenPatternExamples().then(setExamples);
  }, []);

  const save = (next: SpokenPattern[]) =>
    updateSetting("spoken_patterns", next);
  const missingExamples = examples.filter(
    (ex) => !patterns.some((p) => nameKey(p.name) === nameKey(ex.name)),
  );
  const exampleOptions: DropdownOption[] = missingExamples.map((ex) => ({
    value: ex.name,
    label: ex.name,
  }));
  const addExample = (name: string) => {
    const ex = missingExamples.find((e) => e.name === name);
    if (ex) save([...patterns, { ...ex, enabled: true }]);
  };

  const open = editing !== null;
  // One just added is gone again when its write fails: saving adds it then.
  const isNew = open && !patterns[editing];
  const current =
    editing === -1 ? startFrom : open ? (patterns[editing] ?? null) : null;
  const takenNames = patterns
    .filter((_, i) => i !== editing)
    .map((p) => nameKey(p.name));

  return (
    <>
      <SettingsGroup title={t(`${P}.title`)}>
        {patterns.length === 0 && (
          <div
            data-row-size="1"
            className="row-1 flex items-center px-4 text-text2"
          >
            {t(`${P}.empty`)}
          </div>
        )}
        {patterns.map((pattern, index) => (
          <div
            key={nameKey(pattern.name)}
            data-row-size="2"
            className="row-2 flex items-center gap-3 px-4 hover:bg-hover"
          >
            <button
              type="button"
              className="flex min-w-0 flex-1 cursor-default flex-col items-start text-start focus-visible:outline-2 focus-visible:outline-accent"
              onClick={() => setEditing(index)}
            >
              <span dir="auto" className="max-w-full truncate">
                {pattern.name}
              </span>
              <span className="mt-0.5 flex min-w-0 max-w-full items-center gap-1 overflow-hidden text-xs text-text2">
                <Shape text={pattern.said} regex={pattern.is_regex ?? false} />
                <ArrowRight
                  className="size-4 shrink-0 text-muted rtl:rotate-180"
                  aria-hidden="true"
                />
                <Shape text={pattern.typed} regex={pattern.is_regex ?? false} />
              </span>
            </button>
            <Switch
              checked={pattern.enabled ?? true}
              ariaLabel={pattern.name}
              onChange={(enabled) =>
                save(
                  patterns.map((p, i) => (i === index ? { ...p, enabled } : p)),
                )
              }
            />
            <button
              type="button"
              aria-label={t(`${P}.edit`, { name: pattern.name })}
              className="grid size-6 cursor-default place-items-center rounded-[5px] text-muted hover:text-text"
              onClick={() => setEditing(index)}
            >
              <ChevronRight
                className="size-4 rtl:rotate-180"
                aria-hidden="true"
              />
            </button>
          </div>
        ))}
        <div data-row-size="1" className="row-1 flex items-center gap-2 px-4">
          <Button
            variant="secondary"
            onClick={() => {
              setStartFrom(null);
              setEditing(-1);
            }}
          >
            {t(`${P}.add`)}
          </Button>
          {exampleOptions.length > 0 && (
            <Dropdown
              options={exampleOptions}
              selectedValue={null}
              triggerLabel={t(`${P}.addExample`)}
              onSelect={addExample}
            />
          )}
        </div>
      </SettingsGroup>
      <p className={noteClass}>{t(`${P}.note`)}</p>
      <PatternDialog
        key={shown?.opening ?? "closed"}
        open={open}
        initial={current}
        isNew={isNew}
        takenNames={takenNames}
        onClose={() => setEditing(null)}
        onDelete={() => {
          if (editing !== null && !isNew)
            save(patterns.filter((_, i) => i !== editing));
          setEditing(null);
        }}
        onSave={async (pattern) => {
          const at = {
            index: isNew ? patterns.length : (editing ?? 0),
            key: nameKey(pattern.name),
            opening: openings.current,
          };
          const saved = await save(
            isNew
              ? [...patterns, pattern]
              : patterns.map((p, i) => (i === editing ? pattern : p)),
          );
          // Typed on while it saved: the next Save updates this pattern.
          if (saved)
            setShown((now) => (now?.opening === at.opening ? at : now));
          return saved;
        }}
      />
    </>
  );
};
