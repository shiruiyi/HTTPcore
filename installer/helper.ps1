# HTTPcore installer helper. ASCII-only on purpose: Inno Setup extracts it to a
# temp directory and invokes it through Windows PowerShell 5.1.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File helper.ps1 -Action <action> [-AppDir <dir>] [-Value <v>]

param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('StopApp', 'SetAutostart', 'RegisterAutostart', 'UnregisterAutostart', 'RemoveFirewallRules')]
    [string]$Action,
    [string]$AppDir = '',
    [string]$Value = ''
)

$ErrorActionPreference = 'SilentlyContinue'
$ProgressPreference = 'SilentlyContinue'

if ($AppDir) {
    $AppDir = [IO.Path]::GetFullPath($AppDir).TrimEnd('\')
}

function Get-AppProcesses {
    $prefix = $AppDir + '\'
    $allowed = @('httpcore.exe', 'httpcore-updater.exe', 'frpc.exe', 'frps.exe', 'nginx.exe')
    $ids = @()
    foreach ($p in @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue)) {
        try {
            $path = $p.ExecutablePath
            if ($path -and $path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
                if ($allowed -contains ([IO.Path]::GetFileName($path).ToLowerInvariant())) {
                    $ids += [int]$p.ProcessId
                }
            }
        } catch { }
    }
    return $ids
}

function Get-ConfigText {
    $cfg = Join-Path $AppDir 'data\config.json'
    if (-not (Test-Path -LiteralPath $cfg)) { return $null }
    return [IO.File]::ReadAllText($cfg, [Text.Encoding]::UTF8)
}

function Write-Utf8NoBom([string]$path, [string]$text) {
    $dir = Split-Path -Parent $path
    if ($dir -and -not (Test-Path -LiteralPath $dir)) {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
    }
    [IO.File]::WriteAllText($path, $text, (New-Object System.Text.UTF8Encoding($false)))
}

switch ($Action) {

    'StopApp' {
        # Same quit event the updater uses: the main program stops frpc/nginx and exits cleanly.
        try {
            $ev = [Threading.EventWaitHandle]::OpenExisting('HTTPcore_Quit_Event_v1')
            [void]$ev.Set()
            $ev.Dispose()
        } catch { }

        $pids = @(Get-AppProcesses)
        if ($pids.Count -gt 0) {
            for ($i = 0; $i -lt 25; $i++) {
                Start-Sleep -Milliseconds 400
                if (@(Get-AppProcesses).Count -eq 0) { break }
            }
            $left = @(Get-AppProcesses)
            foreach ($id in $left) {
                try { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue } catch { }
            }
            if ($left.Count -gt 0) { Start-Sleep -Milliseconds 800 }
        }
        exit 0
    }

    'SetAutostart' {
        $on = ($Value -eq '1')
        $bool = if ($on) { 'true' } else { 'false' }
        $cfg = Join-Path $AppDir 'data\config.json'
        try {
            if (Test-Path -LiteralPath $cfg) {
                $text = Get-ConfigText
                $rx = '"autostart"\s*:\s*(true|false)'
                if ($text -match $rx) {
                    $text = [regex]::Replace($text, $rx, ('"autostart": ' + $bool), 1)
                } else {
                    $obj = $text | ConvertFrom-Json
                    $obj | Add-Member -NotePropertyName 'autostart' -NotePropertyValue $on -Force
                    $text = $obj | ConvertTo-Json -Depth 100
                }
                Write-Utf8NoBom $cfg $text
            } else {
                # Fresh install: seed a minimal valid config (the app fills in the rest
                # and encrypts credentials on its first start). Never copy the developer's data!
                $serverName = $env:COMPUTERNAME
                if ([string]::IsNullOrWhiteSpace($serverName)) { $serverName = 'HTTPcore' }
                $chars = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789'
                do {
                    $pair = -join (1..6 | ForEach-Object { $chars[(Get-Random -Maximum $chars.Length)] })
                } while (-not (($pair -match '[A-Z]') -and ($pair -match '[0-9]')))
                $share = Join-Path $AppDir 'share'
                if (-not (Test-Path -LiteralPath $share)) {
                    New-Item -ItemType Directory -Force -Path $share | Out-Null
                }
                $json = [ordered]@{
                    server_id   = [Guid]::NewGuid().ToString()
                    server_name = $serverName
                    port        = 48620
                    share_root  = $share
                    pair_code   = $pair
                    autostart   = $on
                } | ConvertTo-Json
                Write-Utf8NoBom $cfg $json
            }
            exit 0
        } catch {
            exit 1
        }
    }

    'RegisterAutostart' {
        $exe = Join-Path $AppDir 'HTTPcore.exe'
        if (-not (Test-Path -LiteralPath $exe)) { exit 1 }
        $hidden = $false
        $text = Get-ConfigText
        if ($text -and ($text -match '"autostart_hidden"\s*:\s*true')) { $hidden = $true }

        $user = ''
        try {
            $user = (Get-CimInstance Win32_ComputerSystem -ErrorAction SilentlyContinue).UserName
        } catch { }
        if (-not $user) { $user = $env:USERDOMAIN + '\' + $env:USERNAME }

        $taskOk = $false
        try {
            if ($hidden) {
                $action = New-ScheduledTaskAction -Execute $exe -Argument '--hidden' -WorkingDirectory $AppDir
            } else {
                $action = New-ScheduledTaskAction -Execute $exe -WorkingDirectory $AppDir
            }
            $trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
            $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
            $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable -ExecutionTimeLimit ([TimeSpan]::Zero)
            Register-ScheduledTask -TaskName 'HTTPcore' -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force -ErrorAction Stop | Out-Null
            $taskOk = $true
        } catch {
            $taskOk = $false
        }

        if ($taskOk) {
            Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'HTTPcore' -ErrorAction SilentlyContinue
            exit 0
        }

        # Fallback when the scheduled task cannot be registered (e.g. per-user install).
        try {
            $run = '"' + $exe + '"'
            if ($hidden) { $run = $run + ' --hidden' }
            $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
            if (-not (Test-Path $key)) { New-Item -Path $key -Force | Out-Null }
            Set-ItemProperty -Path $key -Name 'HTTPcore' -Value $run -ErrorAction Stop
            exit 0
        } catch {
            exit 1
        }
    }

    'UnregisterAutostart' {
        try { Unregister-ScheduledTask -TaskName 'HTTPcore' -Confirm:$false -ErrorAction SilentlyContinue } catch { }
        Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'HTTPcore' -ErrorAction SilentlyContinue
        exit 0
    }

    'RemoveFirewallRules' {
        foreach ($n in @('HTTPcore Takeover Allow TCP', 'HTTPcore Takeover Allow UDP', 'HTTPcore Takeover Block TCP', 'HTTPcore Nginx Allow TCP')) {
            try { Remove-NetFirewallRule -DisplayName $n -ErrorAction SilentlyContinue } catch { }
        }
        exit 0
    }
}

exit 0