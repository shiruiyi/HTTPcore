# 构建包装器：把 E 盘的 MinGW 工具链加入 PATH（rustc 链接阶段需要 dlltool.exe）。
# 用法： .\build.ps1 build --release
$ErrorActionPreference = 'Continue'
$mingw = 'E:\Toolchain\mingw64\bin'
if (Test-Path $mingw) { $env:PATH = "$mingw;$env:PATH" }
Set-Location $PSScriptRoot
& cargo @args
exit $LASTEXITCODE
