import React from "react";
import type { OSType } from "@/lib/utils/keyboard";
import TrayIcon from "../icons/TrayIcon";
import "./desktopBar.css";

type Scale = "demo" | "try";

const SCALES: Record<Scale, { menuWidths: string[]; trayPx: number }> = {
  demo: { menuWidths: ["w-[27.5px]", "w-[20px]", "w-[22.5px]"], trayPx: 15 },
  try: { menuWidths: ["w-[30px]", "w-[22px]", "w-[26px]"], trayPx: 19 },
};

const PENGUIN_PATH =
  "M8 .8C10.1.8 11.3 2.5 11.3 4.6c0 1 .1 1.7.6 2.5 1.1 1.7 2 3.6 1.4 5.6-.4 1.4-2.5 2.2-5.3 2.2s-4.9-.8-5.3-2.2c-.6-2 .3-3.9 1.4-5.6.5-.8.6-1.5.6-2.5C4.7 2.5 5.9.8 8 .8ZM5 10.8a3 3.5 0 1 0 6 0 3 3.5 0 1 0-6 0Zm1.15-6.7a.75.75 0 1 0 1.5 0 .75.75 0 1 0-1.5 0Zm2.2 0a.75.75 0 1 0 1.5 0 .75.75 0 1 0-1.5 0Z";

const Penguin = () => (
  <svg viewBox="0 0 16 16" className="dbar-penguin">
    <path fillRule="evenodd" d={PENGUIN_PATH} />
    {[5.3, 10.7].map((cx) => (
      <ellipse key={cx} cx={cx} cy="14.9" rx="2.3" ry="1" />
    ))}
  </svg>
);

const WindowsLogo = () => (
  <span className="dbar-logo">
    {[1, 2, 3, 4].map((n) => (
      <i key={n} />
    ))}
  </span>
);

const repeat = (count: number, make: (n: number) => React.ReactNode) =>
  Array.from({ length: count }, (_, n) => make(n));

interface BarProps {
  os: OSType;
  size: Scale;
  state: React.ComponentProps<typeof TrayIcon>["state"];
  /** The element Try it's glove flies into. */
  trayRef?: React.Ref<HTMLSpanElement>;
  caught?: boolean;
}

/** A drawn macOS menu bar, or a Windows or Linux taskbar, with Ghostwriter's tray icon. */
export const DesktopBar: React.FC<BarProps> = ({
  os,
  size,
  state,
  trayRef,
  caught,
}) => {
  const { menuWidths, trayPx } = SCALES[size];
  const status = (
    <>
      <span
        ref={trayRef}
        data-caught={caught || undefined}
        className="desktop-tray"
      >
        <TrayIcon state={state} size={trayPx} />
      </span>
      <span className="tabular-nums">9:41</span>
    </>
  );

  if (os === "macos")
    return (
      <div
        className="dbar"
        data-kind="menu"
        data-scale={size}
        aria-hidden="true"
      >
        <span className="dbar-apple" />
        {menuWidths.map((w) => (
          <i key={w} className={w} />
        ))}
        <span className="flex-1" />
        {status}
      </div>
    );

  return (
    <div className="dbar" data-kind="task" data-scale={size} aria-hidden="true">
      <span />
      <span className="dbar-group">
        {os === "linux" ? <Penguin /> : <WindowsLogo />}
        {repeat(3, (n) => (
          <b key={n} />
        ))}
      </span>
      <span className="dbar-group justify-self-end">{status}</span>
    </div>
  );
};
