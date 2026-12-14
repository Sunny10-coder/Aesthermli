## What changed

<!-- One short paragraph. Name the crate. -->

## Why

<!-- The bug, the missing caller, or the doc that disagreed with the code. -->

## How to test

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] Headless snapshot, if a surface changed: `cargo run -p aether-shell -- --data target/demo-profile --snapshot target/demo-surface.png --width 1280 --height 800`

Windows-only (hotkey, tray, `--smoke`, installer): say whether you ran it.

## Destructive paths

- [ ] This does not add or relax shutdown, restart, delete, or `run_commands`.
- [ ] If it does: the confirmation flag in `aether-launcher`, the root check in `aether-files`, or the capability gate in `aether-ext` still applies. Describe it.

## Docs

- [ ] README usage matches the flags `aether-shell --help` prints.
- [ ] No new claim that a crate is wired into the shell unless `aether-shell/Cargo.toml` depends on it.
