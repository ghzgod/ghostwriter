import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Eye, EyeOff, X } from "lucide-react";
import { commands } from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { Button } from "../ui/Button";
import { InfoTooltip } from "../ui/InfoTooltip";
import { Input } from "../ui/Input";
import { TextLink } from "../ui/TextLink";

const HF_TOKENS_URL = "https://huggingface.co/settings/tokens";

export type HfTokenStatus = "idle" | "testing" | "ok" | "error";

export interface HfTokenState {
  token: string;
  setToken: (value: string) => void;
  status: HfTokenStatus;
  /** The account name on success, the reason on failure. */
  message: string;
  test: () => Promise<boolean>;
  /** Save the current value as the app's token. */
  save: () => Promise<void>;
}

/** Tokens that passed a test this session, with their account name. */
const passed = new Map<string, string>();

/**
 * The Hugging Face token field's state. Hugging Face is called only when the
 * user presses Test (or Enter); a token that passed this session shows as
 * connected without asking again. A token is saved when a test passes or the
 * field loses focus.
 */
export function useHfToken(options: { persist?: boolean } = {}): HfTokenState {
  const { persist = true } = options;
  const { getSetting, refreshSettings } = useSettings();
  const saved = getSetting("hf_token") ?? "";
  const [token, setTokenState] = useState(saved);
  const known = passed.get(saved.trim());
  const [status, setStatus] = useState<HfTokenStatus>(
    known !== undefined ? "ok" : "idle",
  );
  const [message, setMessage] = useState(known ?? "");
  const seeded = useRef(false);
  const run = useRef(0);

  const persistToken = useCallback(
    async (value: string) => {
      if (!persist) return;
      const result = await commands.changeHfTokenSetting(value.trim());
      if (result.status === "ok") await refreshSettings();
    },
    [persist, refreshSettings],
  );

  const save = useCallback(() => persistToken(token), [persistToken, token]);

  const check = useCallback(
    async (value: string) => {
      const id = ++run.current;
      if (!value.trim()) {
        setStatus("idle");
        setMessage("");
        return false;
      }
      setStatus("testing");
      const result = await commands.verifyHfToken(value.trim());
      if (id !== run.current) return false;
      if (result.status === "ok") {
        passed.set(value.trim(), result.data);
        setStatus("ok");
        setMessage(result.data);
        await persistToken(value);
        return true;
      }
      passed.delete(value.trim());
      setStatus("error");
      setMessage(result.error);
      return false;
    },
    [persistToken],
  );

  // Settings load after the first render: adopt the saved token once. It is
  // not tested here; only Test calls Hugging Face.
  useEffect(() => {
    if (seeded.current || !saved) return;
    seeded.current = true;
    setTokenState(saved);
    const account = passed.get(saved.trim());
    if (account !== undefined) {
      setStatus("ok");
      setMessage(account);
    }
  }, [saved]);

  const setToken = (value: string) => {
    run.current++;
    setTokenState(value);
    setStatus("idle");
    setMessage("");
  };

  return {
    token,
    setToken,
    status,
    message,
    test: () => check(token),
    save,
  };
}

interface HfTokenFieldProps {
  hf: HfTokenState;
  className?: string;
  /**
   * "row" is a settings row: label with an info icon on the left, field and
   * Test on the right; "block" is onboarding's, with the full link under the
   * field.
   */
  variant?: "row" | "block";
  /** A row's leading glyph, before the label (row variant only). */
  lead?: React.ReactNode;
}

/** Masked input with a show/hide eye and a Test button, the result under it. */
export const HfTokenField: React.FC<HfTokenFieldProps> = ({
  hf,
  className = "",
  variant = "block",
  lead,
}) => {
  const { t } = useTranslation();
  const [shown, setShown] = useState(false);
  const testing = hf.status === "testing";
  const row = variant === "row";
  const link = !row;

  const field = (
    <div
      className={`flex items-center gap-2 ${row ? "flex-none" : "min-w-0 flex-1"}`}
    >
      <div className={`relative ${row ? "w-[280px]" : "min-w-0 flex-1"}`}>
        <Input
          type={shown ? "text" : "password"}
          value={hf.token}
          onChange={(e) => hf.setToken(e.target.value)}
          onBlur={() => void hf.save()}
          onKeyDown={(e) => {
            if (e.key === "Enter") void hf.test();
          }}
          placeholder={t("hfToken.placeholder")}
          aria-label={t(row ? "hfToken.rowLabel" : "hfToken.title")}
          autoComplete="off"
          spellCheck={false}
          className="w-full font-mono placeholder:font-sans"
          besideButton
        />
        <button
          type="button"
          onClick={() => setShown((x) => !x)}
          aria-label={shown ? t("hfToken.hide") : t("hfToken.show")}
          className="absolute end-1.5 top-1/2 -translate-y-1/2 cursor-pointer text-text2 hover:text-text focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent"
        >
          {shown ? (
            <EyeOff className="size-4" aria-hidden="true" />
          ) : (
            <Eye className="size-4" aria-hidden="true" />
          )}
        </button>
      </div>
      <Button
        variant="secondary"
        onClick={() => void hf.test()}
        disabled={testing || !hf.token.trim()}
      >
        {testing ? t("hfToken.testing") : t("hfToken.test")}
      </Button>
    </div>
  );

  const status = (
    <div className="flex min-h-5 flex-wrap items-center justify-between gap-x-3 gap-y-0.5 text-xs">
      <span
        role="status"
        className={`inline-flex items-center gap-1 ${hf.status === "error" ? "text-neg" : "text-pos"}`}
      >
        {hf.status === "ok" && (
          <>
            <Check className="size-4" aria-hidden="true" />
            {t("hfToken.valid", { name: hf.message })}
          </>
        )}
        {hf.status === "error" && (
          <>
            <X className="size-4" aria-hidden="true" />
            {t("hfToken.failed", { reason: hf.message })}
          </>
        )}
      </span>
      {link && (
        <TextLink onClick={() => openUrl(HF_TOKENS_URL).catch(console.error)}>
          {t("hfToken.getFull")}
        </TextLink>
      )}
    </div>
  );

  if (row)
    return (
      <div
        data-row-size={hf.status === "ok" || hf.status === "error" ? "2" : "1"}
        className={`group/row flex ${hf.status === "ok" || hf.status === "error" ? "row-2" : "row-1"} items-center gap-3 px-4 ${className}`}
      >
        {lead}
        <div className={`min-w-0 flex-1 ${lead ? "-ms-1" : ""}`}>
          <div className="flex min-w-0 items-center gap-1.5">
            <h3 className="min-w-0 truncate text-sm font-normal">
              {t("hfToken.rowLabel")}
            </h3>
            <span className="inline-flex opacity-0 transition-opacity duration-150 focus-within:opacity-100 group-hover/row:opacity-100">
              <InfoTooltip text={t("hfToken.description")} />
            </span>
          </div>
          {(hf.status === "ok" || hf.status === "error") && (
            <div className="mt-0.5 truncate text-xs">{status}</div>
          )}
        </div>
        {field}
      </div>
    );

  return (
    <div className={`flex w-full flex-col gap-1.5 text-start ${className}`}>
      {field}
      {status}
    </div>
  );
};
