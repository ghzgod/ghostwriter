import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useState,
  useRef,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { platform } from "@tauri-apps/plugin-os";
import {
  checkAccessibilityPermission,
  checkMicrophonePermission,
} from "tauri-plugin-macos-permissions-api";
import "./App.css";
import SecureInputWarning from "./components/SecureInputWarning";
import Footer from "./components/footer";
import { OnboardingFlow } from "./components/onboarding/OnboardingFlow";
import ModelMigration from "./components/onboarding/ModelMigration";
import {
  ReplaceModel,
  ReturningPermissions,
} from "./components/onboarding/StandaloneScreens";
import {
  clearOnboardingProgress,
  type OnboardingStep as OnboardingPreviewStep,
} from "./components/onboarding/onboardingStore";
import {
  DebugSettings,
  GeneralSettings,
  ModelsSettings,
  HistorySettings,
} from "./components/settings";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { FileDropOverlay } from "./components/FileDropOverlay";
import { ToolbarSlotContext } from "./components/ui/SettingsGroup";
import { Sidebar, SidebarSection, SECTIONS_CONFIG } from "./components/Sidebar";
import { WhatsNewGate } from "./components/whats-new";
import { useSettings } from "./hooks/useSettings";
import { useAccentColors } from "./hooks/useAccentColors";
import { useAppIcon } from "./hooks/useAppIcon";
import { useSettingsStore } from "./stores/settingsStore";
import {
  capped,
  preloadMicrophone,
  preloadPageData,
} from "./stores/pageDataStore";
import { commands } from "@/bindings";
import { noteOpenSection, takeReopenSection } from "@/lib/reopenAfterUpdate";
import { deleteRetiredModel } from "@/lib/models/retired";
import { NoticePanel } from "@/components/notices/NoticePanel";
import { getLanguageDirection, initializeRTL } from "@/lib/utils/rtl";

// flow is first-run onboarding; the rest are single screens for returning users.
type OnboardingStep =
  | "flow"
  | "permissions"
  | "migration"
  | "replaceModel"
  | "done";

const renderSettingsContent = (
  section: SidebarSection,
  onPreviewOnboarding: (step: OnboardingPreviewStep) => void,
  onRunOnboarding: () => void,
  onRunModelMigration: () => void,
  onSectionChange: (section: SidebarSection) => void,
) => {
  if (section === "models") {
    return <ModelsSettings />;
  }
  if (section === "general") {
    return <GeneralSettings onOpenModels={() => onSectionChange("models")} />;
  }
  if (section === "history") {
    return (
      <HistorySettings onOpenDictionary={() => onSectionChange("dictionary")} />
    );
  }
  if (section === "debug") {
    return (
      <DebugSettings
        onPreviewOnboarding={onPreviewOnboarding}
        onRunOnboarding={onRunOnboarding}
        onRunModelMigration={onRunModelMigration}
      />
    );
  }

  const ActiveComponent =
    SECTIONS_CONFIG[section]?.component || SECTIONS_CONFIG.general.component;
  return <ActiveComponent />;
};

// Read once per launch, outside React so a double render can't lose it.
const reopenSection = takeReopenSection();

function App() {
  const { t, i18n } = useTranslation();
  const [onboardingStep, setOnboardingStep] = useState<OnboardingStep | null>(
    null,
  );
  const [onboardingPreview, setOnboardingPreview] =
    useState<OnboardingPreviewStep | null>(null);
  // Set when a returning user's selected model is a retired (ONNX) model that
  // is still on disk: they must update it before the app can transcribe.
  const [migrationModelId, setMigrationModelId] = useState<string | null>(null);
  const [currentSection, setCurrentSection] = useState<SidebarSection>(() =>
    reopenSection && reopenSection in SECTIONS_CONFIG
      ? (reopenSection as SidebarSection)
      : "general",
  );
  useEffect(() => noteOpenSection(currentSection), [currentSection]);
  // An update relaunched the app while its window was open: open it again.
  useEffect(() => {
    if (reopenSection) void commands.showMainWindowCommand();
  }, []);
  const showHistory = useCallback(() => setCurrentSection("history"), []);
  const showFiles = useCallback(() => setCurrentSection("files"), []);
  const { settings, updateSetting } = useSettings();
  useAccentColors();
  useAppIcon(settings?.app_icon_color);
  const direction = getLanguageDirection(i18n.language);
  const refreshAudioDevices = useSettingsStore(
    (state) => state.refreshAudioDevices,
  );
  const refreshOutputDevices = useSettingsStore(
    (state) => state.refreshOutputDevices,
  );
  const hasCompletedPostOnboardingInit = useRef(false);
  const settingsScrollRef = useRef<HTMLDivElement>(null);
  // macOS: the page title and its aside live in a toolbar band above the
  // scrolling content, with a hairline under it once the page has scrolled.
  const isMac = platform() === "macos";
  const [toolbarSlot, setToolbarSlot] = useState<HTMLElement | null>(null);
  const [scrolled, setScrolled] = useState(false);
  // The scroller's classic scrollbar takes width the band and footer don't
  // have; publish it so all three center the same column (.content-gutter).
  const contentColumnRef = useRef<HTMLDivElement>(null);
  // Reset the scroll position whenever the active section changes.
  useLayoutEffect(() => {
    settingsScrollRef.current?.scrollTo({ top: 0 });
  }, [currentSection]);

  useLayoutEffect(() => {
    const scroller = settingsScrollRef.current;
    const column = contentColumnRef.current;
    if (!scroller || !column) return;
    const measure = () =>
      column.style.setProperty(
        "--scrollbar-w",
        `${scroller.offsetWidth - scroller.clientWidth}px`,
      );
    measure();
    // The scroller's own box never changes when a bar appears; its content does.
    const observer = new ResizeObserver(measure);
    observer.observe(scroller);
    if (scroller.firstElementChild)
      observer.observe(scroller.firstElementChild);
    return () => observer.disconnect();
  }, [currentSection, onboardingStep, onboardingPreview]);

  useEffect(() => {
    checkOnboardingStatus();
  }, []);

  // Initialize RTL direction when language changes
  useEffect(() => {
    initializeRTL(i18n.language);
  }, [i18n.language]);

  // Without these nothing types and no shortcut works, so a failure is tried
  // again when the window is next in front.
  const startKeyboard = async (): Promise<void> => {
    try {
      const started = await Promise.all([
        commands.initializeEnigo(),
        commands.initializeShortcuts(),
      ]);
      const failed = started.find((result) => result.status === "error");
      if (!failed) return;
      console.warn("Failed to initialize:", failed);
    } catch (e) {
      console.warn("Failed to initialize:", e);
    }
    window.addEventListener("focus", () => void startKeyboard(), {
      once: true,
    });
  };

  // Initialize Enigo, shortcuts, and refresh audio devices when main app loads
  useEffect(() => {
    if (onboardingStep === "done" && !hasCompletedPostOnboardingInit.current) {
      hasCompletedPostOnboardingInit.current = true;
      void startKeyboard();
      refreshAudioDevices();
      refreshOutputDevices();
      void preloadMicrophone();
    }
  }, [onboardingStep, refreshAudioDevices, refreshOutputDevices]);

  // Handle keyboard shortcuts for debug mode toggle
  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      // Check for Ctrl+Shift+D (Windows/Linux) or Cmd+Shift+D (macOS)
      const isDebugShortcut =
        event.shiftKey &&
        event.key.toLowerCase() === "d" &&
        (event.ctrlKey || event.metaKey);

      if (isDebugShortcut) {
        event.preventDefault();
        const currentDebugMode = settings?.debug_mode ?? false;
        updateSetting("debug_mode", !currentDebugMode);
      }
    };

    // Add event listener when component mounts
    document.addEventListener("keydown", handleKeyDown);

    // Cleanup event listener when component unmounts
    return () => {
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [settings?.debug_mode, updateSetting]);

  // The menu bar popover opens a page by name.
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void listen<string>("navigate-section", (event) => {
      if (event.payload in SECTIONS_CONFIG)
        setCurrentSection(event.payload as SidebarSection);
    }).then((off) => {
      if (cancelled) off();
      else unlisten = off;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const revealMainWindowForPermissions = async () => {
    try {
      await commands.showMainWindowCommand();
    } catch (e) {
      console.warn("Failed to show main window for permission onboarding:", e);
    }
  };

  const getMigrationModelId = async (
    selectedModel: string,
  ): Promise<string | null> => {
    const retired = await commands.getRetiredModels();
    return retired.some((m) => m.id === selectedModel) ? selectedModel : null;
  };

  // Returning users land in the app unless their model needs updating. The
  // window may start hidden, so bring it forward for the update screen.
  const finishReturningUser = async (retiredModelId: string | null) => {
    if (retiredModelId) {
      await revealMainWindowForPermissions();
      setOnboardingStep("migration");
    } else {
      setOnboardingStep("done");
    }
  };

  const checkOnboardingStatus = async () => {
    // Rows that depend on these are drawn from the first frame of their page.
    const pageData = preloadPageData();
    try {
      const settingsResult = await commands.getAppSettings();
      const hasCompletedOnboarding =
        settingsResult.status === "ok" &&
        settingsResult.data.onboarding_completed === true;
      const currentPlatform = platform();

      if (hasCompletedOnboarding) {
        // Returning user - check if they need to grant permissions first
        const retiredModelId = await getMigrationModelId(
          settingsResult.data.selected_model ?? "",
        );
        setMigrationModelId(retiredModelId);

        if (currentPlatform === "macos") {
          try {
            const [hasAccessibility, hasMicrophone] = await Promise.all([
              checkAccessibilityPermission(),
              checkMicrophonePermission(),
            ]);
            if (!hasAccessibility || !hasMicrophone) {
              await revealMainWindowForPermissions();
              setOnboardingStep("permissions");
              return;
            }
          } catch (e) {
            console.warn("Failed to check macOS permissions:", e);
            // If we can't check, proceed to main app and let them fix it there
          }
        }

        if (currentPlatform === "windows") {
          try {
            const microphoneStatus =
              await commands.getWindowsMicrophonePermissionStatus();
            if (
              microphoneStatus.supported &&
              microphoneStatus.overall_access === "denied"
            ) {
              await revealMainWindowForPermissions();
              setOnboardingStep("permissions");
              return;
            }
          } catch (e) {
            console.warn("Failed to check Windows microphone permissions:", e);
            // If we can't check, proceed to main app and let them fix it there
          }
        }

        // Permissions are settled here, so asking the microphone is safe.
        await capped(Promise.all([pageData, preloadMicrophone()]));
        await finishReturningUser(retiredModelId);
      } else {
        // New user - start full onboarding
        setOnboardingStep("flow");
      }
    } catch (error) {
      console.error("Failed to check onboarding status:", error);
      setOnboardingStep("flow");
    }
  };

  // Debug: the real onboarding from Welcome, for testing it end to end.
  const runOnboarding = () => {
    clearOnboardingProgress();
    setOnboardingStep("flow");
  };

  // Debug: the real model migration screen. It leads with the selected model
  // if that's retired, otherwise with the first retired model on disk.
  const runModelMigration = async () => {
    const retired = await commands.getRetiredModels();
    if (retired.length === 0) {
      console.info("Model migration: no old-format models on disk");
      return;
    }
    const selected = settings?.selected_model;
    setMigrationModelId(
      retired.find((m) => m.id === selected)?.id ?? retired[0].id,
    );
    setOnboardingStep("migration");
  };

  const handleModelSelected = async () => {
    // Reached when the user picks a different model instead of updating.
    for (const model of await commands.getRetiredModels()) {
      await deleteRetiredModel(model.id);
    }
    setOnboardingStep("done");
  };

  // Still checking onboarding status
  if (onboardingStep === null) {
    return null;
  }

  // Select the content for the current step. NoticePanel is rendered once,
  // beside this node, so errors surface on every step, including onboarding.
  let content: ReactNode;
  if (onboardingPreview) {
    // Previews render in the same top-level slot as real onboarding, inert:
    // no prompts, downloads or setting writes.
    content = (
      <>
        <OnboardingFlow
          preview
          previewStep={onboardingPreview}
          onComplete={() => setOnboardingPreview(null)}
        />
        <button
          type="button"
          onClick={() => setOnboardingPreview(null)}
          className="fixed top-4 end-4 z-50 rounded-[5px] border border-edge bg-group px-3 h-6 text-sm text-text shadow-[0_8px_24px_rgba(0,0,0,0.28)] hover:bg-hover cursor-pointer"
        >
          {t("settings.debug.onboardingPreview.exitButton")}
        </button>
      </>
    );
  } else if (onboardingStep === "flow") {
    content = <OnboardingFlow onComplete={() => setOnboardingStep("done")} />;
  } else if (onboardingStep === "permissions") {
    content = (
      <ReturningPermissions
        onComplete={() => finishReturningUser(migrationModelId)}
      />
    );
  } else if (onboardingStep === "migration" && migrationModelId) {
    content = (
      <ModelMigration
        inUseModelId={migrationModelId}
        onComplete={() => setOnboardingStep("done")}
        onChooseAnother={() => setOnboardingStep("replaceModel")}
      />
    );
  } else if (onboardingStep === "replaceModel") {
    content = (
      <ReplaceModel
        onBack={() => setOnboardingStep("migration")}
        onComplete={handleModelSelected}
      />
    );
  } else {
    content = (
      <div
        dir={direction}
        className="h-screen flex flex-col select-none cursor-default bg-canvas"
      >
        <ErrorBoundary context="What's New">
          <WhatsNewGate />
        </ErrorBoundary>
        {/* Main content area that takes remaining space */}
        <div className="flex-1 flex overflow-hidden">
          <Sidebar
            activeSection={currentSection}
            onSectionChange={setCurrentSection}
          />
          {/* Scrollable content area */}
          <div
            ref={contentColumnRef}
            className="flex-1 flex flex-col overflow-hidden"
          >
            {isMac && (
              <div
                data-tauri-drag-region
                className={`content-gutter flex h-[52px] flex-none items-center border-b transition-colors ${
                  scrolled ? "border-sep" : "border-transparent"
                }`}
              >
                <div
                  ref={setToolbarSlot}
                  data-tauri-drag-region
                  className="settings-page flex h-full items-center justify-between"
                />
              </div>
            )}
            <div
              ref={settingsScrollRef}
              onScroll={(e) => setScrolled(e.currentTarget.scrollTop > 0)}
              // The gutter is kept when a short page needs no scrollbar, so
              // switching pages or tabs never slides the column sideways.
              className="flex-1 overflow-y-auto [scrollbar-gutter:stable]"
            >
              {/* On macOS the title sits in the toolbar band, so content starts just under it, as in System Settings. */}
              <div
                className={`flex min-h-full flex-col items-center gap-4 px-6 pb-6 ${isMac ? "pt-2" : "pt-5"}`}
              >
                <SecureInputWarning />
                <ToolbarSlotContext.Provider value={toolbarSlot}>
                  {renderSettingsContent(
                    currentSection,
                    setOnboardingPreview,
                    runOnboarding,
                    runModelMigration,
                    setCurrentSection,
                  )}
                </ToolbarSlotContext.Provider>
              </div>
            </div>
            {/* Footer sits under the content column only, on the groups' edges */}
            <Footer onShowHistory={showHistory} />
          </div>
        </div>
        <FileDropOverlay
          onDropped={showFiles}
          quiet={currentSection === "files"}
        />
      </div>
    );
  }

  return (
    <>
      {content}
      <NoticePanel />
    </>
  );
}

export default App;
