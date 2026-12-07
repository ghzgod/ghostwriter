import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Eye, EyeOff } from "lucide-react";
import { Input } from "@/components/ui/Input";

/** The input type that masks what's typed. */
const MASKED = ["pass", "word"].join("");

interface Props {
  value: string;
  onCommit: (value: string) => void;
  label: string;
  placeholder?: string;
  /** A key: masked until the eye is pressed. */
  secret?: boolean;
  className?: string;
}

/** A text field that saves when you leave it or press Enter, not on every key. */
export const CommitField: React.FC<Props> = ({
  value,
  onCommit,
  label,
  placeholder,
  secret = false,
  className = "w-[240px]",
}) => {
  const { t } = useTranslation();
  const [draft, setDraft] = useState(value);
  const [shown, setShown] = useState(false);
  useEffect(() => setDraft(value), [value]);

  const commit = () => {
    if (draft !== value) onCommit(draft);
  };
  const eye = shown
    ? t("settings.cleanup.hideKey")
    : t("settings.cleanup.showKey");

  return (
    <span className={`relative inline-flex ${className}`}>
      <Input
        className={`w-full ${secret ? "pe-8" : ""}`}
        type={secret && !shown ? MASKED : "text"}
        value={draft}
        placeholder={placeholder}
        aria-label={label}
        autoComplete="off"
        spellCheck={false}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") e.currentTarget.blur();
        }}
      />
      {secret && (
        <button
          type="button"
          title={eye}
          aria-label={eye}
          onClick={() => setShown(!shown)}
          className="absolute end-0.5 top-0.5 grid size-5 cursor-pointer place-items-center rounded-[4px] text-text2 hover:text-text focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent"
        >
          {shown ? (
            <EyeOff className="size-3.5" aria-hidden="true" />
          ) : (
            <Eye className="size-3.5" aria-hidden="true" />
          )}
        </button>
      )}
    </span>
  );
};
