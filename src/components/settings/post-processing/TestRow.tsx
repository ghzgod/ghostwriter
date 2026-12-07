import React, { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, X } from "lucide-react";
import { commands, type TestFailureKind } from "@/bindings";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { SettingContainer } from "@/components/ui/SettingContainer";

const REASON_KEY: Record<TestFailureKind, string> = {
  no_model: "noModel",
  downloading: "downloading",
  engine_failed: "engineFailed",
  no_text: "noText",
  timed_out: "timedOut",
  request_failed: "requestFailed",
};

type Outcome =
  | { ok: true; sent: string; got: string }
  | { ok: false; sent: string; reason: string }
  | null;

/** Runs a sentence through the current setup and says plainly whether it passed. */
export const TestRow: React.FC<{ disabled: boolean }> = ({ disabled }) => {
  const { t } = useTranslation();
  const sample = t("settings.cleanup.test.sample");
  const [text, setText] = useState(sample);
  const [edited, setEdited] = useState(false);
  const [busy, setBusy] = useState(false);
  const [outcome, setOutcome] = useState<Outcome>(null);
  const runId = useRef(0);
  // Until the person types, the field follows the app language's sample.
  const value = edited ? text : sample;

  const change = (next: string) => {
    runId.current += 1;
    setBusy(false);
    setOutcome(null);
    setEdited(true);
    setText(next);
  };

  const reset = () => {
    runId.current += 1;
    setBusy(false);
    setOutcome(null);
    setEdited(false);
    setText(sample);
  };

  const run = async () => {
    const id = ++runId.current;
    const sent = value.trim();
    setBusy(true);
    setOutcome(null);
    let next: Outcome;
    try {
      const r = await commands.testCleanup(value);
      if (r.status !== "ok") {
        next = { ok: false, sent, reason: r.error };
      } else if (r.data.ok) {
        next = {
          ok: true,
          sent,
          got: t("settings.cleanup.test.got", {
            text: r.data.output,
            seconds: (r.data.ms / 1000).toFixed(1),
          }),
        };
      } else {
        const f = r.data.failure;
        const reason = f
          ? t(`settings.cleanup.test.reason.${REASON_KEY[f.kind]}`, {
              percent: f.percent ?? 0,
            })
          : t("settings.cleanup.test.reason.noText");
        const extra =
          f?.message && f.kind !== "no_text" ? `: ${f.message}` : "";
        next = { ok: false, sent, reason: `${reason}${extra}` };
      }
    } catch (e) {
      next = { ok: false, sent, reason: String(e) };
    }
    if (id !== runId.current) return;
    setOutcome(next);
    setBusy(false);
  };

  const Mark = outcome?.ok ? Check : X;

  return (
    <div>
      <SettingContainer
        title={t("settings.cleanup.test.label")}
        description={t("settings.cleanup.test.description")}
        descriptionMode="inline"
        grouped
        disabled={disabled}
        control="free"
      >
        <span className="flex items-center gap-2">
          {/* Always the same width, so the button never moves between states. */}
          <span
            role="status"
            aria-live="polite"
            data-testid="cleanup-test-status"
            className={`flex w-20 items-center justify-end gap-1 text-xs ${
              outcome?.ok ? "text-pos" : "text-neg"
            }`}
          >
            {outcome && !busy && (
              <>
                <Mark className="size-3.5" aria-hidden="true" />
                {outcome.ok
                  ? t("settings.cleanup.test.passed")
                  : t("settings.cleanup.test.failed")}
              </>
            )}
          </span>
          <Button
            variant="secondary"
            disabled={disabled || busy}
            onClick={() => void run()}
            className={disabled ? "opacity-70" : undefined}
          >
            {busy
              ? t("settings.cleanup.test.running")
              : t("settings.cleanup.test.run")}
          </Button>
        </span>
      </SettingContainer>
      <div className={`px-4 pb-3${disabled ? " opacity-50" : ""}`}>
        <div className="flex items-center gap-2">
          <Input
            type="text"
            className="min-w-0 flex-1"
            aria-label={t("settings.cleanup.test.inputLabel")}
            value={value}
            disabled={disabled}
            onChange={(e) => change(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !disabled && !busy) {
                e.preventDefault();
                void run();
              }
            }}
          />
          {value !== sample && (
            <Button
              variant="ghost"
              disabled={disabled}
              onClick={reset}
              className="flex-none"
            >
              {t("settings.cleanup.test.reset")}
            </Button>
          )}
        </div>
        {outcome && (
          <div
            data-testid="cleanup-test-result"
            className="mt-2 space-y-0.5 text-xs text-text2"
          >
            <p data-testid="cleanup-test-sent">
              {t("settings.cleanup.test.sent", { text: outcome.sent })}
            </p>
            <p
              data-testid="cleanup-test-got"
              className={outcome.ok ? "" : "text-neg"}
            >
              {outcome.ok ? outcome.got : outcome.reason}
            </p>
          </div>
        )}
      </div>
    </div>
  );
};
