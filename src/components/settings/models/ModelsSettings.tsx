import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  ChevronRight,
  KeyRound,
  LayoutList,
  Languages,
  Link2,
  MemoryStick,
  Plus,
  Search,
} from "lucide-react";
import { useModelStore } from "@/stores/modelStore";
import { useModelFilters } from "@/components/shared/modelTable/ModelTable";
import {
  CAPABILITIES,
  CAPABILITY_KEYS,
} from "@/components/shared/modelTable/capabilities";
import { Dropdown } from "@/components/ui/Dropdown";
import { Input } from "@/components/ui/Input";
import { SettingsGroup, SettingsPage } from "@/components/ui/SettingsGroup";
import { RestoreDefaults } from "@/components/ui/RestoreDefaults";
import { ModelUnloadTimeoutSetting } from "../ModelUnloadTimeout";
import { HfTokenField, useHfToken } from "@/components/shared/HfTokenField";
import { AddFromHuggingFace } from "@/components/shared/AddFromHuggingFace";
import { LanguageFlag } from "@/components/shared/LanguageFlag";
import { useLanguagePicker } from "@/components/shared/LanguagePicker";
import { useAnchoredMenu } from "@/components/ui/useAnchoredMenu";
import { LanguageMenu } from "../PreferredLanguages";
import { SettingContainer } from "@/components/ui/SettingContainer";
import {
  benchmarkFlagCode,
  benchmarkLabel,
} from "@/lib/constants/benchmarkRegions";
import { languageName } from "@/lib/constants/languages";
import { useSettings } from "@/hooks/useSettings";
import { suggestedLanguages } from "@/lib/utils/languageSuggestions";
import RetiredModelsNotice from "./RetiredModelsNotice";
import { ModelListRow } from "./ModelListRow";
import { ScoreHeads } from "./ScoreHeads";
import { useModelEntries, type Entry } from "./modelEntries";

/** Past this many models on disk, the rest fold under "Show N more". */
const YOURS_LIMIT = 5;
/** How many models "Recommended for you" lists. */
const PICKS_LIMIT = 3;

/** A section heading as the groups draw it, with the score column heads. */
const SectionHead: React.FC<{ title: string; note: string }> = ({
  title,
  note,
}) => (
  <div className="mb-2 flex h-5 items-start gap-2 ps-4 pe-4">
    <h2 className="min-w-0 flex-1 text-sm leading-5 font-semibold text-text">
      {title}
    </h2>
    <div className="self-center">
      <ScoreHeads note={note} />
    </div>
  </div>
);

/**
 * A row's leading glyph, in the same 20px column as a model row's in-use
 * check, so every row's text starts where the model names do.
 */
const Lead: React.FC<{ icon: React.ElementType }> = ({ icon: Icon }) => (
  <span className="grid size-5 flex-none place-items-center text-text2">
    <Icon className="size-4" strokeWidth={1.75} aria-hidden="true" />
  </span>
);

/** The "All N models" row: opens the full list. */
const AllModelsRow: React.FC<{
  total: number;
  onOpen: () => void;
  className?: string;
}> = ({ total, onOpen, className = "" }) => {
  const { t } = useTranslation();
  return (
    <button
      type="button"
      onClick={onOpen}
      data-row-size="2"
      className={`row-2 flex w-full cursor-pointer items-center gap-2 px-4 text-start transition-colors duration-150 hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:-outline-offset-2 focus-visible:outline-accent ${className}`}
    >
      <Lead icon={LayoutList} />
      <span className="min-w-0 flex-1">
        <span className="block truncate">
          {t("settings.models.allCount", { count: total })}
        </span>
        <span className="block truncate text-xs text-text2">
          {t("settings.models.allCaption")}
        </span>
      </span>
      <ChevronRight
        className="-me-[6px] size-4 flex-none text-text2 rtl:rotate-180"
        aria-hidden="true"
      />
    </button>
  );
};

/** "Add from Hugging Face…": opens the link dialog. */
const AddFromHfRow: React.FC<{ onOpen: () => void; className?: string }> = ({
  onOpen,
  className = "",
}) => {
  const { t } = useTranslation();
  return (
    <button
      type="button"
      onClick={onOpen}
      data-row-size="1"
      className={`row-1 flex w-full cursor-pointer items-center gap-2 px-4 text-start transition-colors duration-150 hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:-outline-offset-2 focus-visible:outline-accent ${className}`}
    >
      <Lead icon={Link2} />
      <span className="min-w-0 flex-1 truncate">{t("hfLink.addAction")}</span>
    </button>
  );
};

/** The Language menu option that opens the language search instead of choosing. */
const ADD_LANGUAGE = "__add__";

/** The Models page: what's on this computer, three picks, then everything. */
export const ModelsSettings: React.FC = () => {
  const { t, i18n } = useTranslation();
  const loading = useModelStore((s) => s.loading);
  const { getSetting, updateSetting } = useSettings();
  const spoken = getSetting("spoken_languages");
  const spokenList = spoken?.length ? spoken : suggestedLanguages();
  const [chosen, setChosen] = useState<string | null>(null);
  const scoreLang =
    chosen && spokenList.includes(chosen) ? chosen : spokenList[0];
  const picker = useLanguagePicker({
    languages: spoken ?? [],
    onChange: (next) => {
      updateSetting("spoken_languages", next);
      // A language added here becomes the one the scores show.
      const added = next.find((c) => !spokenList.includes(c));
      if (added) setChosen(added);
    },
    keepOne: true,
  });
  const [addOpen, setAddOpen] = useState(false);
  const [pinned, setPinned] = useState<string[]>([]);
  const scoreRef = useRef<HTMLDivElement>(null);
  const addMenuRef = useRef<HTMLDivElement>(null);
  const closeAdd = () => {
    setAddOpen(false);
    picker.setQuery("");
  };
  // Drawn outside the settings pane, so the pane never clips or scrolls it.
  useAnchoredMenu(addOpen, scoreRef, addMenuRef, closeAdd, "drop");
  useEffect(() => {
    if (addOpen) picker.inputRef.current?.focus({ preventScroll: true });
  }, [addOpen, picker.inputRef]);
  const { facts, lists } = useModelEntries(scoreLang);
  const { filters, setFilters, searching, matches } = useModelFilters();
  const [view, setView] = useState<"overview" | "all">("overview");
  const [more, setMore] = useState(false);
  const hf = useHfToken();
  const downloading = useModelStore((s) => s.downloadingModels);
  const verifying = useModelStore((s) => s.verifyingModels);
  const failed = useModelStore((s) => s.failedDownloads);
  const [hfOpen, setHfOpen] = useState(false);
  const loadModels = useModelStore((s) => s.loadModels);
  const downloadModel = useModelStore((s) => s.downloadModel);
  const addFromHf = async (id: string) => {
    await loadModels();
    void downloadModel(id);
  };
  const hfDialog = (
    <AddFromHuggingFace
      kind="speech"
      open={hfOpen}
      onOpenChange={setHfOpen}
      onAdded={(id) => void addFromHf(id)}
    />
  );

  if (loading) {
    return (
      <div className="mx-auto flex w-full max-w-3xl justify-center py-16">
        <div className="size-6 animate-spin rounded-full border-2 border-accent border-t-transparent" />
      </div>
    );
  }

  const row = (e: Entry) => (
    <ModelListRow key={e.id} entry={e} grading={facts} />
  );
  const keep = (xs: Entry[]) => xs.filter(matches);
  const total =
    lists.yours.length +
    lists.fits.length +
    lists.partial.length +
    lists.untested.length;

  // Names the region the test recordings come from ("English (US)"), since
  // that is what the scores measure, not every accent of the language.
  const scoreLabel = (code: string) => (
    <span className="flex items-center">
      <LanguageFlag code={benchmarkFlagCode(code)} />
      {benchmarkLabel(
        languageName(code.split(/[-_]/)[0], i18n.language),
        code,
        i18n.language,
      )}
    </span>
  );
  // The language the scores on this page come from. It is a menu even with
  // one language, so a language can be added from it.
  const scoreGroup = (
    <SettingsGroup title={t("settings.models.scoresTitle")}>
      <SettingContainer
        title={t("settings.models.scoreLanguage")}
        description={t("settings.models.scoresForDescription")}
        grouped
        control="free"
        lead={<Lead icon={Languages} />}
      >
        <div
          ref={scoreRef}
          onBlur={(e) => {
            const to = e.relatedTarget as Node | null;
            if (
              scoreRef.current?.contains(to) ||
              addMenuRef.current?.contains(to)
            )
              return;
            closeAdd();
          }}
          onKeyDown={(e) => {
            if (e.key !== "Escape" || !addOpen) return;
            e.preventDefault();
            e.stopPropagation();
            closeAdd();
            scoreRef.current?.querySelector("button")?.focus();
          }}
        >
          <Dropdown
            options={[
              ...spokenList.map((l) => ({ value: l, label: scoreLabel(l) })),
              {
                value: ADD_LANGUAGE,
                separatorBefore: true,
                label: (
                  <span className="flex items-center gap-2">
                    <Plus className="size-4 text-text2" aria-hidden="true" />
                    {t("settings.models.addScoreLanguage")}
                  </span>
                ),
              },
            ]}
            selectedValue={scoreLang}
            onSelect={(v) => {
              if (v !== ADD_LANGUAGE) return setChosen(v);
              setPinned(spokenList);
              setAddOpen(true);
            }}
            triggerLabel={scoreLabel(scoreLang)}
          />
          {addOpen && (
            <LanguageMenu
              picker={picker}
              pinned={pinned}
              highlightFirst={false}
              menuRef={addMenuRef}
            />
          )}
        </div>
      </SettingContainer>
    </SettingsGroup>
  );

  /* ---------------- all models ---------------- */
  if (view === "all") {
    const fits = keep(lists.fits);
    const partial = keep(lists.partial);
    const untested = keep(lists.untested);
    const none = !fits.length && !partial.length && !untested.length;
    return (
      <SettingsPage
        title={t("settings.models.allModels")}
        back={{
          label: t("settings.models.back"),
          onClick: () => setView("overview"),
        }}
      >
        {scoreGroup}
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative min-w-0 flex-1">
            <Search
              className="pointer-events-none absolute start-2 top-1/2 size-4 -translate-y-1/2 text-muted"
              aria-hidden="true"
            />
            <Input
              type="search"
              value={filters.query}
              onChange={(e) =>
                setFilters({ ...filters, query: e.target.value })
              }
              placeholder={t("modelTable.search")}
              aria-label={t("modelTable.search")}
              besideIcon
              className="w-full"
            />
          </div>
          <button
            type="button"
            onClick={() => setHfOpen(true)}
            aria-label={t("hfLink.addAction")}
            title={t("hfLink.addAction")}
            className="grid size-6 flex-none cursor-pointer place-items-center rounded-[5px] border border-edge bg-canvas text-text hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent"
          >
            <Link2 className="size-4" strokeWidth={1.75} aria-hidden="true" />
          </button>
          {CAPABILITY_KEYS.map((c) => {
            const { Icon } = CAPABILITIES[c];
            return (
              <button
                key={c}
                type="button"
                aria-pressed={filters[c]}
                onClick={() => setFilters({ ...filters, [c]: !filters[c] })}
                className={`inline-flex h-6 cursor-pointer items-center gap-1 rounded-[5px] border px-2 text-sm focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent ${filters[c] ? "border-accent-fill bg-accent-fill text-on-accent" : "border-edge bg-canvas text-text hover:bg-hover"}`}
              >
                <Icon className="size-4" aria-hidden="true" />
                {t(`modelTable.tags.${c}`)}
              </button>
            );
          })}
        </div>
        {fits.length > 0 && (
          <SettingsGroup
            title={t("settings.models.sections.fits")}
            actions={<ScoreHeads note={t("settings.models.listNote")} />}
          >
            {fits.map(row)}
          </SettingsGroup>
        )}
        {partial.length > 0 && (
          <SettingsGroup
            title={t("modelTable.missingLanguage")}
            actions={<ScoreHeads note={t("settings.models.listNote")} />}
          >
            {partial.map(row)}
          </SettingsGroup>
        )}
        {untested.length > 0 && (
          <SettingsGroup
            title={t("settings.models.sections.untested")}
            description={t("settings.models.untestedNote")}
            actions={<ScoreHeads note={t("settings.models.listNote")} />}
          >
            {untested.map(row)}
          </SettingsGroup>
        )}
        {none && (
          <p className="text-center text-text2">
            {searching
              ? t("modelTable.noFilterMatch")
              : t("settings.models.emptyYours")}
          </p>
        )}
        {hfDialog}
      </SettingsPage>
    );
  }

  /* ---------------- overview ---------------- */
  const yours = more ? lists.yours : lists.yours.slice(0, YOURS_LIMIT);
  // A download in flight (or failed) stays where the user can see it.
  const inFlight = [...lists.fits, ...lists.partial, ...lists.untested].filter(
    (e) => downloading[e.id] || verifying[e.id] || failed[e.id] !== undefined,
  );
  // The picks by role, then the best fits, until there are three.
  const byRole = (["pick", "faster", "accurate"] as const)
    .map((r) => lists.fits.find((e) => facts.roleOf(e.model) === r))
    .filter((e): e is Entry => !!e);
  const picks: Entry[] = [];
  for (const e of [...inFlight, ...byRole, ...lists.fits]) {
    if (picks.length >= Math.max(PICKS_LIMIT, inFlight.length)) break;
    if (!picks.includes(e)) picks.push(e);
  }

  return (
    <SettingsPage title={t("settings.models.title")}>
      <RetiredModelsNotice />
      {scoreGroup}
      <section>
        <SectionHead
          title={t("settings.models.onThisComputer")}
          note={t("settings.models.listNote")}
        />
        <div className="rounded-[10px] bg-group shadow-[var(--group-shadow)]">
          <div className="inset-rows">
            {yours.length ? (
              yours.map(row)
            ) : (
              <p className="py-3 ps-11 pe-4 text-text2">
                {t("settings.models.emptyYours")}
              </p>
            )}
            {lists.yours.length > YOURS_LIMIT && (
              <button
                type="button"
                onClick={() => setMore((m) => !m)}
                className="flex h-8 w-full cursor-pointer items-center ps-11 pe-4 text-sm text-text2 hover:text-text focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent"
              >
                {more
                  ? t("settings.models.showFewer")
                  : t("settings.models.showMore", {
                      count: lists.yours.length - YOURS_LIMIT,
                    })}
              </button>
            )}
          </div>
        </div>
      </section>
      {picks.length > 0 && (
        <section>
          <SectionHead
            title={t("settings.models.recommended")}
            note={t("settings.models.listNote")}
          />
          <div className="rounded-[10px] bg-group shadow-[var(--group-shadow)]">
            <div className="inset-rows">
              {picks.map(row)}
              <AllModelsRow total={total} onOpen={() => setView("all")} />
              <AddFromHfRow
                onOpen={() => setHfOpen(true)}
                className="last:rounded-b-[10px]"
              />
            </div>
          </div>
        </section>
      )}
      {picks.length === 0 && (
        <SettingsGroup title={t("settings.models.allModels")}>
          <AllModelsRow
            total={total}
            onOpen={() => setView("all")}
            className="first:rounded-t-[10px]"
          />
          <AddFromHfRow
            onOpen={() => setHfOpen(true)}
            className="last:rounded-b-[10px]"
          />
        </SettingsGroup>
      )}
      <SettingsGroup title={t("settings.models.huggingFace")}>
        <HfTokenField hf={hf} variant="row" lead={<Lead icon={KeyRound} />} />
      </SettingsGroup>
      <SettingsGroup title={t("settings.models.memoryTitle")}>
        <ModelUnloadTimeoutSetting
          grouped={true}
          lead={<Lead icon={MemoryStick} />}
        />
      </SettingsGroup>
      <RestoreDefaults />
      {hfDialog}
    </SettingsPage>
  );
};
