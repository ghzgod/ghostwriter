import React from "react";
import { useTranslation } from "react-i18next";
import {
  AudioWaveform,
  BookA,
  Bug,
  CircleArrowDown,
  FileAudio,
  FlaskConical,
  History,
  Info,
  Keyboard,
  Mic,
  Palette,
  Settings,
  SpellCheck,
} from "lucide-react";
import { GhostIcon } from "./icons/GhostIcon";
import ModelSelector from "./model-selector";
import { useSettings } from "../hooks/useSettings";
import { useUpdateStore } from "../stores/updateStore";
import {
  GeneralSettings,
  RecordingSettings,
  TypingSettings,
  AppearanceSettings,
  BetaSettings,
  HistorySettings,
  FilesSettings,
  DictionarySettings,
  AboutSettings,
  PostProcessingSettings,
  ModelsSettings,
  SplashPage,
} from "./settings";

export type SidebarSection = keyof typeof SECTIONS_CONFIG;

interface IconProps {
  width?: number | string;
  height?: number | string;
  size?: number | string;
  className?: string;
  [key: string]: any;
}

interface SectionConfig {
  labelKey: string;
  icon: React.ComponentType<IconProps>;
  /** `null` when App renders the section itself (Debug, with its handlers). */
  component: React.ComponentType | null;
  enabled: (settings: any) => boolean;
  /** Reachable, but not listed as a row (Home, opened from the brand). */
  hidden?: boolean;
  /** Rows of one group sit together; a hairline separates the groups. */
  group?: "tools" | "settings" | "system";
}

export const SECTIONS_CONFIG = {
  home: {
    labelKey: "sidebar.home",
    icon: GhostIcon,
    component: SplashPage,
    enabled: () => true,
    hidden: true,
  },
  history: {
    labelKey: "sidebar.history",
    icon: History,
    component: HistorySettings,
    enabled: () => true,
    group: "tools",
  },
  files: {
    labelKey: "sidebar.files",
    icon: FileAudio,
    component: FilesSettings,
    enabled: () => true,
    group: "tools",
  },
  general: {
    labelKey: "sidebar.general",
    icon: Settings,
    component: GeneralSettings,
    enabled: () => true,
    group: "settings",
  },
  recording: {
    labelKey: "sidebar.recording",
    icon: Mic,
    component: RecordingSettings,
    enabled: () => true,
    group: "settings",
  },
  models: {
    labelKey: "sidebar.models",
    icon: AudioWaveform,
    component: ModelsSettings,
    enabled: () => true,
    group: "settings",
  },
  dictionary: {
    labelKey: "sidebar.dictionary",
    icon: BookA,
    component: DictionarySettings,
    enabled: () => true,
    group: "settings",
  },
  postprocessing: {
    labelKey: "sidebar.postProcessing",
    icon: SpellCheck,
    component: PostProcessingSettings,
    // Always listed, so turning proofreading off never removes the page it is on.
    enabled: () => true,
    group: "settings",
  },
  typing: {
    labelKey: "sidebar.typing",
    icon: Keyboard,
    component: TypingSettings,
    enabled: () => true,
    group: "settings",
  },
  appearance: {
    labelKey: "sidebar.appearance",
    icon: Palette,
    component: AppearanceSettings,
    enabled: () => true,
    group: "settings",
  },
  beta: {
    labelKey: "sidebar.beta",
    icon: FlaskConical,
    component: BetaSettings,
    enabled: () => true,
    group: "settings",
  },
  debug: {
    labelKey: "sidebar.debug",
    icon: Bug,
    component: null,
    enabled: (settings) => settings?.debug_mode ?? false,
    group: "system",
  },
  about: {
    labelKey: "sidebar.about",
    icon: Info,
    component: AboutSettings,
    enabled: () => true,
    group: "system",
  },
} as const satisfies Record<string, SectionConfig>;

interface SidebarProps {
  activeSection: SidebarSection;
  onSectionChange: (section: SidebarSection) => void;
}

export const Sidebar: React.FC<SidebarProps> = ({
  activeSection,
  onSectionChange,
}) => {
  const { t } = useTranslation();
  const { settings } = useSettings();
  const updateAvailable = useUpdateStore((state) => state.updateAvailable);
  const isInstalling = useUpdateStore((state) => state.isInstalling);
  const showUpdateRow = updateAvailable || isInstalling;
  const updateLabel = t(
    isInstalling ? "sidebar.updating" : "sidebar.updateAvailable",
  );

  const availableSections = Object.entries(SECTIONS_CONFIG)
    .filter(
      ([, config]) =>
        !(config as SectionConfig).hidden && config.enabled(settings),
    )
    .map(([id, config]) => ({ id: id as SidebarSection, ...config }));

  return (
    <nav className="sidebar flex h-full w-[196px] shrink-0 flex-col gap-0.5 border-e border-sep bg-sidebar px-2 py-3">
      {/* Room for the macOS window controls; drags the window. */}
      <div data-tauri-drag-region className="titlebar-band" />
      <button
        type="button"
        aria-label={t("sidebar.home")}
        aria-current={activeSection === "home" ? "page" : undefined}
        className={`mb-2 flex h-7 w-full cursor-pointer items-center gap-2 rounded-[5px] px-2 text-start text-sm font-semibold transition-colors duration-150 focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent ${
          activeSection === "home"
            ? "bg-accent-fill text-on-accent"
            : "text-text hover:bg-hover"
        }`}
        onClick={() => onSectionChange("home")}
      >
        <GhostIcon width={20} height={20} />
        {/* eslint-disable-next-line i18next/no-literal-string */}
        <span>Ghostwriter</span>
      </button>
      {availableSections.map((section, index) => {
        const Icon = section.icon;
        const isActive = activeSection === section.id;
        // A hairline only between two listed groups, never at an end.
        const startsGroup =
          index > 0 &&
          (section as SectionConfig).group !==
            (availableSections[index - 1] as SectionConfig).group;

        return (
          <React.Fragment key={section.id}>
            {startsGroup && (
              <div
                role="separator"
                data-testid="sidebar-divider"
                className="mx-2 my-1.5 h-px flex-none bg-sep"
              />
            )}
            <button
              type="button"
              aria-current={isActive ? "page" : undefined}
              className={`flex h-7 w-full cursor-pointer items-center gap-2 rounded-[5px] px-2 text-start transition-colors duration-150 focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent ${
                isActive
                  ? "bg-accent-fill text-on-accent"
                  : "text-text hover:bg-hover"
              }`}
              onClick={() => onSectionChange(section.id)}
            >
              {/* Apple sidebar style: a bare glyph in the accent, white on the selected row. */}
              <span
                className={`grid size-5 flex-none place-items-center ${
                  isActive ? "text-on-accent" : "text-accent"
                }`}
              >
                <Icon size={16} strokeWidth={1.75} aria-hidden="true" />
              </span>
              <p className="truncate text-sm" title={t(section.labelKey)}>
                {t(section.labelKey)}
              </p>
            </button>
          </React.Fragment>
        );
      })}
      {/* The update row sits in the free space at the bottom, so showing it
          never pushes the sections above. */}
      <div className="mt-auto flex flex-col">
        {showUpdateRow && (
          <button
            type="button"
            aria-label={updateLabel}
            className="mb-2 flex h-7 w-full cursor-pointer items-center gap-2 rounded-[5px] px-2 text-start text-text transition-colors duration-150 hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent"
            onClick={() => onSectionChange("about")}
          >
            <span className="grid size-5 flex-none place-items-center text-accent">
              <CircleArrowDown
                size={16}
                strokeWidth={1.75}
                aria-hidden="true"
              />
            </span>
            <p className="truncate text-sm" title={updateLabel}>
              {updateLabel}
            </p>
            {!isInstalling && (
              <span
                aria-hidden="true"
                className="ms-auto box-border h-[18px] min-w-[18px] rounded-[9px] bg-rec px-[5px] text-center text-[11px] leading-[18px] font-semibold text-white tabular-nums"
              >
                1
              </span>
            )}
          </button>
        )}
        {/* Pinned to the bottom like a Mail sidebar footer. The same height
            as the window's footer (12px, a 16px line, the nav's 12px), so the
            two separator lines meet. */}
        <div
          data-sidebar-footer
          className="relative border-t border-sep px-2 pt-3"
        >
          <div className="text-xs text-text">
            <ModelSelector />
          </div>
        </div>
      </div>
    </nav>
  );
};
