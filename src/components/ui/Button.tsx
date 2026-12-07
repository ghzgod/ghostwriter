import React, {
  useContext,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { TrailingSlotContext } from "./SettingContainer";
import { GroupWidthsContext } from "./SettingsGroup";

interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?:
    | "primary"
    | "primary-soft"
    | "secondary"
    | "outline"
    | "warning"
    | "danger"
    | "danger-ghost"
    | "ghost";
  size?: "sm" | "md" | "lg";
}

/** 24px push buttons with a filled face, as on macOS; primary is the accent fill. */
export const Button: React.FC<ButtonProps> = ({
  children,
  className = "",
  variant = "primary",
  size = "md",
  ...props
}) => {
  const baseClasses =
    "inline-flex items-center justify-center gap-1 whitespace-nowrap rounded-[5px] border font-normal transition-colors duration-150 focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent disabled:cursor-default cursor-pointer disabled:text-[color-mix(in_srgb,var(--text),transparent_62%)]";

  const variantClasses = {
    primary:
      "text-on-accent bg-accent-fill border-accent-fill hover:brightness-95 disabled:border-transparent disabled:bg-[var(--control)] disabled:shadow-[var(--control-shadow)] disabled:hover:brightness-100",
    "primary-soft":
      "text-text bg-[color-mix(in_srgb,var(--accent)_16%,transparent)] border-transparent hover:bg-[color-mix(in_srgb,var(--accent)_24%,transparent)]",
    secondary:
      "text-text bg-[var(--control)] border-transparent shadow-[var(--control-shadow)] hover:bg-[color-mix(in_srgb,var(--control),var(--text)_7%)] disabled:hover:bg-[var(--control)]",
    outline:
      "text-text bg-[var(--control)] border-transparent shadow-[var(--control-shadow)] hover:bg-[color-mix(in_srgb,var(--control),var(--text)_7%)] disabled:hover:bg-[var(--control)]",
    // Secondary's neutral resting look, on warning surfaces like SecureInputWarning
    warning:
      "text-text bg-group border-edge hover:bg-warning-wash hover:border-warn",
    danger:
      "text-on-accent bg-neg border-neg hover:brightness-95 disabled:border-transparent disabled:bg-[var(--control)] disabled:shadow-[var(--control-shadow)] disabled:hover:brightness-100",
    "danger-ghost":
      "text-neg border-transparent hover:bg-error-wash disabled:hover:bg-transparent",
    ghost:
      "text-current border-transparent hover:bg-hover disabled:hover:bg-transparent",
  };

  // Push buttons hug their label (12px each side) and never go under 72px.
  // The text-only variants (ghost, danger-ghost) are links, not push buttons.
  const push = variant !== "ghost" && variant !== "danger-ghost";
  const sizeClasses = {
    sm: "h-6 px-3 text-[13px] leading-[18px]",
    md: "h-6 px-3 text-[13px] leading-[18px]",
    lg: "h-7 px-4 text-[13px] leading-[18px]",
  };

  // In a row's trailing slot, a push button takes the width of the widest one
  // in its group, so the buttons down the group start at the same x.
  const ref = useRef<HTMLButtonElement>(null);
  const group = useContext(GroupWidthsContext);
  const inTrailingSlot = useContext(TrailingSlotContext);
  const report =
    push && size !== "lg" && inTrailingSlot ? group?.report : undefined;
  const id = useId();
  const [natural, setNatural] = useState<number | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || !report) return;
    const shared = el.style.minWidth;
    el.style.minWidth = "";
    const width = el.getBoundingClientRect().width;
    el.style.minWidth = shared;
    setNatural(width);
  });
  useLayoutEffect(() => {
    if (!report || natural === null) return;
    report(id, natural);
    return () => report(id, null);
  }, [report, id, natural]);
  const shared =
    report && natural !== null ? group?.widthFor(natural) : undefined;

  return (
    <button
      ref={ref}
      data-push={push && size !== "lg" ? "" : undefined}
      data-shared-width={
        shared !== undefined && natural !== null && shared > natural + 0.5
          ? ""
          : undefined
      }
      className={`${baseClasses} ${push ? "min-w-[72px]" : ""} ${variantClasses[variant]} ${sizeClasses[size]} ${className}`}
      {...props}
      style={shared ? { ...props.style, minWidth: shared } : props.style}
    >
      {children}
    </button>
  );
};
