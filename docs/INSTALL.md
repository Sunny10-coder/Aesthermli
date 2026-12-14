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

`scripts/aether.iss` is the Inno Setup 6 template used by the CI release job. It
installs `AETHER.exe`, `SHA256SUMS.txt`, the SBOM and the docs under
`%ProgramFiles%\AETHER OS`, adds Start-menu and optional start-with-Windows entries,
and registers an uninstaller in Apps & Features. Build it with:

```powershell
choco install innosetup -y
ISCC.exe /DAppVersion=0.1.0 /DSourceDir="$PWD\dist" scripts\aether.iss
```

The installer has not been compiled on a Windows host in this repository; CI
compiles it on `windows-latest`. Uninstalling removes the program files but keeps
`%APPDATA%\Aether` (profile, index, history); delete that folder to remove all data.

Without the installer, deploy by copying the executable and, if you want
start-with-Windows behaviour, a shortcut in `shell:startup`.

`general.start_with_windows` defaults to true in `aether.toml`. Nothing in
`aether-shell` reads that flag. The Inno Setup script offers a separate, unchecked
"Start AETHER OS when Windows starts" shortcut.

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

`scripts/build.ps1` writes `dist\SHA256SUMS.txt` and `dist\sbom.cdx.json`. Verify a
download with the same tool releases and the updater use:

```powershell
cargo run --release -p aether-ext --bin aether-sums -- verify .\SHA256SUMS.txt .\AETHER.exe
```

or by hand with `Get-FileHash .\AETHER.exe -Algorithm SHA256`.

Unsigned binaries trigger SmartScreen. See `SECURITY.md` before distributing; a
release pipeline with code signing is Phase 5.
