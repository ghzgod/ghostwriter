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
/** A setting key, or `key.field` for one field inside an object setting. */
export type SettingPath = SettingKey | `${SettingKey}.${string}`;

interface RowEntry {
  label: string;
  keys: readonly SettingPath[];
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

const splitPath = (path: SettingPath): [SettingKey, string | undefined] => {
  const dot = path.indexOf(".");
  return dot < 0
    ? [path as SettingKey, undefined]
    : [path.slice(0, dot) as SettingKey, path.slice(dot + 1)];
};

const valueAt = (settings: AppSettings, path: SettingPath): unknown => {
  const [key, field] = splitPath(path);
  const top = settings[key] as unknown;
  return field === undefined
    ? top
    : (top as Record<string, unknown> | null | undefined)?.[field];
};

/** The paths among `keys` whose value is not the default (none until defaults load). */
export const changedKeys = (
  settings: AppSettings | null,
  defaults: AppSettings | null,
  keys: readonly SettingPath[],
): SettingPath[] => {
  if (!settings || !defaults) return [];
  return keys.filter((path) => {
    const def = valueAt(defaults, path);
    return def !== undefined && !sameValue(valueAt(settings, path), def);
  });
};

/**
 * Sets each path back to its default. Plain keys go through the store's
 * resetSetting; dotted paths are grouped by object and saved in one update
 * that changes only the named fields.
 */
export const restoreKeys = async (keys: readonly SettingPath[]) => {
  const { resetSetting, updateSetting, defaultSettings } =
    useSettingsStore.getState();
  const fields = new Map<SettingKey, string[]>();
  // One command sets both startup settings, so neither is written alone.
  const atLogin = (path: SettingPath) =>
    path === "autostart_enabled" || path === "start_hidden";
  const loginDefault = defaultSettings?.autostart_enabled;
  if (keys.some(atLogin) && loginDefault !== undefined)
    await updateSetting("autostart_enabled", loginDefault);
  for (const path of keys.filter((path) => !atLogin(path))) {
    const [key, field] = splitPath(path);
    if (field === undefined) await resetSetting(key);
    else fields.set(key, [...(fields.get(key) ?? []), field]);
  }
  for (const [key, names] of fields) {
    const { settings, defaultSettings } = useSettingsStore.getState();
    const def = defaultSettings?.[key] as Record<string, unknown> | undefined;
    if (!def) continue;
    const next = { ...(settings?.[key] as Record<string, unknown>) };
    for (const name of names) next[name] = def[name];
    await updateSetting(key, next as never);
  }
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
  settingKeys: readonly SettingPath[] | undefined,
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
    register(id, { label, keys: keyList.split(",") as SettingPath[] });
    return () => unregister(id);
  }, [register, unregister, id, label, keyList]);

  const changed = useMemo(
    () =>
      changedKeys(
        settings,
        defaults,
        keyList ? (keyList.split(",") as SettingPath[]) : [],
      ),
    [settings, defaults, keyList],
  );
  const reset = useCallback(() => restoreKeys(changed), [changed]);
  return { isChanged: changed.length > 0, reset };
};
