import React from "react";
import { Globe } from "lucide-react";
import { languageFlag } from "@/lib/constants/languageFlags";

interface LanguageFlagProps {
  /** A language code; "auto" and languages with no clear country get a globe. */
  code: string;
  /** No trailing gap, for parents that already space their children. */
  flush?: boolean;
}

/** An 18x12 country flag beside a language name. Decorative: the name is the label. */
export const LanguageFlag: React.FC<LanguageFlagProps> = ({
  code,
  flush = false,
}) => {
  const Flag = languageFlag(code);
  return (
    <span
      aria-hidden="true"
      data-badge
      className={`relative inline-flex h-[12px] w-[18px] flex-none items-center justify-center overflow-hidden rounded-[2px] align-middle after:absolute after:inset-0 after:rounded-[2px] after:shadow-[inset_0_0_0_0.5px_rgba(0,0,0,0.2)] ${
        Flag ? "" : "bg-wash text-ink-3"
      } ${flush ? "" : "me-[6px]"}`}
    >
      {Flag ? (
        <Flag className="block h-full w-full" />
      ) : (
        <Globe size={10} strokeWidth={2} />
      )}
    </span>
  );
};
