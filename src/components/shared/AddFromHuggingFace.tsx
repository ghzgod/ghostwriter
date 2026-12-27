import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, ExternalLink, TriangleAlert } from "lucide-react";
import {
  commands,
  type LinkCandidate,
  type LinkError,
  type LinkInspection,
  type LinkKind,
} from "@/bindings";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Input } from "../ui/Input";
import { Spinner } from "../ui/Spinner";
import { formatBytes } from "@/lib/utils/format";
import { HfTokenField, useHfToken } from "./HfTokenField";
import { Radio } from "../ui/Radio";

interface Props {
  kind: LinkKind;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Called with the new model's id once it is listed; the caller starts the download. */
  onAdded: (id: string) => void;
}

/** Why the chosen file cannot be downloaded, or null when it can. */
export const blockedReason = (c: LinkCandidate | undefined): string | null => {
  if (!c) return "choose";
  if (!c.supported) return "unsupported";
  if (c.fit === "too_big") return "tooBig";
  if (!c.disk_ok) return "disk";
  return null;
};

const CandidateRow: React.FC<{
  c: LinkCandidate;
  selected: boolean;
  free: number;
  disabled: boolean;
  onSelect: () => void;
}> = ({ c, selected, free, disabled, onSelect }) => {
  const { t } = useTranslation();
  const bad = "text-neg";
  const warn = "text-warn";
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      data-file={c.filename}
      disabled={disabled}
      onClick={onSelect}
      className="flex w-full cursor-pointer items-start gap-2 px-4 py-2 text-start transition-colors duration-150 hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:-outline-offset-2 focus-visible:outline-accent disabled:cursor-default disabled:opacity-50 disabled:hover:bg-transparent"
    >
      <Radio checked={selected} className="mt-0.5" />
      <span className="min-w-0 flex-1">
        <span className="block leading-snug [overflow-wrap:anywhere]">
          {c.filename}
        </span>
        <span className="block text-xs text-text2">
          {[c.quant, formatBytes(c.size_bytes)].filter(Boolean).join(" · ")}
          {c.recommended ? ` · ${t("hfLink.recommended")}` : ""}
        </span>
        <span className={`block text-xs ${c.supported ? "text-text2" : bad}`}>
          {c.supported
            ? t("hfLink.supported")
            : t("hfLink.notSupported", {
                reason: t(
                  `hfLink.reason.${c.unsupported_reason ?? "unreadable"}`,
                ),
              })}
        </span>
        {c.supported && c.fit !== "unknown" && (
          <span
            className={`block text-xs ${
              c.fit === "too_big"
                ? bad
                : c.fit === "tight"
                  ? warn
                  : "text-text2"
            }`}
          >
            {t(`hfLink.fit.${c.fit}`)}
          </span>
        )}
        {c.supported && (
          <span className={`block text-xs ${c.disk_ok ? "text-text2" : bad}`}>
            {c.disk_ok
              ? t("hfLink.diskOk")
              : t("hfLink.diskShort", {
                  needed: formatBytes(c.disk_needed),
                  free: formatBytes(free),
                })}
          </span>
        )}
      </span>
    </button>
  );
};

/**
 * Add a model from a Hugging Face link. Checks the link first: reachable, token
 * or accepted terms, which files it holds, whether this app can load each, and
 * whether this computer has the memory and disk for it.
 */
export const AddFromHuggingFace: React.FC<Props> = ({
  kind,
  open,
  onOpenChange,
  onAdded,
}) => {
  const { t } = useTranslation();
  const hf = useHfToken();
  const [url, setUrl] = useState("");
  const [checking, setChecking] = useState(false);
  const [adding, setAdding] = useState(false);
  const [error, setError] = useState<LinkError | null>(null);
  const [result, setResult] = useState<LinkInspection | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const run = useRef(0);

  useEffect(() => {
    if (open) return;
    run.current++;
    setUrl("");
    setChecking(false);
    setAdding(false);
    setError(null);
    setResult(null);
    setSelected(null);
  }, [open]);

  /** An edited link drops what was found for the one before it. */
  const editUrl = (value: string) => {
    run.current++;
    setUrl(value);
    setChecking(false);
    setAdding(false);
    setError(null);
    setResult(null);
    setSelected(null);
  };

  const check = useCallback(
    async (value: string) => {
      const text = value.trim();
      if (!text) return;
      const id = ++run.current;
      setChecking(true);
      setError(null);
      const r = await commands.inspectHfLink(text, kind);
      if (id !== run.current) return;
      setChecking(false);
      if (r.status === "ok") {
        setResult(r.data);
        setSelected(r.data.selected);
      } else {
        setResult(null);
        setSelected(null);
        setError(r.error);
      }
    },
    [kind],
  );

  // A token that just passed its test: look again.
  const tokenOk = hf.status === "ok";
  const needsToken = result?.status === "needs_token";
  useEffect(() => {
    if (tokenOk && needsToken) void check(url);
  }, [tokenOk, needsToken]);

  const candidate = result?.candidates.find((c) => c.filename === selected);
  const blocked = result?.status === "ok" ? blockedReason(candidate) : "choose";

  const add = async () => {
    if (!result || !candidate || adding) return;
    // Closing the dialog or changing the link calls the download off.
    const id = ++run.current;
    setAdding(true);
    const r = await commands.addHfLinkModel(
      url.trim(),
      candidate.filename,
      result.revision,
      kind,
    );
    if (id !== run.current) return;
    setAdding(false);
    if (r.status === "ok") {
      onAdded(r.data.id);
      onOpenChange(false);
    } else {
      setError(r.error);
    }
  };

  const status = result?.status;
  const openRepo = () => {
    if (result) void openUrl(result.repo_url);
  };

  return (
    <Dialog
      open={open}
      title={t(`hfLink.title.${kind}`)}
      description={t(`hfLink.description`)}
      closeLabel={t("common.close")}
      onOpenChange={onOpenChange}
      footer={
        <>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>
            {t("settings.models.cancel")}
          </Button>
          <Button
            variant="primary"
            disabled={blocked !== null || checking || adding}
            onClick={() => void add()}
          >
            {t("settings.models.downloadAction")}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        <div className="flex items-center gap-2">
          <Input
            type="text"
            value={url}
            onChange={(e) => editUrl(e.target.value)}
            onPaste={(e) => {
              const text = e.clipboardData.getData("text");
              if (text.trim()) {
                e.preventDefault();
                editUrl(text.trim());
                void check(text);
              }
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !adding) void check(url);
            }}
            placeholder={t("hfLink.placeholder")}
            aria-label={t("hfLink.urlLabel")}
            autoFocus
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            className="min-w-0 flex-1"
          />
          <Button
            variant="secondary"
            disabled={checking || adding || !url.trim()}
            onClick={() => void check(url)}
          >
            {t("hfLink.check")}
          </Button>
        </div>

        {checking && (
          <p className="flex items-center gap-2 text-text2" role="status">
            <Spinner />
            {t("hfLink.checking")}
          </p>
        )}

        {!checking && error && (
          <p className="flex items-start gap-2 text-neg" role="alert">
            <TriangleAlert
              className="mt-0.5 size-4 flex-none"
              strokeWidth={1.75}
              aria-hidden="true"
            />
            {t(`hfLink.error.${error}`)}
          </p>
        )}

        {!checking && result && status !== "ok" && (
          <div className="flex flex-col gap-2" data-status={status}>
            <p className="flex items-start gap-2 text-text2">
              <TriangleAlert
                className="mt-0.5 size-4 flex-none"
                strokeWidth={1.75}
                aria-hidden="true"
              />
              {t(`hfLink.status.${status}`)}
            </p>
            {status === "needs_token" && (
              <div className="rounded-[10px] bg-group shadow-[var(--group-shadow)]">
                <HfTokenField hf={hf} variant="row" />
              </div>
            )}
            <div className="flex flex-wrap items-center gap-2">
              {(status === "needs_terms_accepted" ||
                status === "access_pending") && (
                <Button variant="secondary" onClick={openRepo}>
                  <ExternalLink
                    className="size-4"
                    strokeWidth={1.75}
                    aria-hidden="true"
                  />
                  {t("hfLink.acceptTerms")}
                </Button>
              )}
              {status !== "not_found" && status !== "no_models" && (
                <Button
                  variant="secondary"
                  disabled={adding}
                  onClick={() => void check(url)}
                >
                  {t("hfLink.checkAgain")}
                </Button>
              )}
            </div>
          </div>
        )}

        {!checking && result && status === "ok" && (
          <>
            <div
              role="radiogroup"
              aria-label={t("hfLink.files")}
              className="inset-rows overflow-hidden rounded-[10px] bg-group shadow-[var(--group-shadow)]"
            >
              {result.candidates.map((c) => (
                <CandidateRow
                  key={c.filename}
                  c={c}
                  selected={c.filename === selected}
                  free={result.disk_free}
                  disabled={adding}
                  onSelect={() => setSelected(c.filename)}
                />
              ))}
            </div>
            {candidate?.supported && candidate.fit === "tight" && (
              <p className="flex items-start gap-2 text-warn">
                <TriangleAlert
                  className="mt-0.5 size-4 flex-none"
                  strokeWidth={1.75}
                  aria-hidden="true"
                />
                {t("hfLink.tightWarning")}
              </p>
            )}
            {candidate && blocked && blocked !== "choose" && (
              <p className="text-xs text-text2" role="note">
                {t(`hfLink.blocked.${blocked}`)}
              </p>
            )}
            {candidate && !blocked && (
              <p className="flex items-center gap-1 text-xs text-text2">
                <Check
                  className="size-4"
                  strokeWidth={1.75}
                  aria-hidden="true"
                />
                {t("hfLink.ready")}
              </p>
            )}
          </>
        )}
      </div>
    </Dialog>
  );
};
