# Build the HTTPcore Windows installer with Inno Setup 6.7+.
# ASCII-only on purpose (works with Windows PowerShell 5.1 without a BOM).
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1 [-Build] [-Sign] [-SignThumbprint <thumbprint>]
#
# -Build runs "cargo build --release --locked --bin httpcore --bin httpcore-updater"
# first (needs the MinGW toolchain that build.ps1 adds to PATH). Without -Build
# the script verifies the existing dist files and refuses to package stale binaries.
# -Sign signs the two target binaries with scripts\sign-windows.ps1, copies them
# to dist, then signs the finished installer. A code-signing certificate must be
# available in Cert:\CurrentUser\My, via -SignThumbprint, or via the
# HTTPCORE_CODE_SIGN_THUMBPRINT / HTTPCORE_CODE_SIGN_PFX environment variables.
# No certificate from Cert:\CurrentUser\My is exported or packaged here.

param(
    [switch]$Build,
    [switch]$Sign,
    [string]$SignThumbprint = $env:HTTPCORE_CODE_SIGN_THUMBPRINT
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$ver = $null
foreach ($line in (Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Encoding UTF8)) {
    if ($line -match '^\s*version\s*=\s*"([^"]+)"') { $ver = $Matches[1]; break }
}
if (-not $ver) { throw 'Cannot read package version from Cargo.toml' }

if ($Build) {
    $mingw = 'E:\Toolchain\mingw64\bin'
    if (Test-Path -LiteralPath $mingw) { $env:PATH = "$mingw;$env:PATH" }
    Push-Location $root
    try {
        & cargo build --release --locked --bin httpcore --bin httpcore-updater
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit $LASTEXITCODE)" }
    } finally {
        Pop-Location
    }
}

$targetExe = Join-Path $root 'target\x86_64-pc-windows-gnu\release\httpcore.exe'
$targetUpdater = Join-Path $root 'target\x86_64-pc-windows-gnu\release\httpcore-updater.exe'
if ($Sign) {
    $signScript = Join-Path $root 'scripts\sign-windows.ps1'
    if (-not (Test-Path -LiteralPath $signScript)) { throw "Missing signing script: $signScript" }
    foreach ($tp in @($targetExe, $targetUpdater)) {
        if (-not (Test-Path -LiteralPath $tp)) { throw "Cannot sign missing target binary: $tp (build first)" }
    }
    $signParams = @{ Path = @($targetExe, $targetUpdater) }
    if ($SignThumbprint) { $signParams.Thumbprint = $SignThumbprint }
    & $signScript @signParams
    Copy-Item -LiteralPath $targetExe -Destination (Join-Path $root "dist\HTTPcore-$ver.exe") -Force
    Copy-Item -LiteralPath $targetUpdater -Destination (Join-Path $root "dist\HTTPcore-Updater-$ver.exe") -Force
    Write-Host '[sign] target binaries signed and copied to dist'
}

$required = @(
    "dist\HTTPcore-$ver.exe",
    "dist\HTTPcore-Updater-$ver.exe",
    'frp\frpc.exe', 'frp\frps.exe', 'frp\LICENSE', 'frp\README.txt', 'frp\VERSION.txt',
    'frp\frpc.toml.example', 'frp\frps.toml.example',
    'nginx\nginx.exe', 'nginx\LICENSE', 'nginx\README.txt',
    'docs\TERMS.md', 'docs\CERT.md', 'docs\FRP.md', 'docs\PROTOCOL.md', 'docs\REMOTE.md',
    'LICENSE', 'README.md', 'RELEASE.md', 'assets\icon.ico',
    'installer\assets\wizard-install.png', 'installer\assets\wizard-small.png', 'installer\assets\uninstall.png',
    'installer\codesign\HTTPcore-codesign.cer', 'installer\codesign\README.txt',
    'installer\helper.ps1', 'installer\ChineseSimplified.isl'
)
$missing = @()
foreach ($rel in $required) {
    if (-not (Test-Path -LiteralPath (Join-Path $root $rel))) { $missing += $rel }
}
if ($missing.Count -gt 0) {
    throw ("Missing build inputs:`n  " + ($missing -join "`n  "))
}
if (-not (Test-Path -LiteralPath (Join-Path $root 'dist\data'))) {
    Write-Host '[preflight] dist\data is absent (nothing personal to exclude).'
} else {
    Write-Host '[preflight] dist\data exists - it is NOT referenced by the installer.'
}
if (Test-Path -LiteralPath (Join-Path $root 'dist\share')) {
    Write-Host '[preflight] dist\share exists - it is NOT referenced by the installer.'
}

# Make sure dist binaries are the current release builds when target/ is present.
$checks = @(
    @{ dist = "dist\HTTPcore-$ver.exe"; target = 'target\x86_64-pc-windows-gnu\release\httpcore.exe' },
    @{ dist = "dist\HTTPcore-Updater-$ver.exe"; target = 'target\x86_64-pc-windows-gnu\release\httpcore-updater.exe' }
)
foreach ($c in $checks) {
    $tp = Join-Path $root $c.target
    if (Test-Path -LiteralPath $tp) {
        $h1 = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $root $c.dist)).Hash
        $h2 = (Get-FileHash -Algorithm SHA256 -LiteralPath $tp).Hash
        if ($h1 -ne $h2) {
            throw ("Packaged binary differs from the latest release build:`n  " + $c.dist + "`n  " + $c.target +
                   "`nRun the script with -Build (or copy the fresh binaries to dist) first.")
        }
        Write-Host "[preflight] $($c.dist) matches $($c.target) (SHA256 $h1)"
    }
}

# Sanity-check the bundled frp binaries actually run on this machine.
foreach ($exe in @('frp\frpc.exe', 'frp\frps.exe')) {
    $p = Join-Path $root $exe
    $out = & $p --version 2>&1
    if ($LASTEXITCODE -ne 0) { throw "$exe --version failed (exit $LASTEXITCODE): $out" }
    Write-Host "[preflight] $exe --version -> $((@($out) -join ' ').Trim())"
}

# Sanity-check the bundled nginx binary (nginx -v writes to stderr).
$ngExe = Join-Path $root 'nginx\nginx.exe'
$oldEAP = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
try {
    $ngOut = & $ngExe -v 2>&1
    $ngCode = $LASTEXITCODE
} finally {
    $ErrorActionPreference = $oldEAP
}
if ($ngCode -ne 0) { throw "nginx/nginx.exe -v failed (exit $ngCode): $ngOut" }
Write-Host "[preflight] nginx/nginx.exe -v -> $((@($ngOut) -join ' ').Trim())"

# License text shown on the installer's license page (plain text, UTF-8 with BOM).
$stageDir = Join-Path $PSScriptRoot 'stage'
if (-not (Test-Path -LiteralPath $stageDir)) { New-Item -ItemType Directory -Force -Path $stageDir | Out-Null }
$terms = Get-Content -LiteralPath (Join-Path $root 'docs\TERMS.md') -Encoding UTF8 -Raw
[IO.File]::WriteAllText((Join-Path $stageDir 'TERMS.txt'), $terms, (New-Object System.Text.UTF8Encoding($true)))

$iscc = $null
if ($env:ISCC_PATH -and (Test-Path -LiteralPath $env:ISCC_PATH)) { $iscc = $env:ISCC_PATH }
if (-not $iscc) {
    foreach ($cand in @(
        'E:\Toolchain\InnoSetup6\ISCC.exe',
        'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
        'C:\Program Files\Inno Setup 6\ISCC.exe'
    )) {
        if (Test-Path -LiteralPath $cand) { $iscc = $cand; break }
    }
}
if (-not $iscc) {
    $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($cmd) { $iscc = $cmd.Source }
}
if (-not $iscc) {
    throw 'ISCC.exe not found. Install Inno Setup 6.7+ or set ISCC_PATH.'
}
Write-Host "[build] ISCC: $iscc"
Write-Host "[build] HTTPcore $ver"

$iss = Join-Path $PSScriptRoot 'HTTPcore.iss'
& $iscc "/DMyAppVersion=$ver" $iss
if ($LASTEXITCODE -ne 0) { throw "ISCC failed (exit $LASTEXITCODE)" }

$out = Join-Path $root "dist\HTTPcore-Setup-$ver.exe"
if (-not (Test-Path -LiteralPath $out)) { throw "Installer not produced: $out" }
if ($Sign) {
    $signScript = Join-Path $root 'scripts\sign-windows.ps1'
    $signParams = @{ Path = @($out) }
    if ($SignThumbprint) { $signParams.Thumbprint = $SignThumbprint }
    & $signScript @signParams
}
$fi = Get-Item -LiteralPath $out
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $out).Hash
Write-Host ("[done] {0} ({1:N1} MB)" -f $out, ($fi.Length / 1MB))
Write-Host "[done] SHA256 $hash"