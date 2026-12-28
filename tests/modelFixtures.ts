import { readFileSync } from "fs";
import type { Page } from "@playwright/test";
import { installTauriMock, type TauriMockOptions } from "./tauriMock";

interface CatalogEntry {
  id: string;
  name: string;
  description: string;
  role: string;
  curated: boolean;
  repository: string;
  revision: string;
  languages: string[];
  quant: string;
  files: Record<string, { size: number }>;
  capabilities: { streaming: boolean; translate: boolean };
}

const speechCatalog = (): CatalogEntry[] =>
  (
    JSON.parse(readFileSync("src-tauri/src/catalog/catalog.json", "utf8")) as {
      models: CatalogEntry[];
    }
  ).models.filter((m) => m.role === "asr");
const catalogModels = () => speechCatalog().filter((m) => m.curated);

/** Named, so a new model at the top of the catalog changes nothing here. */
const USED = [
  "parakeet-unified-en-0.6b",
  "nemotron-3.5-asr-streaming-0.6b",
  "canary-180m-flash",
] as const;
const used = (i: number) => {
  const model = catalogModels().find((m) => m.id === USED[i]);
  if (!model) throw new Error(`${USED[i]} is not in the catalog`);
  return model;
};

const info = (m: CatalogEntry, downloaded: boolean) => ({
  id: `info-${m.id}`,
  name: m.name,
  description: m.description,
  filename: `${m.id}.gguf`,
  source: { HuggingFace: { repo_id: m.repository, revision: m.revision } },
  size_mb: 640,
  is_downloaded: downloaded,
  is_downloading: false,
  partial_size: 0,
  accuracy_score: 0.8,
  speed_score: 0.8,
  supports_translation: false,
  is_recommended: false,
  supported_languages: m.languages,
  supports_language_selection: true,
  is_custom: false,
  supports_streaming: false,
  supports_language_detection: false,
});

/** The model the fixture marks in use. */
export const IN_USE_ID = () => `info-${USED[0]}`;
export const READY_ID = () => `info-${USED[1]}`;
export const REMOTE_ID = () => `info-${USED[2]}`;
export const UNRATED_ID = "custom-unrated";

/** One model in use, one downloaded, one not downloaded, one with no rating. */
export const speechModels = () => {
  const [a, b, c] = [used(0), used(1), used(2)];
  return [
    info(a, true),
    info(b, true),
    info(c, false),
    {
      ...info(a, true),
      id: UNRATED_ID,
      name: "My Custom Model",
      description: "",
      filename: "my-custom.gguf",
      source: "Custom",
      is_custom: true,
    },
  ];
};

/** Every speech model with its real size and abilities, three on disk. */
export const everySpeechModel = () => {
  const disk = [USED[0], "whisper-large-v3-turbo", "parakeet-tdt-0.6b-v3"];
  return speechCatalog().map((m) => ({
    ...info(m, disk.includes(m.id)),
    size_mb: m.files[m.quant].size / 1024 / 1024,
    supports_translation: m.capabilities.translate,
    supports_streaming: m.capabilities.streaming,
  }));
};

const cleanup = (
  id: string,
  name: string,
  extra: Record<string, unknown> = {},
) => ({
  id,
  name,
  size: 500_000_000,
  downloaded: false,
  downloading: false,
  partial_progress: null,
  error: null,
  accuracy_error_pct: 5,
  hard_failures: 0,
  ms_30_words: 400,
  license: "MIT",
  is_default: false,
  in_use: false,
  custom: false,
  ...extra,
});

export const cleanupModels = () => [
  cleanup("c-use", "Cleanup Base", {
    downloaded: true,
    in_use: true,
    is_default: true,
  }),
  cleanup("c-ready", "Cleanup Large", { downloaded: true }),
  cleanup("c-remote", "Cleanup Small"),
  cleanup("c-custom", "Custom Cleanup", { downloaded: true, custom: true }),
];

/** The app on macOS in the dark theme, with every model state present. */
export async function installModelApp(
  page: Page,
  options: TauriMockOptions = {},
) {
  await installTauriMock(page, {
    platform: "macos",
    ...options,
    commands: {
      "plugin:macos-permissions|check_accessibility_permission": true,
      "plugin:macos-permissions|check_microphone_permission": true,
      get_available_models: speechModels(),
      get_current_model: IN_USE_ID(),
      get_cleanup_models: cleanupModels(),
      "plugin:app|version": "2.0.0-beta.1",
      ...options.commands,
    },
    settings: {
      theme: "dark",
      post_process_enabled: true,
      cleanup_runs_on: "built_in",
      debug_mode: true,
      ...options.settings,
    },
  });
}
