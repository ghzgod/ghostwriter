import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FC,
} from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { commands } from "@/bindings";
import {
  TrayPanel,
  type TrayPanelMenuItem,
  type TrayPanelStatus,
} from "@/components/onboarding/TrayPanel";
import { useOsType } from "@/hooks/useOsType";
import { useSettings } from "@/hooks/useSettings";
import { noticeTitleText } from "@/lib/notices";
import { useModelStore } from "@/stores/modelStore";
import { useNoticeStore } from "@/stores/noticeStore";

/** What the backend says the app is doing; "processing" is Ghost Edit running. */
type Activity = "idle" | "recording" | "transcribing" | "processing";

const isActivity = (value: unknown): value is Activity =>
  value === "idle" ||
  value === "recording" ||
  value === "transcribing" ||
  value === "processing";

/** Rows the arrow keys walk, in reading order. */
const ROW_SELECTOR = ".tp-row:is(button), .tp-row input";

const TrayPopover: FC = () => {
  const { t } = useTranslation();
  const os = useOsType();
  const { settings, updateSetting, refreshSettings } = useSettings();
  const models = useModelStore((s) => s.models);
  const loadModels = useModelStore((s) => s.loadModels);
  const notices = useNoticeStore((s) => s.notices);
  const initializeNotices = useNoticeStore((s) => s.initialize);
  // A change made here that failed is only known to this window.
  const failed = useNoticeStore((s) => s.local[0]);
  const clearFailed = useNoticeStore((s) => s.hide);
  const [activity, setActivity] = useState<Activity>("idle");
  const stageRef = useRef<HTMLDivElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);

  // Backend state: the tray's own state, plus Ghost Edit from the overlay's.
  useEffect(() => {
    let cancelled = false;
    const unlisteners: Array<() => void> = [];
    const track = (unlisten: () => void) => {
      if (cancelled) unlisten();
      else unlisteners.push(unlisten);
    };
    void (async () => {
      track(
        await listen<string>("tray-status", (event) => {
          if (isActivity(event.payload)) setActivity(event.payload);
        }),
      );
      track(
        await listen<string>("show-overlay", (event) => {
          if (event.payload === "processing") setActivity("processing");
        }),
      );
      // Opened: show what changed while it was hidden.
      track(
        await listen<string>("tray-popover-shown", (event) => {
          if (isActivity(event.payload)) setActivity(event.payload);
          clearFailed();
          void refreshSettings();
          void loadModels();
        }),
      );
    })();
    return () => {
      cancelled = true;
      unlisteners.forEach((unlisten) => unlisten());
    };
  }, [refreshSettings, loadModels, clearFailed]);

  useEffect(() => {
    void loadModels();
    void initializeNotices();
  }, [loadModels, initializeNotices]);

  // Escape closes; arrows walk the rows (the first press from nowhere lands on
  // an end), so the ring only appears once the keyboard is in use.
  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        ev.preventDefault();
        void commands.hideTrayPopover();
        return;
      }
      const forward = ev.key === "ArrowDown";
      if (
        !forward &&
        ev.key !== "ArrowUp" &&
        ev.key !== "Home" &&
        ev.key !== "End"
      )
        return;
      const rows = Array.from(
        panelRef.current?.querySelectorAll<HTMLElement>(ROW_SELECTOR) ?? [],
      );
      if (rows.length === 0) return;
      ev.preventDefault();
      const at = rows.indexOf(document.activeElement as HTMLElement);
      let next: number;
      if (ev.key === "Home") next = 0;
      else if (ev.key === "End") next = rows.length - 1;
      else if (at < 0) next = forward ? 0 : rows.length - 1;
      else next = (at + (forward ? 1 : -1) + rows.length) % rows.length;
      rows[next]?.focus();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  // The window is as tall as its content, shadow room included. There is no
  // content to measure until the settings are read.
  const ready = settings !== null;
  useEffect(() => {
    const stage = stageRef.current;
    if (!stage) return;
    const report = () =>
      void commands.setTrayPopoverHeight(stage.getBoundingClientRect().height);
    report();
    const observer = new ResizeObserver(report);
    observer.observe(stage);
    return () => observer.disconnect();
  }, [ready]);

  const selectedModel = settings?.selected_model ?? "";
  const modelName = useMemo(
    () => models.find((m) => m.id === selectedModel)?.name ?? "",
    [models, selectedModel],
  );

  const notice = notices[0];
  const status = useMemo((): TrayPanelStatus => {
    if (activity === "recording")
      return { label: t("overlay.listening"), tone: "busy" };
    if (activity === "transcribing")
      return { label: t("overlay.transcribing"), tone: "busy" };
    if (activity === "processing")
      return { label: t("overlay.processing"), tone: "busy" };
    if (failed)
      return {
        label: failed.title,
        tone: failed.level === "warning" ? "warning" : "error",
      };
    if (notice)
      return {
        label: noticeTitleText(t, notice.code, notice.detail),
        tone: notice.level === "error" ? "error" : "warning",
      };
    return { label: t("onboarding.done.panel.ready"), tone: "ready" };
  }, [activity, failed, notice, t]);

  const setAtLogin = useCallback(
    (on: boolean) => {
      clearFailed();
      void updateSetting("autostart_enabled", on);
    },
    [updateSetting, clearFailed],
  );

  const menu = useMemo(
    (): TrayPanelMenuItem[] => [
      {
        id: "copy",
        label: t("tray.copyLastTranscript"),
        onSelect: () => void commands.popoverCopyLast(),
      },
      {
        id: "settings",
        label: t("tray.settings"),
        onSelect: () => void commands.popoverOpenMain(null),
      },
      {
        id: "quit",
        label: t("tray.quit"),
        onSelect: () => void commands.popoverQuit(),
      },
    ],
    [t],
  );

  if (!settings) return null;

  return (
    <div ref={stageRef} className="pop-stage">
      <TrayPanel
        live
        panelRef={panelRef}
        os={os}
        status={status}
        menu={menu}
        atLogin={settings.autostart_enabled ?? false}
        onAtLogin={(on) => void setAtLogin(on)}
        modelName={modelName}
        languages={settings.spoken_languages ?? []}
        shortcut={settings.bindings?.transcribe?.current_binding ?? ""}
        onChangeLanguages={() => void commands.popoverOpenMain("general")}
        onChangeModel={() => void commands.popoverOpenMain("models")}
        onOpenShortcut={() => void commands.popoverOpenMain("general")}
      />
    </div>
  );
};

export default TrayPopover;
