import React from "react";

const BAR_METRICS = {
  sm: { height: "h-[27.5px]", inset: "px-[11px]", lamp: "size-[9px]" },
  lg: { height: "h-[30px]", inset: "px-[14px]", lamp: "size-[11px]" },
} as const;

interface WindowBarProps {
  size: keyof typeof BAR_METRICS;
  title: React.ReactNode;
}

/** The strip along the top of a drawn window: three lamps and a centred title. */
export const WindowBar: React.FC<WindowBarProps> = ({ size, title }) => {
  const { height, inset, lamp } = BAR_METRICS[size];
  const lamps = Array.from({ length: 3 }, (_, n) => (
    <i key={n} className={`${lamp} rounded-full bg-line`} />
  ));
  return (
    <div
      className={`relative flex flex-none items-center ${height} ${inset} text-[13px] font-semibold text-ink-3`}
    >
      <span aria-hidden="true" className="flex gap-[6px]">
        {lamps}
      </span>
      <span className="absolute inset-0 grid place-items-center">{title}</span>
    </div>
  );
};
