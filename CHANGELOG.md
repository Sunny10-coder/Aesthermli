# Changelog

The version number is the workspace `version` in `Cargo.toml`. This repository has no git tags and no GitHub Releases. Dates are the day the tree looked like this, not a published release date.

## 0.1.0 — 2026-12-09

A native Rust desktop suite (`aether-shell`) aimed at Windows, with Linux tests and headless PNG snapshots.

- Summonable glass launcher (default hotkey `Alt+Space`) with a query field, result list, and focus-loss dismissal.
- SQLite index of folders and installed apps, fuzzy search, favourites, aliases, and frecency history.
- Inline arithmetic and unit/temperature conversion in a hand-written parser.
- System commands, with confirmation required before shutdown or restart.
- Twelve glass materials, one WGSL shader, a wgpu pass, and a CPU/GDI fallback when the GPU surface will not present.
- Dock and notch windows. Dock clicks focus, minimise, or launch. The notch card can browse files, end a process on a second click, or cycle the material.
- Widget polling engine and a 72-entry catalogue. Twelve entries are assigned a metric. CPU, memory, uptime, process count, battery, and network have providers. Disk and clock are implemented on Windows only. Local IP returns unavailable on Windows and Linux. The other sixty entries have no metric.
- Process-tree model, snap-layout model, and settings profiles. Snap layouts can be painted with `--surface snap`. The shell does not yet call `wm::apply` to move live windows.
- `aether.toml` with validation and atomic save, portable `--data` profiles, and a diagnostics log.
- Windows tray menu (show, open log, quit), `--smoke` first-frame report, Inno Setup script, CycloneDX SBOM (`scripts/sbom.py`), and `aether-sums` checksums. CI builds these on `windows-latest`. The installer is unsigned.
- Library crates that are tested but not linked by `aether-shell`: file copy/move/rename/delete (`aether-files`), the out-of-process extension host (`aether-ext`, sample at `extensions/sample-ping`), and the automation rule engine (`aether-automation`).
