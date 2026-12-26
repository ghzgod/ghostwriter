import React, { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { GroupWidthsContext } from "./SettingsGroup";

interface ConfirmDialogProps {
  open: boolean;
  title: string;
  confirmLabel: string;
  onConfirm: () => void;
  onCancel: () => void;
  children: React.ReactNode;
}

/** Asks before something is erased for good. Cancel has the focus, so Return
 *  or Space pressed by habit erases nothing. */
export const ConfirmDialog: React.FC<ConfirmDialogProps> = ({
  open,
  title,
  confirmLabel,
  onConfirm,
  onCancel,
  children,
}) => {
  const { t } = useTranslation();
  const footerRef = useRef<HTMLDivElement>(null);
  const cancelRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    cancelRef.current = footerRef.current?.querySelector("button") ?? null;
  }, [open]);

  // Opened from a settings row, its buttons would take the row's button width.
  return (
    <GroupWidthsContext.Provider value={null}>
      <Dialog
        open={open}
        title={title}
        closeLabel={t("common.close")}
        onOpenChange={(next) => !next && onCancel()}
        initialFocusRef={cancelRef as React.RefObject<HTMLElement>}
        footer={
          <div ref={footerRef} className="contents">
            <Button variant="secondary" onClick={onCancel}>
              {t("settings.restore.cancel")}
            </Button>
            <Button variant="danger" onClick={onConfirm}>
              {confirmLabel}
            </Button>
          </div>
        }
      >
        {children}
      </Dialog>
    </GroupWidthsContext.Provider>
  );
};
