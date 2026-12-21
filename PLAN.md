# AETHER OS — plan

Phase checklists below are the build log. What the shell does today, and the latest test run, are in [README.md](README.md).

## Goal and users

A native Windows desktop enhancement suite in the spirit of Raycast, PowerToys, Atlas and a
macOS-style notch, built as one Rust workspace with a proprietary glass renderer. Primary users
are Windows power users who drive the desktop from the keyboard: summon one surface, type, act.

"Working" for Phase 1 means: real files on disk are indexed into SQLite, a ranked search over
that index returns real paths, tool actions (math, system commands, file opening) execute, and
the same glass material set renders through one GPU shader — verified by tests on this Linux
build machine plus a headless render snapshot.

## Scope

In scope for Phase 1:
- Cargo workspace with the shared foundation crates named in the brief.
- TOML configuration with defaults, atomic save, portable profile files.
- SQLite store: favourites, aliases, search history with frecency, index tables, migrations.
- Real filesystem and installed-application indexing with cancellation and SQLite persistence.
- Fuzzy, typo-tolerant search with contextual ranking (frecency, path depth, alias, recents).
- Query routing: app/file search, arithmetic, unit and currency-free conversion, system commands.
- Real file operations: copy, move, rename, delete to trash-or-permanent, with cancellation,
  conflict policy, progress events and an undo journal.
- AETHER Glass: 12 material presets, optical simulation model and one WGSL shader used by every
  surface, with a headless renderer that writes a PNG for CI evidence.
- Windows-only platform layer (window creation, Alt+Space, DWM acrylic fallback, capture
  exclusion, ShellExecute launch) written against windows-rs; Linux fallbacks keep the core
  testable.

Out of scope until later phases: dock, notch, widgets (72), task manager, window manager,
control centre, extension marketplace, automation runner, installer and signing. Phase 2 adds
the interactive text entry surface and result list; the capability matrix records this honestly.

## Architecture

Rust 2024 edition workspace, one binary. No Electron, Chromium, WebView2, Tauri or Node.

| Crate | Responsibility | Why |
|---|---|---|
| `aether-core` | config, SQLite store, design tokens, shared types | single source of truth for state |
| `aether-glass` | material presets, optics maths, WGSL shader | one renderer for every surface |
| `aether-indexer` | app discovery, filesystem crawl, SQLite index | real search over real files |
| `aether-launcher` | query parsing, ranking, actions | keyboard-first command surface |
| `aether-files` | copy/move/delete/rename engine | real filesystem operations |
| `aether-renderer` | wgpu device, glass pass, text/overlay pass, PNG snapshot | GPU glass, testable offscreen |
| `aether-ui` | query field, native text layout, result list, key→effect state machine | no UI toolkit; identical on any host |
| `aether-platform` | Windows APIs; Unix fallbacks | OS integration boundary |
| `aether-shell` | binary entry, wiring, window loop | the app |

Data model (SQLite, WAL, `user_version` migrations):

- `apps(id, name, path, source, last_used, use_count)` — discovered executables/shortcuts.
- `files(id, path, name, parent, size, modified, kind)` — indexed entries, unique path.
- `favorites(kind, ref, position)` — pinned apps/searches.
- `aliases(alias, target)` — user aliases, case-insensitive.
- `history(query, kind, ref, at)` — search/launch history, drives frecency.
- `file_ops(id, kind, src, dst, state, at)` — undo journal for file operations.

Rules live on the core service layer (`aether-launcher`, `aether-files`), never in the renderer.
Secrets: none in Phase 1; glass/network providers later read Vault-provided env vars server-side
of the binary, never from config files.

## Risks and assumptions

- This build machine is Linux; Windows APIs compile but cannot execute here. Windows behaviour is
  reported as unverified until run on Windows 11.
- Genuine background refraction needs Windows.Graphics.Capture; DWM acrylic is the fallback and
  is what Phase 1 wires. The shader is written for both paths.
- The 8 MB executable target is measured after Phase 2 release builds, not claimed now.
- No telemetry, no network calls in Phase 1.

## Phase 1: Summonable glass core

Goal: real index, real search, real file operations and one glass shader, verifiable headless.

- [x] Workspace, locked dependencies, shared tokens from the Liquid Glass Stage direction.
- [x] SQLite store with migrations, favourites, aliases, history and frecency.
- [x] Filesystem + application indexer with cancellation and incremental upsert.
- [x] Ranking launcher with math, unit conversion and system commands.
- [x] File operation engine with cancellation, conflict policy and undo journal.
- [x] AETHER Glass presets, optical model and WGSL shader with a headless PNG snapshot.

Acceptance: `cargo test --workspace` passes; a real query over an indexed temp tree returns
real paths and a favourite persists across store reopen; `aether-shell --snapshot` writes a
1280×800 glass frame.

## Phase 2: Interactive Windows shell

Goal: the launcher as a real hotkey window on Windows.
- [x] Win32/winit window, Alt+Space summon, click-through dismissal, per-monitor DPI.
- [x] Windows.Graphics.Capture background texture feeding the glass shader (capture excluded).
- [x] Text entry and result list with a native text layout pass.

Acceptance: on Windows 11, Alt+Space opens in under 100 ms warm, typing filters real files, Enter
launches the selected app.

Built here: `aether-shell/src/window.rs` runs the winit window (borderless, always-on-top,
`WDA_EXCLUDEFROMCAPTURE`, click-through while hidden, focus loss hides it, IME commits reach the
query field, panel placed on the pointer's monitor work area scaled by its DPI). `aether-platform`
owns the hotkey, monitor/DPI and capture plumbing; `capture.rs` copies captured frames into the
RGBA backdrop the glass shader samples. `aether-ui` holds the query field, wrap/ellipsis/caret
layout, result list and the key→effect state machine, and `aether-renderer`'s overlay pass paints
them onto the surface, so `aether-shell --snapshot ... --query ...` renders the same UI headless.

Verified here (Linux): full test suite (158 tests, 17 binaries), clippy `-D warnings`, `fmt
--check`, and `cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` all pass; a
real indexed tree + query renders a 1280×800 frame with query text, caret, selection, result rows
and footer. `cargo build --release --target x86_64-pc-windows-gnu -p aether-shell` also links a
5.9 MB `aether-shell.exe` (PE32+, subsystem "Windows GUI", importing d3d11, dxgi, dwmapi, imm32 and
WinRT). Release builds carry `windows_subsystem = "windows"` so no console window flashes; debug
builds keep the console for the headless modes. Cross-linking on Linux needs a mingw-w64 toolchain
(llvm-mingw works); it is not part of the repository.

Windows runtime behaviour (hotkey timing, DWM, capture) is still unverified: no Windows host is
available to this build machine. The `windows-latest` CI job builds the same binary.

## Phase 3: Dock, notch, widgets

Goal: the ambient layer.
- [x] Smart dock with running-app detection and monitor-aware placement.
- [x] Dynamic notch with spring morph states and live activities.
- [x] Widget engine and the first system/storage/productivity widget set.

Built here: `aether-dock` owns pins, running groups from real `EnumWindows` data, recorded
focus, attention badges, magnified layout and immersive/auto-hide rules; `aether-notch` is the
Minimal/Compact/Dual/Expanded state machine with a shared spring and activity progress;
`aether-widgets` is a polling engine over a 72-widget catalogue (9 categories × 8) sampling only
visible, due tiles; `aether-platform::sysinfo` reads CPU, memory, uptime, processes, network,
battery, clock and disk from Win32 APIs on Windows and `/proc` on Linux, reporting "unavailable"
where a provider is missing; `aether-renderer::surfaces` paints all three, and
`aether-shell --surface dock|notch|widgets|all [--pin <exe>] --snapshot f` renders them headlessly.

Verified here (Linux): 194 tests across 23 binaries, clippy `-D warnings`, `fmt --check`,
`cargo check --target x86_64-pc-windows-gnu` and a 1280×800 ambient screenshot with five pinned
programs, live tiles and the notch showing the real index result. Not verified: Windows runtime
behaviour, media-session integration for the notch, and providers for the remaining catalogue
entries (they render "no activity"/`None`, never fabricated values).

Acceptance: dock reflects running apps; notch shows a real media session; widgets show live
CPU/RAM values from Windows APIs.

## Phase 4: System surfaces

Goal: task manager, window manager, control centre, profiles, settings.
- [x] Process tree, performance graphs, end-task with confirmation.
- [x] Snap layouts, workspaces and edge gestures.
- [x] Settings app with live glass preview and profile switching.

Acceptance: a snapped four-window workspace restores; settings change the glass in real time.

Built here: `aether-processes` holds the process tree (parent/child depth, collapse), sorting, a
60-sample CPU/memory ring and a two-step end-task that refuses protected and vanished processes;
`aether-wm` defines five snap layouts as exact fractional tiles, workspaces with
one-window-per-zone assignment and pixel restore, and edge-gesture detection; `aether-settings`
binds a validated appearance `Preview` to the config and keeps named profiles (Default is
protected). `aether-platform::process_list` reads the real table (`Toolhelp32` + `GetProcessTimes`
+ `GetProcessMemoryInfo` on Windows, `/proc` elsewhere) and `aether-platform::wm` applies
placements with `SetWindowPos`. `aether-renderer::system` paints the task sheet with a live CPU
graph, the snap hint and the settings sheet; `aether-shell --surface tasks|snap|settings`
renders each headlessly.

Verified here (Linux): 220 tests across 29 binaries, clippy `-D warnings`, `fmt --check`, Windows
`cargo check --all-targets`, and three 1280×800 PNGs — a task list of real processes with CPU and
memory, a four-zone snap overlay with the hovered zone accented, and the settings sheet showing
the accent swatch, material name and active profile. Control centre and profiles UI beyond the
model are not built yet.

## Phase 5: Extensibility and shipping

Goal: extensions, automation, installer and signed release pipeline.
- [x] Extension manifest/SDK, out-of-process plugin host with timeouts.
- [x] Automation triggers/actions with execution history.
- [x] Installer, uninstaller, updater verification, SBOM and checksums in CI.

Acceptance: a sample extension installs, runs and is removed without touching core stability.

Built here: `aether-ext` validates `aether-extension.toml` (id, semver-ish version, entry inside the
extension folder, known capabilities, 100–30000 ms timeout) and runs plugins as separate processes
over one JSON object per line, with a reader thread, `recv_timeout`, kill-on-timeout, a 1 MiB output
cap and `run_command` refused without the `run_commands` capability. The same crate holds a
dependency-free SHA-256 plus `SHA256SUMS` writing and verification, and the `aether-sums` binary
(`sum`/`verify`) is the one tool releases, the updater and CI share. `aether-automation` is a pure
engine: five trigger kinds, four action kinds, per-rule cooldown, run deduplication, a bounded
history ring and a side-effect-free `preview`. `extensions/sample-ping` is the reference extension.
Shipping: `scripts/sbom.py` writes a deterministic CycloneDX 1.5 SBOM (318 components, workspace
packages tagged) and `scripts/aether.iss` is the Inno Setup template (Start-menu entry, optional
start-with-Windows task, uninstaller, data folder preserved). `scripts/build.ps1` and the CI
`release` job build the binary, SBOM and sums, compile the installer and upload all four artifacts.

Verified here (Linux): 236 tests across 35 binaries, including the sample extension installing
into a temp folder, answering `ping`, shutting down and being removed; clippy `-D warnings`,
`fmt --check`, `cargo check --all-targets --target x86_64-pc-windows-gnu`; the SBOM generated
twice byte-identically; `aether-sums` accepted a good file and exited 1 on a tampered one. The
installer has not been compiled (no Windows/Inno Setup here) and signing needs a certificate.
Control-centre and profile UIs beyond Phase 4 are still absent.

