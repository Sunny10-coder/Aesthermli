# AETHER OS

A native Windows desktop suite in Rust: a summonable liquid-glass launcher, a real
file index, an inline calculator and converter, file operations with undo, and one
GPU glass renderer shared by every surface. No Electron, no WebView2, no Tauri.

Built around the **Liquid Glass Stage** direction: a near-black stage (`#06080D`),
one translucent plane, a single cyan accent (`#6FD3FF`), 22 px corner radius, and a
shader where the panel's edge actually bends the wallpaper behind it.

## What is implemented (Phases 1–5)

| Area | Status | Proof |
|---|---|---|
| Task manager: process tree, CPU history, two-step end-task | Done | `aether-processes` tests, painted sheet |
| Window manager: snap layouts, workspaces, edge gestures | Done | `aether-wm` tests, painted overlay |
| Settings: validated glass preview, profiles | Done | `aether-settings` tests, painted sheet |
| Extensions: manifest SDK, out-of-process host, timeouts, sample | Done | `aether-ext` tests + end-to-end sample |
| Automation: five triggers, four actions, cooldown, history | Done | `aether-automation` tests |
| Shipping: installer template, SBOM, `SHA256SUMS`, CI release job | Written, not built here | `scripts/aether.iss`, `scripts/sbom.py`, `aether-sums` |
| Smart dock: pins, running groups, focus, attention, magnification, hide rules | Done | `aether-dock` tests, painted snapshot |
| Dynamic notch: Minimal/Compact/Dual/Expanded, spring morph, activities | Done | `aether-notch` tests, painted snapshot |
| Widget engine: 72-widget catalogue, visible/due polling, real metrics | Done | `aether-widgets` tests; Win32 + `/proc` providers |
| Ambient render + `--surface dock\|notch\|widgets\|all` | Done | `aether-renderer::surfaces` pixel tests |
| Config (`aether.toml`, defaults, atomic save, validation, portable mode) | Done | `aether-core` tests |
| SQLite store: apps, files, favourites, aliases, history, file-op journal | Done | `aether-core` tests |
| Real filesystem indexer with exclusions, batching, cancellation | Done | `aether-indexer` tests |
| Installed-app discovery (Start Menu / `.desktop`) | Done | parser tests |
| Fuzzy search with typos, abbreviations, favourites, frecency | Done | `aether-indexer` tests |
| Launcher: maths, unit/temperature conversion, commands, aliases | Done | `aether-launcher` tests |
| Copy/move/rename/delete with conflict policy, cancellation, undo | Done | `aether-files` tests |
| 12 glass materials, optical model, one WGSL shader | Done | shader validates with naga; reference render tests |
| wgpu renderer (Direct3D 12 on Windows) + CPU reference fallback | Done | `aether-renderer` tests |
| Text entry, native text layout, result list, key handling | Done | `aether-ui` tests; UI snapshot |
| Alt+Space window, click-through, focus dismissal, per-monitor DPI | Written, not run here | `cargo check --target x86_64-pc-windows-gnu` |
| Windows.Graphics.Capture backdrop into the glass shader | Written, not run here | same |
| Dock, notch, widgets, task manager, window manager | **Phase 3+** | see `PLAN.md` and `docs/CAPABILITY_MATRIX.md` |

The core is verified on Linux CI; Windows-only calls compile for Windows and are
covered by the Windows workflow, but this repository has not been executed on a
Windows 11 machine by the author of this build. Treat Windows runtime behaviour as
unverified until the workflow has run and a signed build is tested on hardware.

## Build and run

```bash
cargo test --workspace
cargo run -p aether-shell                                  # the Alt+Space panel
cargo run -p aether-shell -- --index ~/Downloads --query report
cargo run -p aether-shell -- --snapshot surface.png --width 1280 --height 800
```

Press `Alt+Space` to toggle the panel (change it with `hotkey = "Ctrl+Shift+K"` in
the `[general]` table of `aether.toml`), type to filter, `Enter` to run, `Esc` to
clear then dismiss. On Windows the same crate produces `aether-shell.exe`:

```powershell
cargo build --release -p aether-shell
.\target\release\aether-shell.exe --snapshot surface.png
```

Portable mode keeps config and data next to you: `--data D:\Aether`.

## Layout

```
crates/aether-core       config, SQLite store, design tokens
crates/aether-glass      materials, optics, WGSL shader, reference rasterizer
crates/aether-indexer    app discovery, filesystem crawl, fuzzy search
crates/aether-launcher   query routing, maths, ranking, actions
crates/aether-files      copy/move/rename/delete, conflicts, undo journal
crates/aether-renderer   wgpu glass pass, text and UI overlay, PNG snapshots
crates/aether-ui         query field, text layout, result list, key state machine
crates/aether-platform   OS boundary (Windows APIs, Unix fallbacks)
crates/aether-shell      binary entry point
```

## Design system

Tokens live in `crates/aether-core/src/tokens.rs`: stage `#06080D`, raised glass
`#FFFFFF12`, text `#EDF2F8` (17.9:1 on stage), muted `#9AA6B8`, accent `#6FD3FF`,
danger `#FF7A7A`, success `#6FE5B0`, radius 22/10, 4 px spacing scale, six type
steps, two shadow levels. Materials and the shader consume these values; nothing
hardcodes a second palette.

## Honest limits

- No Windows machine was available to this build: hotkey window, DWM acrylic and
  capture exclusion are implemented but runtime-unverified.
- No GPU driver exists on the build machine, so the GPU pass falls back to the CPU
  reference path; the shader itself is validated by naga, not executed here.
- Phase 2 ships the interactive Alt+Space panel: window, text entry, result list
  and live capture backdrop. The dock, notch, 72 widgets, task manager and window
  manager are planned, not present. The panel has never run on Windows here, so
  hotkey timing, DWM compositing and capture behaviour are unverified at runtime.
- Builds are unsigned, and the Inno Setup installer (`scripts/aether.iss`) has not
  been compiled here because no Windows host or Inno Setup is available. CI builds
  it on `windows-latest`; signing needs a certificate. See `docs/SECURITY.md`
  before distribution.
