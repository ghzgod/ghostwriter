import {
  useRef,
  type FC,
  type CSSProperties,
  type KeyboardEvent,
  type ReactNode,
  type Ref,
} from "react";
import { useTranslation } from "react-i18next";
import TrayIcon from "../icons/TrayIcon";
import { Switch } from "../ui/Switch";
import { CapturedKeys, Keycaps } from "../shared/Keycaps";
import { usePressAway } from "@/hooks/usePressAway";
import { languageList } from "@/lib/constants/languages";
import * as keyboard from "@/lib/utils/keyboard";
import "./screens/trayPanel.css";

const { spaceDoesNotClick } = keyboard;
type OSType = keyboard.OSType;

const RESTART_GUARD_MS = 800;
const LOGIN_LABEL_ID = "tp-login";
const RING =
  "focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent";

const ChevronMark = () => (
  <svg
    aria-hidden="true"
    className="tp-chevron"
    height="14"
    viewBox="0 0 16 16"
    width="14"
  >
    <path
      d="M6 3.5 10.5 8 6 12.5"
      fill="none"
      stroke="currentColor"
      strokeLinecap="round"
      strokeLinejoin="round"
      strokeWidth="1.6"
    />
  </svg>
);

interface LinkRowProps {
  label: string;
  value: string;
  spoken: string;
  onOpen: () => void;
  valueTitle?: string;
  className?: string;
}

/** A row that opens the screen where its value is changed. */
const LinkRow: FC<LinkRowProps> = ({
  label,
  value,
  spoken,
  onOpen,
  valueTitle,
  className = "",
}) => (
  <button
    type="button"
    className={`tp-row ${className} ${RING}`}
    aria-label={spoken}
    onClick={onOpen}
  >
    <span className="tp-pair">
      <span className="tp-label">{label}</span>
      <span className="tp-value" title={valueTitle}>
        {value}
      </span>
    </span>
    <ChevronMark />
  </button>
);

interface Capture {
  capturing: boolean;
  partial: string;
  start: () => void;
  cancel: () => void;
}

interface ShortcutRowProps {
  os: OSType;
  shortcut: string;
  keysDown: boolean;
  capture: Capture;
}

interface OpenShortcutRowProps {
  os: OSType;
  shortcut: string;
  onOpen: () => void;
}

/** The live panel's shortcut row: the keycaps, and a click opens where to change them. */
const OpenShortcutRow: FC<OpenShortcutRowProps> = ({
  os,
  shortcut,
  onOpen,
}) => {
  const { t } = useTranslation();
  return (
    <button
      type="button"
      className={`tp-row ${RING}`}
      aria-label={t("onboarding.try.changeKeys", {
        keys: keyboard.keycapLabel(shortcut, os),
      })}
      onClick={onOpen}
    >
      <span className="tp-label">{t("onboarding.done.panel.shortcut")}</span>
      <span className="tp-keybox">
        <Keycaps binding={shortcut} osType={os} size="line" />
      </span>
    </button>
  );
};

/** Shows the shortcut; a click records new keys. */
const ShortcutRow: FC<ShortcutRowProps> = ({
  os,
  shortcut,
  keysDown,
  capture,
}) => {
  const { t } = useTranslation();
  const { capturing } = capture;
  const rowRef = useRef<HTMLDivElement>(null);
  const boxRef = useRef<HTMLSpanElement>(null);
  // A click outside the keys box ends capture; that click must not restart it.
  const lastCancelled = useRef(Number.NEGATIVE_INFINITY);

  usePressAway(capturing, boxRef, (target) => {
    if (rowRef.current?.contains(target))
      lastCancelled.current = performance.now();
    capture.cancel();
  });

  const startUnlessJustCancelled = () => {
    const sinceCancel = performance.now() - lastCancelled.current;
    if (sinceCancel < RESTART_GUARD_MS || capturing) return;
    capture.start();
  };

  const spoken = capturing
    ? t("onboarding.demo.pressKeys")
    : t("onboarding.try.changeKeys", {
        keys: keyboard.keycapLabel(shortcut, os),
      });

  return (
    <div
      ref={rowRef}
      className="tp-keys"
      data-capturing={capturing || undefined}
    >
      <button
        type="button"
        className={`tp-row group/keycaps ${RING}`}
        aria-label={spoken}
        {...spaceDoesNotClick}
        onClick={startUnlessJustCancelled}
      >
        <span className="tp-label">{t("onboarding.done.panel.shortcut")}</span>
        <span ref={boxRef} className="tp-keybox">
          {capturing ? (
            <CapturedKeys
              partial={capture.partial}
              osType={os}
              size="line"
              slotLabel={t("settings.general.shortcut.pressKeys")}
            />
          ) : (
            <Keycaps
              binding={shortcut}
              osType={os}
              size="line"
              pressed={keysDown}
              lift
            />
          )}
        </span>
      </button>
    </div>
  );
};

/** A menu-style row under the separator (the live popover only). */
export interface TrayPanelMenuItem {
  id: string;
  label: string;
  onSelect: () => void;
}

/** What the live header says: how the app is doing right now. */
export interface TrayPanelStatus {
  label: string;
  tone: "ready" | "busy" | "warning" | "error";
}

interface TrayPanelProps {
  style?: CSSProperties;
  /** Distance from the panel's inline-end edge to where its tail meets the icon. */
  tailAt?: number;
  onChangeModel: () => void;
  onChangeLanguages: () => void;
  onAtLogin: (on: boolean) => void;
  atLogin: boolean;
  /** Onboarding's mock records new keys on a click; the live panel has none. */
  capture?: Capture;
  /** Live: a click on the shortcut row opens where the keys are changed. */
  onOpenShortcut?: () => void;
  keysDown?: boolean;
  shortcut: string;
  /** Shown in place of the ready badge until the model is on disk. */
  download?: ReactNode;
  /** The model is on disk and loaded. */
  ready?: boolean;
  /** Whether it is isn't known yet, for a moment. */
  checking?: boolean;
  modelName: string;
  languages: string[];
  os: OSType;
  /** The real popover: in flow instead of hanging off a drawn icon, with
   * `status` in the header and `menu` rows at the bottom. */
  live?: boolean;
  status?: TrayPanelStatus;
  menu?: TrayPanelMenuItem[];
  panelRef?: Ref<HTMLDivElement>;
}

/** Return on the switch toggles it, as it does on a button. */
const toggleOnReturn = (ev: KeyboardEvent<HTMLElement>, toggle: () => void) => {
  const target = ev.target as HTMLElement;
  if (ev.key === "Enter" && target instanceof HTMLInputElement) {
    ev.preventDefault();
    toggle();
  }
};

/**
 * The summary panel that hangs under the drawn tray icon on All set. A press
 * inside it never takes focus from the note, so the shortcut still types there.
 */
export const TrayPanel: FC<TrayPanelProps> = (props) => {
  const { t, i18n } = useTranslation();
  const { os, modelName, shortcut, capture, atLogin, live, status } = props;
  const ready = props.ready ?? true;
  // Decided once, so the rows stay put. A panel that opens without the line says
  // in its header what the model does.
  const line = useRef<boolean | null>(null);
  if (!props.checking) line.current ??= !ready;
  const hasLine = line.current ?? false;
  const spokenLanguages = languageList(props.languages, i18n.language);
  const panelText = (key: string) => t(`onboarding.done.panel.${key}`);

  return (
    <div
      ref={props.panelRef}
      className={live ? "tp tp-live" : "tp"}
      style={{
        ...props.style,
        ["--tp-tail" as string]: `${props.tailAt ?? 0}px`,
      }}
      // The mock never takes focus from the note; the live panel needs it.
      onMouseDown={live ? undefined : (ev) => ev.preventDefault()}
      onKeyDown={
        live
          ? (ev) => toggleOnReturn(ev, () => props.onAtLogin(!atLogin))
          : undefined
      }
    >
      <div className="tp-head">
        <TrayIcon state="idle" size={17} />
        <span className="tp-name">{panelText("name")}</span>
        {status && !hasLine ? (
          <span
            className="tp-ready"
            data-tone={status.tone}
            role="status"
            title={status.label}
          >
            <span className="tp-status-text">{status.label}</span>
          </span>
        ) : (
          ready && (
            <span className="tp-ready">
              <span className="tp-status-text">{panelText("ready")}</span>
            </span>
          )
        )}
      </div>
      {hasLine && <div className="tp-download">{props.download}</div>}
      <LinkRow
        label={panelText("languages")}
        value={spokenLanguages}
        spoken={t("onboarding.done.panel.changeLanguages", {
          languages: spokenLanguages,
        })}
        onOpen={props.onChangeLanguages}
      />
      <LinkRow
        className="tp-model"
        label={panelText("model")}
        value={modelName}
        valueTitle={modelName}
        spoken={t("onboarding.done.panel.changeModel", { model: modelName })}
        onOpen={props.onChangeModel}
      />
      {capture ? (
        <ShortcutRow
          os={os}
          shortcut={shortcut}
          keysDown={props.keysDown ?? false}
          capture={capture}
        />
      ) : (
        <OpenShortcutRow
          os={os}
          shortcut={shortcut}
          onOpen={props.onOpenShortcut ?? (() => undefined)}
        />
      )}
      <hr className="tp-rule" />
      <div className="tp-row is-switch">
        {/* Switch draws its own <label>; clicking the words toggles it too. */}
        <span
          id={LOGIN_LABEL_ID}
          className="tp-label"
          onClick={() => props.onAtLogin(!atLogin)}
        >
          {t("settings.advanced.autostart.label")}
        </span>
        <Switch
          checked={atLogin}
          onChange={props.onAtLogin}
          ariaLabelledBy={LOGIN_LABEL_ID}
        />
      </div>
      {props.menu && props.menu.length > 0 && (
        <>
          <hr className="tp-rule" />
          {props.menu.map((item) => (
            <button
              key={item.id}
              type="button"
              className={`tp-row tp-menu ${RING}`}
              onClick={item.onSelect}
            >
              <span className="tp-label">{item.label}</span>
            </button>
          ))}
        </>
      )}
    </div>
  );
};
