import React, { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { openUrl } from "@tauri-apps/plugin-opener";
import { commands } from "@/bindings";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Input } from "@/components/ui/Input";
import { Textarea } from "@/components/ui/Textarea";
import { buildIssueUrl } from "@/lib/bugReport";
import { useBugReportStore } from "@/stores/bugReportStore";

/**
 * Opens a prefilled GitHub issue in the browser. Nothing is sent from here:
 * the user reviews and submits it on GitHub.
 */
export const BugReportDialog: React.FC = () => {
  const { t } = useTranslation();
  const open = useBugReportStore((s) => s.open);
  const setOpen = useBugReportStore((s) => s.setOpen);
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [include, setInclude] = useState(false);
  const [diagnostics, setDiagnostics] = useState<string | null>(null);
  const titleId = useId();
  const titleRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (!open) return;
    // Dialog focuses this a frame after it opens, once the field exists.
    titleRef.current = document.getElementById(titleId);
    let cancelled = false;
    setDiagnostics(null);
    commands
      .bugReportDiagnostics()
      .then((text) => {
        if (!cancelled) setDiagnostics(text);
      })
      .catch(() => {
        if (!cancelled) setDiagnostics("");
      });
    return () => {
      cancelled = true;
    };
  }, [open, titleId]);

  const close = () => {
    setOpen(false);
    setTitle("");
    setDescription("");
    setInclude(false);
  };

  const submit = () => {
    if (!title.trim()) return;
    const url = buildIssueUrl({
      title,
      description,
      diagnostics: include && diagnostics ? diagnostics : null,
    });
    openUrl(url).catch(console.error);
    close();
  };

  return (
    <Dialog
      open={open}
      title={t("bugReport.title")}
      closeLabel={t("common.close")}
      initialFocusRef={titleRef}
      onOpenChange={(next) => (next ? setOpen(true) : close())}
      footer={
        <>
          <Button variant="secondary" onClick={close}>
            {t("settings.models.cancel")}
          </Button>
          <Button variant="primary" disabled={!title.trim()} onClick={submit}>
            {t("bugReport.continue")}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3 text-sm">
        <label className="flex flex-col gap-1">
          <span className="text-text2">{t("bugReport.titleLabel")}</span>
          <Input
            id={titleId}
            value={title}
            maxLength={150}
            placeholder={t("bugReport.titlePlaceholder")}
            onChange={(e) => setTitle(e.target.value)}
            className="w-full"
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="text-text2">{t("bugReport.descriptionLabel")}</span>
          <Textarea
            value={description}
            placeholder={t("bugReport.descriptionPlaceholder")}
            onChange={(e) => setDescription(e.target.value)}
            className="w-full"
          />
        </label>
        <label className="flex cursor-pointer items-center gap-2">
          <input
            type="checkbox"
            className="size-4 shrink-0 cursor-pointer accent-accent"
            checked={include}
            onChange={(e) => setInclude(e.target.checked)}
          />
          <span>{t("bugReport.includeDiagnostics")}</span>
        </label>
        <details className="group text-text2">
          <summary className="cursor-pointer select-none rounded-sm focus:outline-hidden focus-visible:ring-1 focus-visible:ring-logo-primary">
            {t("bugReport.seeIncluded")}
          </summary>
          <pre
            tabIndex={0}
            className="mt-2 max-h-48 select-text overflow-auto whitespace-pre-wrap break-words rounded-[5px] border border-line bg-wash p-2 text-xs text-text"
          >
            {diagnostics === null
              ? t("bugReport.loading")
              : diagnostics || t("bugReport.unavailable")}
          </pre>
        </details>
        <p className="text-xs text-text2">{t("bugReport.privacy")}</p>
      </div>
    </Dialog>
  );
};
