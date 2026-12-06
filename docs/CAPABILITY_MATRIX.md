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
| Widget engine, 72-widget catalogue | Done: polling engine, real CPU/RAM/uptime/network/battery/disk providers; most catalogue entries await providers | `aether-widgets`, `aether-platform::sysinfo` |
| Ambient snapshot mode | Done: `--surface dock\|notch\|widgets\|all` | `aether-shell` |
| Task manager: process tree, CPU graph, guarded end-task | Done: model + Win32/`proc` providers + painted sheet; Windows runtime unverified | `aether-processes`, `aether-platform::process_list` |
| Window manager: snap layouts, workspaces, edge gestures | Done: model + `SetWindowPos` apply + painted overlay | `aether-wm`, `aether-platform::wm` |
| Settings and profiles | Done: validated preview bound to config, profiles, painted sheet; control centre not built | `aether-settings` |
| Fuzzy app/file search, history, favourites, aliases | Done | `aether-indexer`, `aether-core` |
| Inline calculator + unit/temperature conversion | Done | `aether-launcher::math` |
| System commands with confirmation | Done (commands) | `aether-launcher::actions` |
| Atlas file copy/move/rename/delete, conflicts, progress, undo | Done (engine) | `aether-files` |
| Task manager (process tree, performance) | Phase 4 | — |
| Window manager, snap layouts, workspaces | Phase 4 | — |
| Dock / dynamic notch / 72 widgets | Phase 3 | — |
| Control centre, profiles, settings UI | Phase 4 | tokens + config exist |
| Extension SDK and sandboxed host | Phase 5 | `aether-ext`: manifest validation, per-process host with timeouts, `run_commands` gate |
| Automation triggers/actions | Phase 5 | `aether-automation`: 5 triggers, 4 actions, cooldown, bounded history |
| Installer, updater, signing, SBOM/checksums | Phase 5 | Inno Setup template, deterministic CycloneDX SBOM, `aether-sums` in `scripts/build.ps1` and CI; signing needs a certificate |
| 8 MB executable target | Not measured; release profile is size-tuned (`lto`, `opt-level="s"`, strip) | `Cargo.toml` |

## Verification performed in this build

- `cargo test --workspace`: 158 tests across nine crates, 17 test binaries.
- `cargo clippy --workspace --all-targets -D warnings` and `cargo fmt --check` pass.
- `cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` passes (Windows code
  paths type-check; nothing links or runs here).
- WGSL validated with naga (`gpu-shader` tests) and shared uniform geometry tested.
- End-to-end: real folder indexed → rows in SQLite → typo query after process
  restart returns the real path → 1280×800 PNG written by the renderer.
- End-to-end UI: indexed temp tree + `--query re` renders query text, caret, selection highlight,
  four result rows, "5 results" footer and the key-hint bar at 1280×800.

## Not verified here

- Any Windows runtime behaviour (window, DWM, hotkey, ShellExecute, clipboard).
- GPU execution: this machine has no Vulkan/D3D driver, so the GPU path was
  compiled and its shader validated but not run; snapshots use the CPU reference.
- Visual quality of the snapshot beyond measured properties (edge/centre
  luminance, refraction displacement); pixel-level design review needs a monitor.
