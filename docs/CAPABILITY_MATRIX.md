# Capability matrix

Status is about this repository right now, not the ambition in `PLAN.md`.

| Capability from the brief | Status | Where |
|---|---|---|
| Native Rust desktop core, no Electron/WebView2 | Done | workspace |
| Single glass renderer, 12 named materials | Done | `aether-glass` |
| Real refraction shader + fallback | Done: shader, DWM acrylic fallback, Windows.Graphics.Capture backdrop; Windows runtime unverified | `aether-glass`, `aether-platform::capture` |
| Global Alt+Space launcher | Done: Win32 `RegisterHotKey` thread + winit panel, cross-compiled; Windows runtime unverified | `aether-platform`, `aether-shell::window` |
| Text entry and result list | Done: native layout (wrap/ellipsis/caret), list, key→effect state machine, headless snapshot | `aether-ui`, `aether-renderer::{text,paint,ui}` |
| Smart dock (pins, running groups, focus, hide rules, magnification) | Done: model + Win32 window enumeration + painted snapshot; Windows runtime unverified | `aether-dock`, `aether-platform::windows_now`, `aether-renderer::surfaces` |
| Dynamic notch (spring morph, live activities) | Done: state machine and geometry spring + painted snapshot; media session not wired | `aether-notch`, `aether-renderer::surfaces` |
| Widget engine, 72-widget catalogue | Polling engine. Twelve entries are assigned a metric. CPU, memory, uptime, process count, battery, and network have providers. Disk and clock are Windows-only. Local IP returns unavailable on both platforms. The other 60 entries have `metric: None` | `aether-widgets`, `aether-platform::sysinfo` |
| Ambient snapshot mode | Done: `--surface dock\|notch\|widgets\|all\|tasks\|snap\|settings` | `aether-shell` |
| Task manager: process tree, CPU graph, guarded end-task | Done: model + Win32/`proc` providers + painted sheet; Windows runtime unverified | `aether-processes`, `aether-platform::process_list` |
| Window manager: snap layouts, workspaces, edge gestures | Model + painted overlay. `wm::apply` (`SetWindowPos`) has no caller in the shell | `aether-wm`, `aether-platform::wm` |
| Settings and profiles | Done: validated preview bound to config, profiles, painted sheet; control centre not built | `aether-settings` |
| Fuzzy app/file search, history, favourites, aliases | Done | `aether-indexer`, `aether-core` |
| Inline calculator + unit/temperature conversion | Done | `aether-launcher::math` |
| System commands with confirmation | Done (commands) | `aether-launcher::actions` |
| Atlas file copy/move/rename/delete, conflicts, progress, undo | Engine tested; `aether-shell` does not depend on it | `aether-files` |
| Snap layouts applied to live windows | Model and painted overlay only | `aether-wm`; `aether_platform::wm::apply` has no caller in `aether-shell` |
| Control centre UI | Not built | `SystemCommand::ControlCentre` is a launcher keyword; no control-centre surface |
| Notch media session | Not wired | `ActivityKind::Media` exists; the shell's notch shows an index count |
| Widgets with no working provider | 60 entries have `metric: None`. Of the 12 assigned metrics, local IP is unavailable everywhere, and disk and clock are unavailable on Linux | `catalog()` and `aether-platform::sysinfo` |
| Extension SDK and sandboxed host | Library and sample only; `aether-shell` does not depend on it | `aether-ext`: manifest validation, per-process host with timeouts, `run_commands` gate; `extensions/sample-ping` |
| Automation triggers/actions | Library only; no caller outside the crate | `aether-automation`: 5 triggers, 4 actions, cooldown, bounded history |
| Installer, updater, signing, SBOM/checksums | Installer script, SBOM, and checksums. No updater binary. Unsigned | Inno Setup template, CycloneDX SBOM, `aether-sums` in `scripts/build.ps1` and CI |
| 8 MB executable target | Not measured; release profile is size-tuned (`lto`, `opt-level="s"`, strip) | `Cargo.toml` |

## Verification performed in this build

Counted on 2026-12-14 with Rust 1.100.1, from a clean `cargo test --workspace` in this tree:

- 267 tests passed, 0 failed (unit tests, integration tests, and doc-test harnesses).
- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` passed in that same environment.

Older notes in this file mentioned 158 tests across nine crates. That was before the dock, notch, widget, process, window-manager, settings, extension, and automation crates.

`cargo check --target x86_64-pc-windows-gnu` was not re-run here. [DEVELOPMENT-STATUS.md](../DEVELOPMENT-STATUS.md) records an earlier pass.

Tests in this suite also cover:

- WGSL validated with naga (`gpu-shader` tests) and shared uniform geometry.
- An indexed folder written to SQLite, then found again by a typo query, and a 1280×800 PNG from the renderer.
- A headless UI frame for `--query re` (query text, caret, selection, result rows, footer).

## Not verified here

- Any Windows runtime behaviour (window, DWM, hotkey, ShellExecute, clipboard).
- GPU execution of the shader on a real adapter. The shader is validated with naga. Snapshots use the CPU reference path when no adapter is available.
- Visual quality of the snapshot beyond measured properties (edge/centre
  luminance, refraction displacement); pixel-level design review needs a monitor.
