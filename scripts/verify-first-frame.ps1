# Verifies that a `--smoke` run really presented a frame, rather than merely
# exiting zero. The shell writes exactly one line on success:
#     first frame after <ms> ms (<gpu|software>)
# and "no frame within the smoke deadline" on failure, so the exit code alone
# does not prove a frame was presented (a killed or crashed run can still be 0
# depending on how it was started).
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Report,
    [string]$Label = "first-frame",
    [int]$MaxMilliseconds = 120000,
    [switch]$RequireDesktop
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $Report)) {
    throw "${Label}: no report was written to $Report"
}

$text = Get-Content -LiteralPath $Report -Raw
if ([string]::IsNullOrWhiteSpace($text)) {
    throw "${Label}: the report is empty"
}

Write-Host "[$Label] report: $($text.Trim())"

$match = [regex]::Match(
    $text,
    '^first frame after\s+(\d+)\s+ms\s+\((gpu|software)\)(?:\s+desktop=(presented|no-frame|unavailable))?\s*$',
    [System.Text.RegularExpressions.RegexOptions]::Multiline)
if (-not $match.Success) {
    throw "${Label}: not a valid first-frame report: $($text.Trim())"
}

$milliseconds = [int]$match.Groups[1].Value
$backend = $match.Groups[2].Value
if ($milliseconds -lt 0 -or $milliseconds -gt $MaxMilliseconds) {
    throw "${Label}: implausible frame time ${milliseconds}ms"
}

$desktop = if ($match.Groups[3].Success) { $match.Groups[3].Value } else { "unspecified" }
if ($RequireDesktop) {
    if ($desktop -ne "presented") {
        throw "${Label}: the dock and notch did not present a frame (desktop=$desktop)"
    }
    Write-Host "[$Label] dock and notch presented their first frame"
}

Write-Host "[$Label] valid first frame: ${milliseconds}ms via $backend (desktop=$desktop)"
exit 0
