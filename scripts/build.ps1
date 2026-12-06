#requires -Version 5.1
<#
.SYNOPSIS
    Builds, tests and packages AETHER OS for Windows.
.DESCRIPTION
    Produces dist\AETHER.exe, dist\SHA256SUMS.txt and a cargo dependency SBOM.
    Signing is not performed here; see docs/SECURITY.md.
#>
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

Write-Host "AETHER OS build" -ForegroundColor Cyan
rustc --version
cargo --version

Write-Host "`nRunning the test suite (Linux-only tests are cfg-gated)..." -ForegroundColor Cyan
cargo test --workspace
if ($LASTEXITCODE -ne 0) { throw "tests failed" }

Write-Host "`nBuilding release binary..." -ForegroundColor Cyan
cargo build --release -p aether-shell
if ($LASTEXITCODE -ne 0) { throw "release build failed" }

$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null

$exe = Join-Path $dist "AETHER.exe"
Copy-Item (Join-Path $root "target\release\aether-shell.exe") $exe -Force

$hash = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
"$hash  AETHER.exe" | Set-Content -Path (Join-Path $dist "SHA256SUMS.txt") -Encoding ascii

python scripts/sbom.py --output (Join-Path $dist "sbom.cdx.json")
if ($LASTEXITCODE -ne 0) { throw "SBOM generation failed" }

# The same checksum tool the updater and CI use.
cargo run --release -q -p aether-ext --bin aether-sums -- verify (Join-Path $dist "SHA256SUMS.txt") $exe
if ($LASTEXITCODE -ne 0) { throw "checksum verification failed" }

Write-Host "`nSmoke test: render the glass surface headlessly" -ForegroundColor Cyan
& $exe --data (Join-Path $dist "profile") --snapshot (Join-Path $dist "surface.png")
if ($LASTEXITCODE -ne 0) { throw "smoke test failed" }

$sizeMb = [math]::Round((Get-Item $exe).Length / 1MB, 2)
Write-Host "`nDone." -ForegroundColor Green
Write-Host "  dist\AETHER.exe        $sizeMb MB"
Write-Host "  dist\SHA256SUMS.txt    $hash"
Write-Host "  dist\sbom.cdx.json"
Write-Host "  dist\surface.png       headless glass render"
Write-Host "`nUnsigned build: SmartScreen will warn. See docs/SECURITY.md." -ForegroundColor Yellow
