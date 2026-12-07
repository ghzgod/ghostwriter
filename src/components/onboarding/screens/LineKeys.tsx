import type { FC, MouseEvent, SyntheticEvent } from "react";
import { spaceDoesNotClick, type OSType } from "@/lib/utils/keyboard";
import { Keycaps } from "../../shared/Keycaps";

interface Props {
  binding: string;
  os: OSType;
  pressed: boolean;
  label?: string;
  /** Starts changing the keys; absent while a take is going on. */
  onChange?: () => void;
  /** Reports the element to hang the "Change" tip over, or null. */
  onTip?: (el: HTMLElement | null) => void;
}

/** The shortcut inside a bubble line; idle, it is a button to record new keys. */
export const LineKeys: FC<Props> = ({
  binding,
  os,
  pressed,
  label,
  onChange,
  onTip,
}) => {
  const caps = (
    <Keycaps
      size="line"
      osType={os}
      binding={binding}
      pressed={pressed}
      lift={Boolean(onChange)}
      className={onChange ? "" : "tm-keys"}
    />
  );
  if (!onChange) return caps;

  const point = (ev: SyntheticEvent<HTMLElement>) => onTip?.(ev.currentTarget);
  const keepNoteFocus = (ev: MouseEvent) => ev.preventDefault();
  return (
    <button
      type="button"
      aria-label={label}
      className="tm-keys tm-keys-change group/keycaps"
      onMouseDown={keepNoteFocus}
      {...spaceDoesNotClick}
      onMouseEnter={point}
      onMouseLeave={() => onTip?.(null)}
      onFocus={(ev) => {
        if (ev.currentTarget.matches(":focus-visible")) point(ev);
      }}
      onBlur={() => onTip?.(null)}
      onClick={() => {
        onTip?.(null);
        onChange();
      }}
    >
      {caps}
    </button>
  );
};
