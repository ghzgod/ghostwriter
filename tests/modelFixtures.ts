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
}

const catalogModels = (): CatalogEntry[] =>
  (
    JSON.parse(readFileSync("src-tauri/src/catalog/catalog.json", "utf8")) as {
      models: CatalogEntry[];
    }
  ).models.filter((m) => m.role === "asr" && m.curated);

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
export const IN_USE_ID = () => `info-${catalogModels()[0].id}`;
export const READY_ID = () => `info-${catalogModels()[1].id}`;
export const REMOTE_ID = () => `info-${catalogModels()[2].id}`;
export const UNRATED_ID = "custom-unrated";

/** One model in use, one downloaded, one not downloaded, one with no rating. */
export const speechModels = () => {
  const [a, b, c] = catalogModels();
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
