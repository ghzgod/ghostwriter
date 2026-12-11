import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useId,
  useMemo,
  useState,
} from "react";
import type { AppSettings } from "@/bindings";
import { useSettingsStore } from "@/stores/settingsStore";

export type SettingKey = keyof AppSettings;

interface RowEntry {
  label: string;
  keys: readonly SettingKey[];
}

interface PageRegistry {
  register: (id: string, entry: RowEntry) => void;
  unregister: (id: string) => void;
  entries: Record<string, RowEntry>;
}

/** The rows on one settings page, so its Restore Defaults knows what to reset. */
export const PageRegistryContext = createContext<PageRegistry | null>(null);

const sameValue = (a: unknown, b: unknown) =>
  JSON.stringify(a ?? null) === JSON.stringify(b ?? null);

/** The keys among `keys` whose value is not the default (none until defaults load). */
export const changedKeys = (
  settings: AppSettings | null,
  defaults: AppSettings | null,
  keys: readonly SettingKey[],
): SettingKey[] => {
  if (!settings || !defaults) return [];
  return keys.filter(
    (key) =>
      defaults[key] !== undefined && !sameValue(settings[key], defaults[key]),
  );
};

/** Sets each key back to its default through the store's own per-key updater. */
export const restoreKeys = async (keys: readonly SettingKey[]) => {
  const { resetSetting } = useSettingsStore.getState();
  for (const key of keys) await resetSetting(key);
};

export const PageRegistryProvider: React.FC<{ children: React.ReactNode }> = ({
  children,
}) => {
  const [entries, setEntries] = useState<Record<string, RowEntry>>({});
  const register = useCallback((id: string, entry: RowEntry) => {
    setEntries((prev) => ({ ...prev, [id]: entry }));
  }, []);
  const unregister = useCallback((id: string) => {
    setEntries((prev) => {
      if (!(id in prev)) return prev;
      const next = { ...prev };
      delete next[id];
      return next;
    });
  }, []);
  const value = useMemo(
    () => ({ register, unregister, entries }),
    [register, unregister, entries],
  );
  return (
    <PageRegistryContext.Provider value={value}>
      {children}
    </PageRegistryContext.Provider>
  );
};

/**
 * One row's reset: whether any of its keys differs from the default, and the
 * action that puts them back. Also registers the row with its page.
 */
export const useRowReset = (
  label: string,
  settingKeys: readonly SettingKey[] | undefined,
) => {
  const page = useContext(PageRegistryContext);
  const id = useId();
  const keyList = settingKeys?.join(",") ?? "";
  const settings = useSettingsStore((s) => s.settings);
  const defaults = useSettingsStore((s) => s.defaultSettings);

  const register = page?.register;
  const unregister = page?.unregister;
  useEffect(() => {
    if (!register || !unregister || !keyList) return;
    register(id, { label, keys: keyList.split(",") as SettingKey[] });
    return () => unregister(id);
  }, [register, unregister, id, label, keyList]);

  const changed = useMemo(
    () =>
      changedKeys(
        settings,
        defaults,
        keyList ? (keyList.split(",") as SettingKey[]) : [],
      ),
    [settings, defaults, keyList],
  );
  const reset = useCallback(() => restoreKeys(changed), [changed]);
  return { isChanged: changed.length > 0, reset };
};
