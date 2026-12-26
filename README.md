# Ghostwriter

[![GitHub stars](https://img.shields.io/github/stars/ghzgod/ghostwriter?style=flat&logo=github)](https://github.com/ghzgod/ghostwriter/stargazers)
[![Downloads](https://img.shields.io/github/downloads/ghzgod/ghostwriter/total?style=flat)](https://github.com/ghzgod/ghostwriter/releases)
[![Latest release](https://img.shields.io/github/v/release/ghzgod/ghostwriter?include_prereleases&style=flat)](https://github.com/ghzgod/ghostwriter/releases)

<img src="docs/images/promo.png" alt="Ghostwriter: you talk, your ghost writes" width="100%" />

Ghostwriter is a desktop speech-to-text app for Windows, macOS and Linux. Press a shortcut, speak, and the transcription is pasted into whatever app has focus. Speech recognition runs locally on your machine.

## Screenshots

<img src="docs/images/overlay_live.webp" alt="The Ghost Bar showing live text while you dictate" width="100%" />

The Ghost Bar shows your words as you speak.

![The Models page](docs/images/models.png)

Models: pick a speech model and download it once.

![The Dictionary page](docs/images/dictionary.png)

Dictionary: teach Ghostwriter your names and terms, with a priority for each.

![The Proofreading page](docs/images/ghost_edit.png)

Proofreading: drops filler words and applies your corrections.

![The History page](docs/images/history.png)

History: every dictation, ready to copy, replay or star.

## How it works

1. Press a configurable global shortcut (push-to-talk or toggle).
2. Speak. Silence is filtered out with voice activity detection.
3. The audio is transcribed by a local model.
4. The text is pasted into the active application.

On first launch Ghostwriter asks for a Hugging Face access token, which it uses to download speech models. You can change the token later in Settings, Models.

## Supported systems

- macOS 14.2 Sonoma or newer, on Apple silicon and Intel.
- Windows 10 and 11, on x64 and ARM64.
- Linux on x64 and ARM64. The `.deb` is built on Ubuntu 22.04 (glibc 2.35), so it runs on that or any newer distro. The AppImage and RPM are built on Ubuntu 24.04 (glibc 2.39), so they need a distro with glibc 2.39 or newer. Linux ARM64 packages are also built on 24.04.

Every push and pull request runs the unit and Rust tests on macOS 15 and 26, Windows Server 2022 and 2025 and Windows 11 ARM, and Ubuntu 22.04, 24.04 and 24.04 ARM. GitHub no longer offers macOS 14 for these tests, so the oldest supported macOS is set when the app is built and is not tested there.

## Build from source

Prerequisites: [Rust](https://rustup.rs/) (latest stable) and [Bun](https://bun.sh/). Platform packages and the full walkthrough are in [BUILD.md](BUILD.md).

```bash
bun install
bun run tauri dev      # development
bun run tauri build    # production bundle
```

On macOS, if cmake complains, prefix the command with `CMAKE_POLICY_VERSION_MINIMUM=3.5`.

Run `bun run lint` and `bun run format` before committing.

## Data folder

Settings, history, models and logs live in the app data folder:

- macOS: `~/Library/Application Support/app.ghostwriter.desktop/`
- Windows: `C:\Users\{username}\AppData\Roaming\app.ghostwriter.desktop\`
- Linux: `~/.config/app.ghostwriter.desktop/` (data under `~/.local/share/app.ghostwriter.desktop/`)

Models are stored in the `models` subfolder. Debug mode is toggled with `Cmd+Shift+D` (macOS) or `Ctrl+Shift+D` (Windows and Linux).

## CLI flags

| Flag                     | Description                                                                        |
| ------------------------ | ---------------------------------------------------------------------------------- |
| `--toggle-transcription` | Toggle recording on or off; starts the app if it is not running                    |
| `--cancel`               | Cancel the current operation on a running instance                                 |
| `--start-hidden`         | Launch without showing the main window                                             |
| `--no-tray`              | Launch without the tray icon; closing the window quits (macOS keeps the Dock icon) |
| `--debug`                | Enable verbose (trace) logging                                                     |

Flags are runtime-only and do not change saved settings. Remote-control flags launch a second instance that hands the command to the running one and exits.

Example for Wayland compositors or window managers:

```bash
ghostwriter --toggle-transcription
```

Environment variables: `GHOSTWRITER_DISABLE_UPDATER=1` disables the updater, `GHOSTWRITER_NO_GTK_LAYER_SHELL=1` disables the GTK layer shell overlay on Linux, `GHOSTWRITER_KEEP_VULKAN_IMPLICIT_LAYERS=1` keeps implicit Vulkan layers on Windows.

## Troubleshooting

**Model downloads fail with 401 or 403.** The Hugging Face token is missing, expired or lacks read access. Open Settings, Models, paste a valid token and press Test.

**Shortcuts stop working on macOS.** Another app may have enabled Secure Input (password fields, Terminal's Secure Keyboard Entry). Quit that app or turn the setting off. Also confirm Ghostwriter has Accessibility permission.

**Microphone is silent.** Grant microphone access in the system privacy settings and pick the right input device in Settings.

**Previous clipboard content is pasted instead of the transcription.** Switch the paste method in Settings, or enable the clipboard restore delay.

**Manual model install.** Place model files in the `models` folder inside the data folder above, then restart the app.

**Linux.** Pasting and global shortcuts vary by desktop environment. On Wayland use `ydotool` for typing and the Native keyboard backend, or bind your compositor shortcut to `ghostwriter --toggle-transcription`. Global shortcut capture on the Native backend requires membership in the `input` group.

## License

MIT, see [LICENSE](LICENSE).
