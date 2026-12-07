import { useState, type FC, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { relaunch } from "@tauri-apps/plugin-process";
import { Keyboard, Mic } from "lucide-react";
import { DoneMark } from "../../shared/DoneMark";
import { Button } from "../../ui/Button";
import { Spinner } from "../../ui/Spinner";
import { TextLink } from "../../ui/TextLink";
import { OnboardingShell, ScreenHeader, ScreenMain } from "../OnboardingShell";
import { useOnboardingStore } from "../onboardingStore";
import type { Permissions as PermissionsState } from "../usePermissions";

type Status = PermissionsState["microphone"];

const ROW_GRID =
  "grid grid-cols-[46px_1fr_minmax(112px,auto)] items-center gap-[18px] py-[18px] [&+&]:border-t [&+&]:border-sep";

/** What sits in a row's right-hand column for each status. */
const StatusCell: FC<{
  status: Status;
  live: boolean;
  actionLabel: string;
  onAct: () => void;
}> = ({ status, live, actionLabel, onAct }) => {
  const { t } = useTranslation();
  if (status === "granted")
    return (
      <span className="inline-flex items-center justify-self-end gap-[6px] text-small font-semibold text-moss">
        <DoneMark />
        {t("onboarding.permissions.allowed")}
      </span>
    );
  if (status === "waiting")
    return (
      <span className="inline-flex items-center justify-self-end gap-[6px] text-small text-ink-3">
        <Spinner className="shrink-0" />
        {t("onboarding.permissions.waiting")}
      </span>
    );
  return (
    <Button
      variant="primary"
      size="md"
      className="justify-self-end"
      disabled={!live}
      onClick={onAct}
    >
      {actionLabel}
    </Button>
  );
};

interface RowProps {
  glyph: ReactNode;
  /** CSS colour of the icon's tile. */
  tile: string;
  name: string;
  reason: string;
  status: Status;
  /** Rows are allowed in order; only the one whose turn it is can be pressed. */
  live: boolean;
  actionLabel: string;
  /** While waiting, what to do in the OS, shown instead of the reason. */
  instruction?: string;
  onAct: () => void;
}

const PermissionRow: FC<RowProps> = ({
  glyph,
  tile,
  name,
  reason,
  status,
  live,
  actionLabel,
  instruction,
  onAct,
}) => {
  const showInstruction = status === "waiting" && !!instruction;
  return (
    <div className={ROW_GRID}>
      {/* A neutral tile: the "Allowed" label alone says it was granted. */}
      <span
        style={{ background: tile }}
        className="grid size-[46px] place-items-center rounded-[11px] text-white"
      >
        {glyph}
      </span>
      <div>
        <b className="block font-display text-row font-[650] leading-[1.3]">
          {name}
        </b>
        <p
          className={`mt-[2px] mb-0 text-small leading-[1.45] text-pretty ${
            showInstruction ? "text-text" : "text-ink-2"
          }`}
        >
          {showInstruction ? instruction : reason}
        </p>
      </div>
      <StatusCell
        status={status}
        live={live}
        actionLabel={actionLabel}
        onAct={onAct}
      />
    </div>
  );
};

interface PermissionsProps {
  permissions: PermissionsState;
  /** Inside the flow: its place and Back. A returning user's screen has neither. */
  progress?: { index: number; count: number };
  onBack?: () => void;
  onContinue: () => void;
}

const RELAUNCH_NOTE = "mt-[18px] mb-0 text-small text-ink-3";

/** Screen 2: the microphone, plus Accessibility on macOS, granted in order. */
export const Permissions: FC<PermissionsProps> = (props) => {
  const { permissions, progress, onBack, onContinue } = props;
  const { t } = useTranslation();
  const { welcomeBack, preview, set } = useOnboardingStore();
  const onMac = permissions.platform === "macos";
  // Windows, and a second ask on macOS, send the user to the OS settings,
  // where the row then spells out what to switch on.
  const [sentToSettings, setSentToSettings] = useState(false);
  const osText = (mac: string, win: string) =>
    t(`onboarding.permissions.${onMac ? mac : win}`);
  const switchOn = osText("turnOnMac", "turnOnWindows");
  const allow = t("onboarding.permissions.allow");

  const rows: (Omit<RowProps, "live"> & {
    id: "microphone" | "accessibility";
  })[] = [
    {
      id: "microphone",
      glyph: <Mic size={20} aria-hidden="true" />,
      tile: "var(--accent)",
      name: t("onboarding.permissions.microphone.name"),
      reason: t("onboarding.permissions.microphone.why"),
      status: permissions.microphone,
      actionLabel:
        permissions.microphoneAsked && onMac
          ? t("onboarding.permissions.openSettings")
          : allow,
      instruction: sentToSettings ? switchOn : undefined,
      onAct: () => {
        setSentToSettings(!onMac || permissions.microphoneAsked);
        void permissions.requestMicrophone();
      },
    },
    ...(onMac
      ? [
          {
            id: "accessibility" as const,
            glyph: <Keyboard size={20} aria-hidden="true" />,
            tile: "var(--accent)",
            name: t("onboarding.permissions.accessibility.name"),
            reason: t("onboarding.permissions.accessibility.why"),
            status: permissions.accessibility,
            actionLabel: allow,
            instruction: switchOn,
            onAct: permissions.requestAccessibility,
          },
        ]
      : []),
  ];
  const turn = rows.find((row) => row.status !== "granted")?.id;

  const relaunchApp = async () => {
    if (preview) return;
    set({ welcomeBack: true, step: "permissions" });
    await relaunch();
  };

  const proceed = () => {
    if (welcomeBack) set({ welcomeBack: false });
    onContinue();
  };

  const relaunchVisible = onMac && permissions.accessibility === "granted";

  return (
    <OnboardingShell
      progress={progress}
      onBack={onBack}
      hint={permissions.allGranted ? "" : osText("hintBoth", "hintMicrophone")}
      primary={
        <Button
          variant="primary"
          size="lg"
          disabled={!permissions.allGranted}
          onClick={proceed}
        >
          {t("onboarding.shell.continue")}
        </Button>
      }
    >
      <ScreenMain
        header={
          <ScreenHeader
            above={welcomeBack && <WelcomeBack />}
            title={osText("titleMac", "titleWindows")}
            sub={osText("subtitleMac", "subtitleWindows")}
          />
        }
      >
        <div className="flex w-full flex-col rounded-[10px] bg-group px-[22px] py-[4px] text-start shadow-[var(--group-shadow)]">
          {rows.map(({ id, ...row }) => (
            <PermissionRow key={id} live={turn === id} {...row} />
          ))}
        </div>
        <p
          className={`${RELAUNCH_NOTE} ${relaunchVisible ? "visible" : "invisible"}`}
        >
          <Trans
            i18nKey="onboarding.permissions.relaunch"
            components={{ relaunch: <TextLink onClick={relaunchApp} /> }}
          />
        </p>
      </ScreenMain>
    </OnboardingShell>
  );
};

function WelcomeBack() {
  const { t } = useTranslation();
  return (
    <div className="flex animate-rise items-center justify-center gap-[10px] text-small font-semibold text-moss">
      <DoneMark />
      {t("onboarding.permissions.welcomeBack")}
    </div>
  );
}
