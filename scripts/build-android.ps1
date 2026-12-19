# Offline Kotlin build / unit test for the Android app.
# No Gradle wrapper in this repo; use the toolchain under E:\Android.
# Usage: powershell -NoProfile -File scripts\build-android.ps1 [task]
#   default task: :app:compileDebugKotlin
#   unit tests  : :app:testDebugUnitTest
#   apk         : :app:assembleDebug
param([string]$Task = ":app:compileDebugKotlin")

# Keep pre-set environment values so the build also works outside this machine.
if (-not $env:JAVA_HOME) { $env:JAVA_HOME = "E:\Android\jdk\home" }
if (-not $env:ANDROID_HOME) { $env:ANDROID_HOME = "E:\Android\sdk" }
if (-not $env:GRADLE_USER_HOME) { $env:GRADLE_USER_HOME = "E:\Android\gradle-home" }

$gradle = $env:GRADLE_BIN
if (-not $gradle) {
    $candidates = @(
        "E:\Android\gradle\home\bin\gradle.bat",
        (Join-Path $env:GRADLE_USER_HOME "bin\gradle.bat")
    )
    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate) { $gradle = $candidate; break }
    }
}
if (-not $gradle) {
    $cmd = Get-Command gradle.bat -ErrorAction SilentlyContinue
    if ($cmd) { $gradle = $cmd.Source }
}
if (-not $gradle) {
    Write-Error "gradle.bat not found. Set GRADLE_BIN or install Gradle 8.11+."
    exit 1
}

Set-Location (Join-Path $PSScriptRoot "..\android")

# --no-daemon: the daemon sometimes wedges and stops printing logs; a one-shot
# build costs a few extra seconds and always reports a definite result.
& $gradle "--no-daemon" $Task "--offline" "--console=plain"
exit $LASTEXITCODE