# AETHER OS — development status

Last updated: 2026-12-07. A later `cargo test --workspace` on 2026-12-14 (Rust 1.100.1) passed 267 tests and failed 0. The table below is the 2026-12-07 run. "Verified" means the command was run on this tree and passed.

## Verified on Linux (headless)

| Area | Command | Result |
| --- | --- | --- |
| Format | `cargo fmt --all --check` | clean |
| Lints | `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| Tests | `cargo test --workspace` | 266 passed, 0 failed, 35 test binaries |
| Windows lints | `cargo clippy --target x86_64-pc-windows-gnu -p aether-platform -p aether-shell --all-targets -- -D warnings` | clean |
| Windows type check | `cargo check --target x86_64-pc-windows-gnu -p aether-shell` | clean (llvm-mingw toolchain, not MSVC) |
| Windows release link | `cargo build --release --target x86_64-pc-windows-gnu -p aether-shell` | `aether-shell.exe`, 6.2 MB |
| Surface render | `cargo run -p aether-shell -- --snapshot target/demo-surface.png --width 1280 --height 800` | PNG written |

The headless paths — query state machine, layout, glass reference renderer,
indexer, dock, notch, widgets, process table, window manager, extensions,
automation, and the desktop layer's plan/hit-testing — are covered by the tests
above.

## Desktop layer

The dock and the notch card are two separate always-on-top windows, not drawings
inside the launcher panel:

- `crates/aether-shell/src/desktop.rs` creates both windows, gives each its own
  glass presenter, and routes pointer input by window id.
- `crates/aether-shell/src/ambient.rs` holds the model: the dock merges the live
  window list (`Toolhelp`/`EnumWindows` on Windows) with AETHER's own Files,
  Tasks and Settings tiles, and the notch card shows the polled widget board or
  the open pane.
- A dock click is turned into real work: `wm::focus`/`wm::set_minimized` for the
  windows of that app, `aether_platform::launch` for a pinned app.
- Files lists a real directory and opens or descends on a click; Tasks shows the
  live process table and ends a process on the second click
  (`process_list::terminate`); Settings cycles the material.
- `--smoke` now reports whether the desktop windows presented a frame, and CI
  requires `desktop=presented` rather than accepting the panel alone.

## Verified by CI (GitHub-hosted windows-latest)

These run automatically; they are not interactive desktop checks.

- `cargo test --workspace` and `cargo build --release -p aether-shell` on Windows.
- `AETHER.exe --smoke <file>`: creates the native window, presents one frame
  (GPU, or the GDI fallback) and writes `first frame after N ms (<backend>)`.
  A timeout or non-zero exit fails the job.
- Inno Setup installer build, silent install to a temporary directory,
  first-frame smoke from the installed binary, silent uninstall, and a check
  that the installed executable is gone.
- SBOM (`scripts/sbom.py`) and SHA-256 sums for every shipped file.
- Artifacts are kept for 7 days.

## Not verified

- Interactive desktop behaviour on real Windows hardware: global hotkey
  registration, tray menu interaction, focus stealing, multi-monitor placement,
  DWM blur/refraction on a real GPU, and how the dock strip and notch card look
  and respond to a real mouse. CI can prove both desktop windows presented a
  frame; it cannot prove the arrangement looked right or that a click landed
  where it appeared to.
- The GDI fallback path is compiled and exercised only when the GPU surface
  fails; its visual result (no blur, solid glass tint) has not been reviewed on
  a device without a graphics adapter.
- MSVC builds. The Windows checks here use the GNU target because this machine
  cross-links with llvm-mingw; CI uses the default MSVC toolchain.
- Installer signing. `scripts/aether.iss` has no certificate configured, so
  SmartScreen will warn on a downloaded installer.

## Differences from the original brief

- `sha2` replaces the in-crate SHA-256 for checksums.
- Plugin requests have a configurable timeout; the host runs out of process.
- Quarters is the default snap layout.
- The process list keeps 60 samples at 1 Hz by default; the interval is
  configurable.
- The shell opens its window on startup, with a tray icon (Show, Open log, Quit)
  and a configurable hotkey.
- Diagnostics are appended to `<profile>/logs/aether.log`.

## How to reproduce the local checks

```sh
export RUSTUP_HOME=/vercel/sandbox/rustup   # Linux workspace only
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
