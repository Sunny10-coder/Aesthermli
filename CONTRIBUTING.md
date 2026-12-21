# Contributing to AETHER OS

AETHER OS is a Rust workspace. The app binary is `aether-shell`. Changes should keep the headless paths testable on Linux: indexing, queries, layout, and PNG snapshots do not need Windows.

## Setup

1. Install Rust stable, plus `rustfmt` and `clippy`. CI uses `dtolnay/rust-toolchain@stable` with those components. `docs/INSTALL.md` asks for 1.80 or newer.
2. Install a C compiler. `rusqlite` is built with the `bundled` feature, so SQLite is compiled from C. On Linux, `gcc` is enough. On Windows, use the MSVC toolchain and Visual Studio Build Tools ("Desktop development with C++").
3. Clone the repository and work from the repo root (the directory that contains `Cargo.toml`).

```bash
git clone https://github.com/Sunny10-coder/Aesthermli.git
cd Aesthermli
cargo test --workspace
```

No `.env` file is required. Preferences live in `aether.toml`, not in the environment.

## Branch

Branch from `main`. Use a short, lowercase name that says what the change does, for example `fix-surface-help` or `wire-file-ops`.

```bash
git checkout main
git pull
git checkout -b fix-surface-help
```

Keep the change small enough that a reviewer can see which crate it touches. Do not mix an unrelated reformat into a behaviour change. `cargo fmt` is required, so format only the files you are already editing when you can.

## Test

Run the same checks the `test` job in `.github/workflows/ci.yml` runs:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p aether-shell -- --data target/demo-profile --snapshot target/demo-surface.png --width 1280 --height 800
```

`target/` is gitignored. If you add a Windows-only API, keep a non-Windows fallback that compiles, the way `aether-platform` already does, so `cargo test --workspace` still passes on Linux.

The `windows-package` job builds `aether-shell` in release, writes `SHA256SUMS` with `aether-sums`, runs `--smoke`, and compiles `scripts/aether.iss`. You need Windows, Inno Setup 6, and a display session to reproduce that job. Do not claim it passed unless you ran it.

## Pull requests

Open a pull request against `main`. The template at `.github/PULL_REQUEST_TEMPLATE.md` asks for the crate you changed, how you tested, and whether a destructive path is involved.

**Codex does a first-pass review of every pull request before the maintainer does.** That pass should look for:

- Launcher commands that shut down, restart, or delete without the confirmation flag in `aether-launcher`, or file deletes that skip the root check in `aether-files`.
- Extension or process launches that build a shell string, or that grant `run_commands` without the capability check in `aether-ext`.
- README or `docs/` claims that name a crate or flag the shell does not actually call.
- Windows-only code with no `cfg` fallback, which breaks the Linux test job.

The maintainer reviews after that pass. A green `cargo test` on Ubuntu is not evidence that the hotkey, tray, or installer worked.

## Reporting bugs

Use the bug report template for incorrect behaviour. Use [SECURITY.md](SECURITY.md) for vulnerabilities. Do not open a public issue for a privilege-escalation or capture-leak problem.
