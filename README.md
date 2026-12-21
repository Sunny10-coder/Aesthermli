# AETHER OS

[![CI](https://img.shields.io/github/actions/workflow/status/Sunny10-coder/Aesthermli/ci.yml?branch=main)](https://github.com/Sunny10-coder/Aesthermli/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/github/license/Sunny10-coder/Aesthermli)](LICENSE)

AETHER OS is a native desktop suite written in Rust. Press a hotkey, type, and launch an app, open a file, or get a calculator answer. The same program draws a glass launcher, a dock, and a notch on the Windows desktop. It does not use Electron, WebView2, or Tauri.

It is for people who drive Windows from the keyboard and want that launcher to stay on the machine: the index, history, and preferences live in a local SQLite file and a TOML config. Linux can build the workspace, run the tests, and write headless PNG snapshots. The window, hotkey, tray, and installer are Windows code paths.

## Features

These are in the `aether-shell` binary today:

- **Launcher.** A borderless, always-on-top panel. The default hotkey is `Alt+Space` (`hotkey` under `[general]` in `aether.toml`). Typing filters the index. `Enter` runs the selection. `Esc` clears, then dismisses. Focus loss hides the panel.
- **Index and search.** Folders are crawled into SQLite with exclusions, batching, and cancellation. Installed apps come from the Windows Start Menu (`.lnk`, `.exe`) or XDG `.desktop` files. Search is fuzzy (typos and abbreviations) and ranks with favourites and frecency.
- **Inline answers.** A hand-written parser does arithmetic (`2 + 3 * 4`, `15% of 240`, `= sqrt(144)`) and unit conversion (`10 km to mi`, `100 c to f`, `2 gb in mb`). Nothing is passed to `eval`.
- **Commands.** `shutdown`, `restart`, `sleep`, `lock`, `task manager`, `settings`, and `control centre`, plus aliases. Shutdown and restart stay behind a confirmation flag in `aether-launcher`.
- **Glass.** Twelve material presets, one WGSL shader, and a wgpu pass (Direct3D 12 on Windows). If the GPU surface will not present, the shell falls back to a CPU reference image and, on Windows, GDI.
- **Dock and notch.** Two extra always-on-top windows. Dock clicks focus, minimise, or launch the app behind a tile. The notch card browses a directory, shows the process table (a second click ends a process), or cycles the glass material.
- **Widgets.** A polling engine over a 72-entry catalogue. Twelve entries are assigned a metric. CPU, memory, uptime, process count, battery, and network have providers on Linux (`/proc`, `/sys`) and on Windows. Disk and clock have Windows providers only; on Linux they return unavailable. Local IP is assigned but `sysinfo` returns unavailable on both platforms (`adapter enumeration not wired`). The other sixty entries have no metric: they render an em dash and are never sampled.
- **Snapshots and smoke.** `--snapshot` writes a PNG with no window. `--smoke <file>` opens the window, presents one frame, writes the report, and exits. CI runs both.
- **Tray, on Windows.** Show AETHER, open the diagnostics log, quit.
- **Profile.** `aether.toml` (defaults, validation, atomic save) and `aether.db` (apps, files, favourites, aliases, history, file-op journal). `--data <dir>` keeps both under that folder (`config/` and `data/`).

These crates are implemented and tested, and **the shell does not link them**:

- `aether-files` — copy, move, rename, and delete, with conflict policy, cancellation, and an undo journal. Delete is permanent and refuses filesystem roots.
- `aether-ext` — extension manifests and an out-of-process plugin host (timeout, 1 MiB output cap, `run_commands` gated). `extensions/sample-ping` is the reference plugin. The separate `aether-sums` binary writes and checks `SHA256SUMS` files; CI and `scripts/build.ps1` call it.
- `aether-automation` — a pure rules engine (five trigger kinds, four action kinds, cooldown, bounded history). No crate outside it calls it.

`aether-shell` does depend on `aether-wm`, and the renderer paints a snap overlay (`--surface snap`) from `SnapLayout`. What is missing is applying a layout to live windows: `aether_platform::wm::apply` has no caller in the shell. Dock focus and minimise do call `wm::focus` and `wm::set_minimized`.

There is no control-centre window. `control centre` is only a launcher keyword. There is no auto-updater. The Inno Setup script does not sign the installer.

## Tech stack

| Piece | Choice |
|---|---|
| Language | Rust 2021 (`edition = "2021"` in `Cargo.toml`) |
| Workspace | 17 crates, one app binary (`aether-shell`) and `aether-sums` |
| UI | `winit` 0.30, no UI toolkit. Text layout is in `aether-ui` |
| GPU | `wgpu` 22, WGSL validated with naga |
| Store | SQLite through `rusqlite` 0.32 with the `bundled` feature |
| Config | TOML (`toml` 0.8, `serde`) |
| Windows | `windows` crate in `aether-platform` (hotkey, capture, DWM, tray, process list) |
| Installer | Inno Setup 6 script at `scripts/aether.iss` |
| CI | GitHub Actions: `.github/workflows/ci.yml` |

Workspace version: **0.1.0**.

## Prerequisites

- Rust stable. CI installs stable with `dtolnay/rust-toolchain` and the `rustfmt` and `clippy` components. `docs/INSTALL.md` asks for 1.80 or newer.
- A C compiler and linker. `rusqlite` builds SQLite from C. On Windows that is the MSVC toolchain plus Visual Studio Build Tools ("Desktop development with C++"). On Linux, `gcc` is enough.
- Windows 10 1809 or newer for the shell. `docs/INSTALL.md` asks for Windows 11 22H2 for the acrylic backdrop, and Windows 10 2004 or newer for `Windows.Graphics.Capture`. Older builds keep the procedural backdrop.
- No WebView2, .NET, or Node.

## Install, build, and run

From a clone:

```bash
cargo test --workspace
cargo run -p aether-shell
cargo run -p aether-shell -- --index ~/Downloads --query report
cargo run -p aether-shell -- --snapshot surface.png --width 1280 --height 800
```

The checks CI runs on Ubuntu and Windows:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p aether-shell -- --data target/demo-profile --snapshot target/demo-surface.png --width 1280 --height 800
```

Windows release binary, matching the `windows-package` job and `scripts/build.ps1`:

```powershell
cargo build --release -p aether-shell
# binary: target\release\aether-shell.exe
# build.ps1 copies it to dist\AETHER.exe, then writes SHA256SUMS.txt and an SBOM
powershell -File scripts\build.ps1
```

The CI job also compiles `scripts/aether.iss` with Inno Setup 6:

```powershell
choco install innosetup --no-progress -y
# AppVersion is read from Cargo.toml (0.1.0)
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" /DAppVersion=0.1.0 /DSourceDir="$PWD\dist" scripts\aether.iss
```

Check a checksum with the same tool CI uses:

```bash
cargo run --release -q -p aether-ext --bin aether-sums -- verify dist/SHA256SUMS.txt dist/AETHER.exe
```

Profile paths come from `Paths::resolve()` in `aether-core`:

| | Windows | Linux |
|---|---|---|
| Config | `%APPDATA%\Aether\aether.toml` | `$XDG_CONFIG_HOME/Aether/aether.toml` (default `~/.config/Aether/`) |
| Database | `%APPDATA%\Aether\aether.db` | `$XDG_DATA_HOME/Aether/aether.db` (default `~/.local/share/Aether/`) |
| Log | `%APPDATA%\Aether\logs\aether.log` | `$XDG_DATA_HOME/Aether/logs/aether.log` (default `~/.local/share/Aether/logs/aether.log`) |

Portable mode: `aether-shell --data D:\Aether` reads and writes `D:\Aether\config` and `D:\Aether\data`.

## Usage

```text
aether-shell                                  open the window
aether-shell --window                         same, explicitly
aether-shell --snapshot <file.png>            render the launcher
    [--material liquid_glass] [--width N] [--height N]
aether-shell --index <dir> [--index <dir>]    index folders
aether-shell --query <text>                   one launcher query
aether-shell --activate                       open the first result
aether-shell --surface <what> --snapshot <f>  dock | notch | widgets | all | tasks | snap | settings
aether-shell --pin <exe>                      extra dock pin on a dock snapshot
aether-shell --data <dir>                     portable profile
aether-shell --smoke <file>                   one frame, then exit
```

Material ids (from `MaterialId` in `aether-glass`): `crystal_clear`, `liquid_glass`, `frosted_glass`, `dark_obsidian`, `graphite`, `aurora`, `pearl_white`, `midnight_blue`, `titanium`, `transparent_minimal`, `cyber_glass`, `custom`.

| Keys | Result |
|---|---|
| `Alt+Space` | Toggle the panel (or the chord in `aether.toml`) |
| `Esc` | Clear the query, then dismiss |
| `Enter` | Run the selection, copy an inline answer, or confirm a destructive command |
| `↑` `↓` `PgUp` `PgDn` | Move the selection |
| `←` `→` `Home` `End` `Ctrl+←` `Ctrl+→` | Move the caret |
| Click elsewhere | Focus loss dismisses the panel |

More query examples are in [docs/SHORTCUTS.md](docs/SHORTCUTS.md).

## Design

Tokens live in `crates/aether-core/src/tokens.rs`: stage `#06080D`, raised glass white at 12% alpha, text `#EDF2F8`, muted `#9AA6B8`, accent `#6FD3FF`, danger `#FF7A7A`, success `#6FE5B0`, radii 22 and 10, a 4 px spacing unit. The token tests require text-on-stage contrast above 15:1. `has_legible_text` requires text at 4.5:1 and muted text at 3:1.

```text
crates/aether-core        config, SQLite, tokens, diagnostics
crates/aether-glass       12 materials, optics, WGSL, CPU rasterizer
crates/aether-indexer     app discovery, filesystem crawl, fuzzy search
crates/aether-launcher    query routing, maths, commands
crates/aether-files       copy/move/rename/delete (not linked by the shell)
crates/aether-ui          query field, text layout, result list, key handling
crates/aether-renderer    wgpu pass, text and UI overlay, PNG snapshots
crates/aether-platform    Windows APIs and Unix fallbacks
crates/aether-dock        pins, running groups, magnification, hide rules
crates/aether-notch       Minimal/Compact/Dual/Expanded spring morph
crates/aether-widgets     72-entry catalogue and polling engine
crates/aether-processes   process tree, CPU history, two-step end-task
crates/aether-wm          snap layouts, workspaces, edge gestures
crates/aether-settings    glass preview and named profiles
crates/aether-ext         plugin host and aether-sums
crates/aether-automation  trigger/action rules (not linked by the shell)
crates/aether-shell       the binary
```

## Roadmap

1. Call `aether-files` from the launcher so copy, move, rename, and delete are reachable, still using the conflict policy and the root check.
2. Load `aether-ext` from the shell, using the existing timeout and capability gate, starting from `extensions/sample-ping`.
3. Feed launcher, file, and process events into `aether-automation` and run the actions it returns.
4. Give catalogue widgets that have `metric: None` a real provider, or drop them from the painted board. Wire a notch media activity (`ActivityKind::Media` has no caller in the shell).
5. Call `aether_platform::wm::apply` from the shell so a snap layout moves real windows, and sign `scripts/aether.iss` (the script has no certificate today).

Longer phase notes are in [PLAN.md](PLAN.md). What has actually been run is in [DEVELOPMENT-STATUS.md](DEVELOPMENT-STATUS.md).

## Honest limits

- The latest `windows-package` job on `main` fails at the first-frame smoke step. The Ubuntu and Windows `cargo test` jobs in that same run passed. See [Actions](https://github.com/Sunny10-coder/Aesthermli/actions/workflows/ci.yml).
- Interactive behaviour on a physical Windows machine (hotkey timing, multi-monitor placement, DWM blur, dock hit targets) is not something CI can prove. `--smoke` only checks that a frame was presented.
- Builds are unsigned. SmartScreen will warn on a downloaded installer.
- Most of the 72-widget catalogue has no data source. Local IP is unavailable on both platforms, and disk and clock are unavailable on Linux. The notch does not show a media session.
- `docs/CAPABILITY_MATRIX.md` records an older Windows cross-check. This environment re-ran `cargo test --workspace` (267 passed, 0 failed), `cargo fmt --all --check`, and `cargo clippy --workspace --all-targets -- -D warnings` on Rust 1.100.1. It did not re-run the Windows cross compile.

## Contributing

Setup, branches, tests, and review are in [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE). Copyright (c) 2026 AETHER OS contributors.

## Security

Supported versions and private vulnerability reports: [SECURITY.md](SECURITY.md). Local threat notes: [docs/SECURITY.md](docs/SECURITY.md).
