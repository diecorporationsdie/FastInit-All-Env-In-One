# scripts\build-bundle.ps1
# Builds release binary and packs it into a portable installer (bundle).
# Requires: Rust, PowerShell 5+.
#
# Usage:
#     .\scripts\build-bundle.ps1
#     .\scripts\build-bundle.ps1 -Output C:\dist\fastinit-bundle.zip
#     .\scripts\build-bundle.ps1 -SkipBuild -ExcludeToolchains

param(
    [string]$Output = "",
    [switch]$ExcludeToolchains,
    [switch]$ExcludeUnused,
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    if (-not $SkipBuild) {
        Write-Host "-> Building release binary..." -ForegroundColor Cyan
        cargo build --release -p fastinit
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    }

    $exe = Join-Path $RepoRoot "target\release\fastinit.exe"
    if (-not (Test-Path $exe)) {
        throw "Not found: $exe. Build the project first."
    }

    $cliArgs = @("bundle", "create")
    if ($Output -ne "") { $cliArgs += @("--output", $Output) }
    if ($ExcludeToolchains) { $cliArgs += "--exclude-toolchains" }
    if ($ExcludeUnused) { $cliArgs += "--exclude-unused" }

    Write-Host "-> Packing bundle..." -ForegroundColor Cyan
    & $exe @cliArgs
    if ($LASTEXITCODE -ne 0) { throw "fastinit bundle create failed" }

    Write-Host ""
    Write-Host "OK - done" -ForegroundColor Green
}
finally {
    Pop-Location
}