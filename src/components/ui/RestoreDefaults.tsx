import React, { useContext, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSettingsStore } from "@/stores/settingsStore";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { PageRegistryContext, changedKeys, restoreKeys } from "./settingsReset";

/** The page's closing action: lists what differs, restores it on confirm. */
export const RestoreDefaults: React.FC = () => {
  const { t } = useTranslation();
  const page = useContext(PageRegistryContext);
  const settings = useSettingsStore((s) => s.settings);
  const defaults = useSettingsStore((s) => s.defaultSettings);
  const [open, setOpen] = useState(false);

  const changedRows = useMemo(
    () =>
      Object.values(page?.entries ?? {})
        .map((entry) => ({
          label: entry.label,
          keys: changedKeys(settings, defaults, entry.keys),
        }))
        .filter((row) => row.keys.length > 0),
    [page?.entries, settings, defaults],
  );

  const restore = async () => {
    setOpen(false);
    await restoreKeys(changedRows.flatMap((row) => row.keys));
  };

  return (
    <div className="flex justify-end">
      <Button
        variant="secondary"
        disabled={changedRows.length === 0}
        onClick={() => setOpen(true)}
      >
        {t("settings.restore.button")}
      </Button>
      <Dialog
        open={open}
        title={t("settings.restore.title")}
        closeLabel={t("common.close")}
        onOpenChange={setOpen}
        footer={
          <>
            <Button variant="secondary" onClick={() => setOpen(false)}>
              {t("settings.restore.cancel")}
            </Button>
            <Button variant="primary" onClick={() => void restore()}>
              {t("settings.restore.confirm")}
            </Button>
          </>
        }
      >
        <p className="mb-2 text-sm text-text2">{t("settings.restore.body")}</p>
        <ul className="list-disc ps-5 text-sm">
          {changedRows.map((row) => (
            <li key={row.label}>{row.label}</li>
          ))}
        </ul>
      </Dialog>
    </div>
  );
};
