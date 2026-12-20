import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { commands, type MaskedTrace } from "@/bindings";
import { useCopied } from "@/hooks/useCopied";
import {
  SettingContainer,
  type SettingRowProps,
} from "../../ui/SettingContainer";
import { Button } from "../../ui/Button";
import { Switch } from "../../ui/Switch";

// The newest dictations listed; the copy holds every one on disk.
const LIST_LIMIT = 100;

/** The steps that changed the words, in the order they ran. */
const changedSteps = (trace: MaskedTrace): string[] => [
  ...new Set(
    trace.steps.filter((s) => s.changes.length > 0).map((s) => s.name),
  ),
];

const changeCount = (trace: MaskedTrace): number =>
  trace.steps.reduce((sum, s) => sum + s.changes.length, 0);

/**
 * The decision log recorded while debug mode is on: what each dictation's
 * steps did to the words, with the words masked. Copying it joins the real
 * text in only for the dictations switched on here.
 */
export const DecisionLog: React.FC<SettingRowProps> = ({ grouped = false }) => {
  const { t, i18n } = useTranslation();
  const [traces, setTraces] = useState<MaskedTrace[]>([]);
  const [withText, setWithText] = useState<Set<string>>(new Set());
  const [copied, flashCopied] = useCopied(1500);

  const load = useCallback(async () => {
    const result = await commands.getDecisionTraces(LIST_LIMIT);
    if (result.status === "ok") setTraces(result.data);
    else console.error("Failed to read the decision log:", result.error);
  }, []);

  useEffect(() => {
    load();
    const unlisten = listen<string>("decision-trace-written", () => load());
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [load]);

  const toggleText = (id: string, on: boolean) =>
    setWithText((prev) => {
      const next = new Set(prev);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });

  const handleCopy = async () => {
    const result = await commands.exportDecisionLog([...withText]);
    if (result.status !== "ok") {
      console.error("Failed to export the decision log:", result.error);
      return;
    }
    try {
      await navigator.clipboard.writeText(result.data);
      flashCopied();
    } catch (error) {
      console.error("Failed to copy the decision log:", error);
    }
  };

  const handleClear = async () => {
    const result = await commands.clearDecisionTraces();
    if (result.status !== "ok") {
      console.error("Failed to clear the decision log:", result.error);
      return;
    }
    setTraces([]);
    setWithText(new Set());
  };

  const formatAt = (ms: number) =>
    new Date(ms).toLocaleString(i18n.language, {
      dateStyle: "short",
      timeStyle: "medium",
    });

  return (
    <SettingContainer
      title={t("settings.debug.decisionLog.title")}
      description={t("settings.debug.decisionLog.description")}
      grouped={grouped}
      layout="stacked"
    >
      <div className="flex items-center justify-between mb-2 gap-2">
        <span className="truncate text-xs text-ink-3">
          {t("settings.debug.decisionLog.count", { count: traces.length })}
          {withText.size > 0 &&
            ` · ${t("settings.debug.decisionLog.withText", { count: withText.size })}`}
        </span>
        <div className="flex items-center gap-2 shrink-0">
          <Button
            variant="secondary"
            size="sm"
            onClick={handleCopy}
            disabled={traces.length === 0}
          >
            {copied ? t("settings.debug.decisionLog.copied") : t("common.copy")}
          </Button>
          <Button
            variant="secondary"
            size="sm"
            onClick={handleClear}
            disabled={traces.length === 0}
          >
            {t("common.clear")}
          </Button>
        </div>
      </div>

      {/* A fixed height, so the list filling in never moves the rows below. */}
      <div className="mb-2 h-60 overflow-y-auto rounded-lg border-[0.5px] border-[var(--field-border)] bg-[var(--field)] shadow-[var(--field-shadow)] text-xs">
        {traces.length === 0 ? (
          <div className="p-3 text-ink-3 select-none">
            {t("settings.debug.decisionLog.empty")}
          </div>
        ) : (
          <>
            <div className="sticky top-0 flex justify-between border-b-[0.5px] border-[var(--field-border)] bg-[var(--field)] px-3 py-1.5 text-ink-3 select-none">
              <span>{t("settings.debug.decisionLog.dictation")}</span>
              <span>{t("settings.debug.decisionLog.textColumn")}</span>
            </div>
            <ul aria-label={t("settings.debug.decisionLog.title")}>
              {traces.map((trace) => {
                const steps = changedSteps(trace);
                const at = formatAt(trace.at_ms);
                return (
                  <li
                    key={trace.id}
                    className="flex items-center gap-3 px-3 py-2 shadow-[inset_0_-0.5px_0_var(--field-border)] last:shadow-none"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex gap-2 text-text tabular-nums">
                        <span className="shrink-0">{at}</span>
                        <span className="truncate text-ink-2">
                          {trace.model}
                        </span>
                        <span className="shrink-0 text-ink-3">
                          {t("settings.debug.decisionLog.duration", {
                            ms: trace.total_ms,
                          })}
                        </span>
                      </div>
                      <div className="truncate font-mono text-ink-3">
                        {steps.length === 0
                          ? t("settings.debug.decisionLog.noChanges")
                          : `${t("settings.debug.decisionLog.changes", {
                              count: changeCount(trace),
                            })}: ${steps.join(", ")}`}
                      </div>
                    </div>
                    <Switch
                      checked={withText.has(trace.id)}
                      onChange={(on) => toggleText(trace.id, on)}
                      ariaLabel={t("settings.debug.decisionLog.includeText", {
                        at,
                      })}
                    />
                  </li>
                );
              })}
            </ul>
          </>
        )}
      </div>
    </SettingContainer>
  );
};
