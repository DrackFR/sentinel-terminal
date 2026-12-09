<#
.SYNOPSIS
  One-step v0.1 build and launch (debug): the composition host and the desktop app, then runs it.

.DESCRIPTION
  1. cargo build -p sentinel-host (debug).
  2. apps/desktop: npm ci when node_modules is missing, then `tauri build --debug --no-bundle`
     (builds the frontend and a debug sentinel-desktop.exe with the assets embedded).
  3. Puts sentinel-host.exe and duckdb.dll next to sentinel-desktop.exe (SPEC-0006 A4.1.3: the
     supervisor only looks at the sibling of the canonical executable).
  4. Launches sentinel-desktop.exe.

  Profile: the app's normal resolution. A debug build runs the Dev profile, whose data root is a
  per-checkout folder under %LOCALAPPDATA%\dev.sentinel.devprofile\. This script never sets
  SENTINEL_PROFILE, never names the production folder and never deletes any data.

  Uses Cargo's configured target directory (.cargo/config.toml), never CARGO_TARGET_DIR.

.PARAMETER NoBuild
  Skip both builds; only place the files and launch.

.PARAMETER NoLaunch
  Build and place the files, but do not start the app.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools\run-v01.ps1
#>
[CmdletBinding()]
param(
  [switch]$NoBuild,
  [switch]$NoLaunch
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$desktop = Join-Path $repo 'apps\desktop'

function Invoke-Step([string]$what, [scriptblock]$cmd) {
  Write-Host "==> $what"
  & $cmd
  if ($LASTEXITCODE -ne 0) { throw "$what failed (exit $LASTEXITCODE)" }
}

Push-Location $repo
try {
  $meta = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
  if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
  $target = $meta.target_directory
  $bin = Join-Path $target 'debug'

  if (-not $NoBuild) {
    Invoke-Step 'Build sentinel-host (debug)' { cargo build -p sentinel-host --bin sentinel-host }
    Push-Location $desktop
    try {
      if (-not (Test-Path (Join-Path $desktop 'node_modules'))) {
        Invoke-Step 'Install desktop dependencies (npm ci)' { npm ci --no-audit --no-fund }
      }
      Invoke-Step 'Build sentinel-desktop (debug, embedded assets)' { npx tauri build --debug --no-bundle }
    } finally {
      Pop-Location
    }
  }

  $app = Join-Path $bin 'sentinel-desktop.exe'
  $hostExe = Join-Path $bin 'sentinel-host.exe'
  if (-not (Test-Path $app)) { throw "missing $app (run without -NoBuild)" }
  if (-not (Test-Path $hostExe)) { throw "missing $hostExe (run without -NoBuild)" }
  # Both are built into the same Cargo folder, so the host is normally already the sibling.
  if ((Split-Path -Parent (Resolve-Path $hostExe)) -ne (Split-Path -Parent (Resolve-Path $app))) {
    Copy-Item $hostExe (Split-Path -Parent $app) -Force
  }

  # duckdb.dll is linked dynamically in dev builds (download-lib); Windows looks next to the exe.
  $dll = Get-ChildItem -Path (Join-Path $target 'duckdb-download') -Recurse -Filter 'duckdb.dll' -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
  if ($null -eq $dll) { throw "duckdb.dll not found under $target\duckdb-download (build first)" }
  Copy-Item $dll.FullName $bin -Force

  Write-Host "==> Ready: $app"
  if (-not $NoLaunch) {
    Start-Process -FilePath $app -WorkingDirectory $bin
    Write-Host 'Launched. In the app: KEYS (paste keys), then PETR4 B3 G, AAPL US G, QM. See docs/run-v01.md.'
  }
} finally {
  Pop-Location
}
