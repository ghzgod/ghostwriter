import React from "react";
import { useTranslation } from "react-i18next";

interface Progress {
  index: number;
  count: number;
}

const DASH_BASE =
  "h-[4px] rounded-[2px] transition-[width,background-color] duration-300 ease-glide";

const dashLook = (n: number, current: number) => {
  if (n === current) return "w-[28px] bg-background-ui";
  return n < current ? "w-[14px] bg-ink-3" : "w-[14px] bg-line";
};

const ProgressDashes: React.FC<{ progress: Progress }> = ({ progress }) => {
  const { t } = useTranslation();
  const label = t("onboarding.shell.progress", {
    step: progress.index + 1,
    count: progress.count,
  });
  return (
    <div role="img" aria-label={label} className="flex gap-[6px]">
      {Array.from({ length: progress.count }, (_, n) => (
        <i key={n} className={`${DASH_BASE} ${dashLook(n, progress.index)}`} />
      ))}
    </div>
  );
};

const BackButton: React.FC<{ onClick: () => void }> = ({ onClick }) => {
  const { t } = useTranslation();
  return (
    <button
      type="button"
      onClick={onClick}
      className="-ms-[12px] flex-none cursor-pointer whitespace-nowrap rounded-lg border border-transparent px-[12px] py-[7.5px] text-body font-medium text-ink-2 transition-colors hover:bg-wash hover:text-text focus:outline-hidden focus-visible:ring-1 focus-visible:ring-logo-primary"
    >
      {t("onboarding.shell.back")}
    </button>
  );
};

interface ShellProps {
  primary?: React.ReactNode;
  hint?: React.ReactNode;
  /** A warning reads as one, not as a quiet hint. */
  hintTone?: "quiet" | "warning";
  /** Replaces Back in the footer's left slot. */
  left?: React.ReactNode;
  onBack?: () => void;
  children: React.ReactNode;
  /** Top right (Welcome's language menu). */
  pill?: React.ReactNode;
  /** Where this screen sits in the flow; a standalone screen shows no dashes. */
  progress?: Progress;
}

const TONE: Record<NonNullable<ShellProps["hintTone"]>, string> = {
  quiet: "text-ink-3",
  warning: "text-warning",
};

// Disabled buttons go neutral, so the one accent button is the next step.
const NEUTRAL_DISABLED =
  "[&_button:disabled]:border-line [&_button:disabled]:bg-wash [&_button:disabled]:text-ink-3 [&_button:disabled]:opacity-100";

const FRAME = `relative grid size-full grid-cols-[minmax(0,1fr)] grid-rows-[var(--onboard-top,48px)_1fr_76px] font-ui text-body leading-[1.6] text-text antialiased ${NEUTRAL_DISABLED}`;

/** Frame shared by every onboarding screen: top row, content, footer row. */
export const OnboardingShell: React.FC<ShellProps> = ({
  progress,
  pill,
  children,
  left,
  onBack,
  hint,
  hintTone = "quiet",
  primary,
}) => {
  const leftSlot =
    left ?? (onBack ? <BackButton onClick={onBack} /> : <span />);
  return (
    <div
      data-onboarding=""
      className="h-screen w-full flex overflow-hidden bg-background select-none cursor-default"
    >
      <div className={FRAME}>
        {/* On macOS the window controls sit at this row's left end, which is
            why the dashes start at 84px: the one thing off the gutter. */}
        <div
          data-tauri-drag-region
          className="onboard-top relative flex items-center justify-between ps-gutter pe-gutter"
        >
          {progress ? <ProgressDashes progress={progress} /> : <span />}
          {pill}
        </div>
        <div className="min-h-0">{children}</div>
        <div className="flex items-center justify-between gap-[16px] px-gutter pb-[4px]">
          {leftSlot}
          <div className={`ms-auto min-w-0 text-small ${TONE[hintTone]}`}>
            {hint}
          </div>
          {/* A long hint wraps; the button never gets narrower than its label. */}
          {primary && <div className="flex-none">{primary}</div>}
        </div>
      </div>
    </div>
  );
};

const CROSS_ALIGN = {
  center: "items-center",
  stretch: "items-stretch",
} as const;

/** The space between a screen's header and its content. */
const SPACER = {
  center: "min-h-lead max-h-lead-max flex-[1_1_0]",
  top: "h-lead flex-none",
} as const;

interface MainProps extends React.HTMLAttributes<HTMLDivElement> {
  align?: keyof typeof CROSS_ALIGN;
  /** Normally a ScreenHeader. */
  header?: React.ReactNode;
  /** "center" centers it all; "top" pins the header and lets content fill. */
  layout?: keyof typeof SPACER;
}

export const ScreenMain = React.forwardRef<HTMLDivElement, MainProps>(
  (
    {
      children,
      align = "center",
      header,
      layout = "center",
      className = "",
      ...rest
    },
    ref,
  ) => {
    const centered = layout === "center" ? "justify-center-safe" : "";
    const fills = layout === "top" ? "flex-1" : "";
    return (
      <div
        ref={ref}
        {...rest}
        className={`flex h-full min-h-0 min-w-0 flex-col ${centered} text-center px-gutter ${className}`}
      >
        {header}
        {header && <div aria-hidden="true" className={SPACER[layout]} />}
        <div
          className={`flex min-h-0 w-full flex-col ${fills} ${CROSS_ALIGN[align]}`}
        >
          {children}
        </div>
      </div>
    );
  },
);
ScreenMain.displayName = "ScreenMain";

interface TextProps {
  children: React.ReactNode;
  className?: string;
}

export const ScreenTitle: React.FC<TextProps> = ({
  children,
  className = "",
}) => (
  <h1
    className={`m-0 font-display leading-[1.15] tracking-[-0.015em] text-balance text-title font-[650] ${className}`}
  >
    {children}
  </h1>
);

export const ScreenSub: React.FC<TextProps> = ({
  children,
  className = "",
}) => (
  <p className={`mt-[4px] mb-0 text-ink-2 text-pretty ${className}`}>
    {children}
  </p>
);

interface HeaderProps {
  title: React.ReactNode;
  sub?: React.ReactNode;
  subClassName?: string;
  /** A note above the title, out of flow so the title does not shift down. */
  above?: React.ReactNode;
}

export const ScreenHeader: React.FC<HeaderProps> = ({
  title,
  sub,
  subClassName,
  above,
}) => (
  <div className="relative w-full flex-none">
    {above && (
      <div className="absolute inset-x-0 bottom-full mb-[12px]">{above}</div>
    )}
    <ScreenTitle>{title}</ScreenTitle>
    {sub && <ScreenSub className={subClassName}>{sub}</ScreenSub>}
  </div>
);
