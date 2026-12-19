# 在 E 盘安装 Android 开发工具链（JDK17 + Android SDK cmdline-tools + Gradle），不写 C 盘。
$ErrorActionPreference = 'Stop'
$root = 'E:\Android'
$tmp = Join-Path $root 'tmp'
New-Item -ItemType Directory -Force $root, $tmp, "$root\jdk", "$root\sdk\cmdline-tools", "$root\gradle" | Out-Null

$jdkUrl = 'https://mirrors.tuna.tsinghua.edu.cn/Adoptium/17/jdk/x64/windows/OpenJDK17U-jdk_x64_windows_hotspot_17.0.21.1_2.zip'
$cmdUrl = 'https://dl.google.com/android/repository/commandlinetools-win-11076708_latest.zip'
$gradleUrl = 'https://mirrors.cloud.tencent.com/gradle/gradle-8.11.1-bin.zip'

function Fetch($url, $out) {
    if ((Test-Path $out) -and ((Get-Item $out).Length -gt 20MB)) {
        Write-Output "skip $out (exists)"
        return
    }
    Write-Output "downloading $url"
    & curl.exe -L --retry 3 --retry-delay 2 -o $out $url
    if ($LASTEXITCODE -ne 0) { throw "download failed: $url" }
}

Fetch $jdkUrl "$tmp\jdk.zip"
Fetch $cmdUrl "$tmp\cmdline-tools.zip"
Fetch $gradleUrl "$tmp\gradle.zip"

Write-Output 'extracting jdk...'
tar -xf "$tmp\jdk.zip" -C "$root\jdk"
$d = Get-ChildItem "$root\jdk" -Directory | Where-Object { $_.Name -like 'jdk-17*' } | Select-Object -First 1
if ($d -and -not (Test-Path "$root\jdk\home")) { Move-Item $d.FullName "$root\jdk\home" }

Write-Output 'extracting cmdline-tools...'
tar -xf "$tmp\cmdline-tools.zip" -C "$root\sdk\cmdline-tools"
if (Test-Path "$root\sdk\cmdline-tools\cmdline-tools") {
    if (Test-Path "$root\sdk\cmdline-tools\latest") { Remove-Item -Recurse -Force "$root\sdk\cmdline-tools\latest" }
    Move-Item "$root\sdk\cmdline-tools\cmdline-tools" "$root\sdk\cmdline-tools\latest"
}

Write-Output 'extracting gradle...'
tar -xf "$tmp\gradle.zip" -C "$root\gradle"
$g = Get-ChildItem "$root\gradle" -Directory | Where-Object { $_.Name -like 'gradle-*' } | Select-Object -First 1
if ($g -and -not (Test-Path "$root\gradle\home")) { Move-Item $g.FullName "$root\gradle\home" }

Write-Output '--- verify ---'
& "$root\jdk\home\bin\java.exe" -version 2>&1
& "$root\gradle\home\bin\gradle.bat" --version 2>&1 | Select-Object -First 6
Write-Output "SDKMANAGER=$root\sdk\cmdline-tools\latest\bin\sdkmanager.bat"
