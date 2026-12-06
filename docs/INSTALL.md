# Installing AETHER OS

## Requirements

- Windows 11 22H2 or newer for the acrylic backdrop path; Windows 10 1809+ for the
  rest (the DWM backdrop attributes are best-effort and degrade silently).
- Rust 1.80+ with the MSVC toolchain, and Visual Studio Build Tools with the
  "Desktop development with C++" workload (needed by `rusqlite`/SQLite).
- No WebView2, no .NET, no Node.

## Build from source

```powershell
git clone <your-fork-url> aether
cd aether
cargo test --workspace
cargo build --release -p aether-shell
```

The binary is `target\release\aether-shell.exe`. Rename it to `AETHER.exe` for
distribution; the crate name stays `aether-shell`.

## First run and profiles

```text
%APPDATA%\Aether\aether.toml     preferences
%APPDATA%\Aether\aether.db       index, favourites, aliases, history
```

Portable mode reads and writes everything under a folder you choose:

```powershell
.\aether-shell.exe --data D:\Aether --index D:\Projects --query report
```

## Install and remove

There is no MSI installer yet. Deploy by copying the executable and, if you want
start-with-Windows behaviour, a shortcut in `shell:startup`. Remove by deleting the
binary and `%APPDATA%\Aether`.

Start-with-Windows is a preference in `aether.toml`; the tray/shortcut that acts on
it ships with a later phase.

## Run the panel

```powershell
.\aether-shell.exe
```

`Alt+Space` toggles the glass panel, typing filters the index, `Enter` runs the
selection and `Esc` clears then dismisses. The hotkey, material and index roots are
read from `aether.toml` (`hotkey` lives in `[general]`). The panel needs Windows 10
2004 or newer for `Windows.Graphics.Capture`; on older builds it keeps the
procedural backdrop.

Build it on Windows with `cargo build --release -p aether-shell`: the release binary
uses the Windows GUI subsystem, so it starts without a console window. To cross-build
from Linux, install llvm-mingw (or any mingw-w64 toolchain), export
`CC_x86_64_pc_windows_gnu`/`AR_x86_64_pc_windows_gnu` pointing at it and run
`cargo build --release --target x86_64-pc-windows-gnu -p aether-shell`.

## Verify a download

`scripts/build.ps1` writes `dist\SHA256SUMS.txt`. Compare with:

```powershell
Get-FileHash .\AETHER.exe -Algorithm SHA256
```

Unsigned binaries trigger SmartScreen. See `SECURITY.md` before distributing; a
release pipeline with code signing is Phase 5.
