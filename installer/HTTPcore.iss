; HTTPcore Windows installer (Inno Setup 6.7+)
; Build with: powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
;
; IMPORTANT: only the explicit allow-list below is packaged. Never add dist\data,
; dist\share, dist\HTTPcore-logs-*, dist\nginx or any personal files here.

#ifndef MyAppVersion
  #define MyAppVersion "1.50.0"
#endif
#define MyAppName "HTTPcore"
#define MyAppPublisher "shiruiyi"
#define MyAppURL "https://github.com/shiruiyi/HTTPcore"
#define MyAppExeName "HTTPcore.exe"
#define MyAppUpdaterName "HTTPcore-updater.exe"

[Setup]
AppId={{B7E4A1C2-3F5D-4E6A-9B8C-1D2E3F4A5B6C}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}/releases
VersionInfoVersion={#MyAppVersion}.0
VersionInfoCompany={#MyAppPublisher}
VersionInfoDescription={#MyAppName} 安装程序
VersionInfoProductName={#MyAppName}
VersionInfoProductVersion={#MyAppVersion}
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17134
DefaultDirName={autopf}\HTTPcore
DefaultGroupName={#MyAppName}
DisableDirPage=no
DisableProgramGroupPage=yes
DisableWelcomePage=no
UsePreviousAppDir=yes
UsePreviousTasks=no
LicenseFile=stage\TERMS.txt
OutputDir=..\dist
OutputBaseFilename=HTTPcore-Setup-{#MyAppVersion}
SetupIconFile=..\assets\icon.ico
WizardImageFile=assets\wizard-install.png
WizardSmallImageFile=assets\wizard-small.png
WizardImageBackColor=$FFFFFF
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern dynamic
CloseApplications=no
SetupLogging=yes

[Languages]
Name: "chs"; MessagesFile: "ChineseSimplified.isl"

[Tasks]
Name: "autostart"; Description: "开机自动启动 HTTPcore（推荐）"; Flags: checkedonce
Name: "desktopicon"; Description: "创建桌面快捷方式"; Flags: checkedonce

[Files]
; Helper for the installer only (never copied to the app directory).
Source: "helper.ps1"; Flags: dontcopy

; Main program + updater (must live in the same directory).
Source: "..\dist\HTTPcore-{#MyAppVersion}.exe"; DestDir: "{app}"; DestName: "{#MyAppExeName}"; Flags: ignoreversion
Source: "..\dist\HTTPcore-Updater-{#MyAppVersion}.exe"; DestDir: "{app}"; DestName: "{#MyAppUpdaterName}"; Flags: ignoreversion

; frp runtime dependency (Apache-2.0). frpc.exe is required; frps.exe is optional
; for users who host their own frps server. Only these seven files are packaged.
Source: "..\frp\frpc.exe"; DestDir: "{app}\frp"; Flags: ignoreversion
Source: "..\frp\frps.exe"; DestDir: "{app}\frp"; Flags: ignoreversion
Source: "..\frp\frpc.toml.example"; DestDir: "{app}\frp"; Flags: ignoreversion
Source: "..\frp\frps.toml.example"; DestDir: "{app}\frp"; Flags: ignoreversion
Source: "..\frp\LICENSE"; DestDir: "{app}\frp"; Flags: ignoreversion
Source: "..\frp\README.txt"; DestDir: "{app}\frp"; Flags: ignoreversion
Source: "..\frp\VERSION.txt"; DestDir: "{app}\frp"; Flags: ignoreversion

; Nginx reverse-proxy runtime dependency (BSD-2-Clause). The app looks for
; nginx/nginx.exe next to HTTPcore.exe; LICENSE and README.txt are shipped too.
Source: "..\nginx\nginx.exe"; DestDir: "{app}\nginx"; Flags: ignoreversion
Source: "..\nginx\LICENSE"; DestDir: "{app}\nginx"; Flags: ignoreversion
Source: "..\nginx\README.txt"; DestDir: "{app}\nginx"; Flags: ignoreversion

; Documents / open-source notices.
Source: "..\docs\TERMS.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "..\docs\CERT.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "..\docs\FRP.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "..\docs\PROTOCOL.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "..\docs\REMOTE.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\RELEASE.md"; DestDir: "{app}"; Flags: ignoreversion

; Installer-only artwork shown on the custom uninstall confirmation window.
; It lives under {app}\assets so the uninstaller can read it before deleting
; itself; [UninstallDelete] below removes it afterwards.
Source: "assets\uninstall.png"; DestDir: "{app}\assets"; DestName: "uninstall.png"; Flags: ignoreversion

; Public code-signing certificate (self-signed). The private key is never shipped.
Source: "codesign\HTTPcore-codesign.cer"; DestDir: "{app}\codesign"; Flags: ignoreversion
Source: "codesign\README.txt"; DestDir: "{app}\codesign"; Flags: ignoreversion

[Dirs]
; Fresh, empty shared folder. Marked uninsneveruninstall so the uninstaller can
; ask first; the cleanup code deletes it only when "保留共享文件目录" is unchecked.
Name: "{app}\share"; Flags: uninsneveruninstall

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Comment: "HTTPcore 局域网文件与消息服务端"
Name: "{group}\用户协议"; Filename: "{app}\docs\TERMS.md"; Comment: "HTTPcore 使用条款、免责声明与开源许可"
Name: "{group}\卸载 {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Tasks: desktopicon; Comment: "HTTPcore 局域网文件与消息服务端"

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "运行 {#MyAppName}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Leftovers from the built-in updater (old/.new main program files).
Type: files; Name: "{app}\HTTPcore.exe.old"
Type: files; Name: "{app}\HTTPcore.exe.new"
Type: files; Name: "{app}\httpcore-updater.exe.old"
Type: files; Name: "{app}\assets\uninstall.png"
Type: dirifempty; Name: "{app}\assets"

[Code]
var
  KeepUserData: Boolean;
  KeepShareDir: Boolean;

function HasParamPrefix(const Prefix: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
  begin
    if CompareText(Copy(ParamStr(I), 1, Length(Prefix)), Prefix) = 0 then
    begin
      Result := True;
      Exit;
    end;
  end;
end;

function HasCmdSwitch(const Switch: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
  begin
    if CompareText(ParamStr(I), Switch) = 0 then
    begin
      Result := True;
      Exit;
    end;
  end;
end;

function PowerShellExe: String;
begin
  Result := ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe');
  if not FileExists(Result) then
    Result := 'powershell.exe';
end;

procedure WarnIfNotSilent(const Msg: String; const Kind: TMsgBoxType);
begin
  if not WizardSilent then
    MsgBox(Msg, Kind, MB_OK);
end;

{ ---------------------------------------------------------------- installer }

function RunInstallHelper(const Action, AppDir, Value: String): Integer;
var
  Params: String;
  ResultCode: Integer;
begin
  if not FileExists(ExpandConstant('{tmp}\helper.ps1')) then
    ExtractTemporaryFile('helper.ps1');
  Params := '-NoProfile -ExecutionPolicy Bypass -File "' + ExpandConstant('{tmp}\helper.ps1') + '"' +
    ' -Action ' + Action;
  if AppDir <> '' then
    Params := Params + ' -AppDir "' + AppDir + '"';
  if Value <> '' then
    Params := Params + ' -Value "' + Value + '"';
  if not Exec(PowerShellExe, Params, '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    ResultCode := -1;
  Result := ResultCode;
end;

procedure AdjustAutostartTask;
var
  Dir: String;
  ConfigPath: String;
  Lines: TArrayOfString;
  I: Integer;
  Auto: Boolean;
begin
  { An explicit /TASKS=/MERGETASKS= on the command line always wins. }
  if HasParamPrefix('/TASKS') or HasParamPrefix('/MERGETASKS') then
    Exit;
  { Default is ON for a fresh install; on upgrade respect the existing config. }
  Auto := True;
  Dir := WizardDirValue;
  if Dir <> '' then
  begin
    ConfigPath := AddBackslash(Dir) + 'data\config.json';
    if FileExists(ConfigPath) and LoadStringsFromFile(ConfigPath, Lines) then
    begin
      for I := 0 to GetArrayLength(Lines) - 1 do
      begin
        if Pos('"autostart"', Lines[I]) > 0 then
        begin
          if Pos('false', Lines[I]) > 0 then
            Auto := False
          else if Pos('true', Lines[I]) > 0 then
            Auto := True;
        end;
      end;
    end;
  end;
  { Task order in [Tasks]: 0 = autostart, 1 = desktopicon. }
  WizardForm.TasksList.Checked[0] := Auto;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpSelectTasks then
    AdjustAutostartTask;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  AppDir: String;
  RC: Integer;
begin
  AppDir := ExpandConstant('{app}');
  if CurStep = ssInstall then
  begin
    { Stop an already running copy (and its frpc) before overwriting files. }
    RunInstallHelper('StopApp', AppDir, '');
  end
  else if CurStep = ssPostInstall then
  begin
    { Inno keeps shortcuts from a previous install when a task is deselected on
      upgrade, so remove the desktop shortcut explicitly when not requested. }
    if not WizardIsTaskSelected('desktopicon') then
      DeleteFile(ExpandConstant('{autodesktop}\{#MyAppName}.lnk'));
    if WizardIsTaskSelected('autostart') then
    begin
      RC := RunInstallHelper('SetAutostart', AppDir, '1');
      if RC = 0 then
        RC := RunInstallHelper('RegisterAutostart', AppDir, '');
      if RC <> 0 then
        WarnIfNotSilent('开机自启注册失败：程序仍会正常安装，首次启动后可到「设置 → 启动与通知」重新开启。', mbError);
    end
    else
    begin
      RunInstallHelper('SetAutostart', AppDir, '0');
      RunInstallHelper('UnregisterAutostart', AppDir, '');
    end;
  end;
end;

{ ---------------------------------------------------------------- uninstaller }

function CleanupScriptText: String;
begin
  Result :=
    'param([string]$AppDir)' + #13#10 +
    '$ErrorActionPreference = ''SilentlyContinue''' + #13#10 +
    '$app = [IO.Path]::GetFullPath($AppDir).TrimEnd(''\'')' + #13#10 +
    '$prefix = $app + ''\''' + #13#10 +
    'try { $ev = [Threading.EventWaitHandle]::OpenExisting(''HTTPcore_Quit_Event_v1''); [void]$ev.Set(); $ev.Dispose() } catch { }' + #13#10 +
    'function Get-AppPids {' + #13#10 +
    '  $allowed = @(''httpcore.exe'',''httpcore-updater.exe'',''frpc.exe'',''frps.exe'',''nginx.exe'')' + #13#10 +
    '  $ids = @()' + #13#10 +
    '  foreach ($p in @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue)) {' + #13#10 +
    '    try {' + #13#10 +
    '      $path = $p.ExecutablePath' + #13#10 +
    '      if ($path -and $path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {' + #13#10 +
    '        if ($allowed -contains ([IO.Path]::GetFileName($path).ToLowerInvariant())) { $ids += [int]$p.ProcessId }' + #13#10 +
    '      }' + #13#10 +
    '    } catch { }' + #13#10 +
    '  }' + #13#10 +
    '  return $ids' + #13#10 +
    '}' + #13#10 +
    'if (@(Get-AppPids).Count -gt 0) {' + #13#10 +
    '  for ($i = 0; $i -lt 25; $i++) {' + #13#10 +
    '    Start-Sleep -Milliseconds 400' + #13#10 +
    '    if (@(Get-AppPids).Count -eq 0) { break }' + #13#10 +
    '  }' + #13#10 +
    '  foreach ($procId in @(Get-AppPids)) { try { Stop-Process -Id $procId -Force -ErrorAction SilentlyContinue } catch { } }' + #13#10 +
    '  if (@(Get-AppPids).Count -gt 0) { Start-Sleep -Milliseconds 800 }' + #13#10 +
    '}' + #13#10 +
    'try { Unregister-ScheduledTask -TaskName ''HTTPcore'' -Confirm:$false -ErrorAction SilentlyContinue } catch { }' + #13#10 +
    'Remove-ItemProperty -Path ''HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'' -Name ''HTTPcore'' -ErrorAction SilentlyContinue' + #13#10 +
    'foreach ($n in @(''HTTPcore Takeover Allow TCP'',''HTTPcore Takeover Allow UDP'',''HTTPcore Takeover Block TCP'',''HTTPcore Nginx Allow TCP'')) {' + #13#10 +
    '  try { Remove-NetFirewallRule -DisplayName $n -ErrorAction SilentlyContinue } catch { }' + #13#10 +
    '}' + #13#10;
end;

procedure RunUninstallCleanup;
var
  ScriptPath: String;
  Params: String;
  ResultCode: Integer;
begin
  ScriptPath := ExpandConstant('{tmp}\httpcore-cleanup.ps1');
  SaveStringToFile(ScriptPath, CleanupScriptText, False);
  Params := '-NoProfile -ExecutionPolicy Bypass -File "' + ScriptPath + '" "' + ExpandConstant('{app}') + '"';
  if not Exec(PowerShellExe, Params, '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    ResultCode := -1;
end;

function AskKeepOptions: Boolean;
var
  Form: TSetupForm;
  Img: TBitmapImage;
  ImgPath: String;
  TitleLabel, IntroLabel, HintLabel: TNewStaticText;
  ChkData, ChkShare: TNewCheckBox;
  OkButton, CancelButton: TNewButton;
  BtnW, BtnGap, BtnLeft, TextLeft, TextW: Integer;
begin
  Result := False;
  Form := CreateCustomForm(680, 370, False, True);
  try
    Form.Caption := '卸载 HTTPcore';
    // 与安装包插画同一套淡绿背景（RGB 247,251,245）。
    Form.Color := $F5FBF7;

    ImgPath := ExpandConstant('{app}\assets\uninstall.png');
    if FileExists(ImgPath) then
    begin
      try
        Img := TBitmapImage.Create(Form);
        Img.Parent := Form;
        Img.Left := ScaleX(20);
        Img.Top := ScaleY(28);
        Img.Width := ScaleX(200);
        Img.Height := ScaleY(163);
        Img.Stretch := True;
        Img.Center := True;
        Img.BackColor := clNone;
        Img.PngImage.LoadFromFile(ImgPath);
      except
        { 图片缺失或损坏不能挡住卸载流程 }
        Img := nil;
      end;
    end;

    TextLeft := ScaleX(240);
    TextW := Form.ClientWidth - TextLeft - ScaleX(22);

    TitleLabel := TNewStaticText.Create(Form);
    TitleLabel.Parent := Form;
    TitleLabel.Left := TextLeft;
    TitleLabel.Top := ScaleY(24);
    TitleLabel.Width := TextW;
    TitleLabel.Height := ScaleY(28);
    TitleLabel.Font.Size := MulDiv(TitleLabel.Font.Size, 16, 9);
    TitleLabel.Font.Style := [fsBold];
    TitleLabel.Caption := '卸载 HTTPcore';

    IntroLabel := TNewStaticText.Create(Form);
    IntroLabel.Parent := Form;
    IntroLabel.Left := TextLeft;
    IntroLabel.Top := ScaleY(62);
    IntroLabel.Width := TextW;
    IntroLabel.Height := ScaleY(38);
    IntroLabel.AutoSize := False;
    IntroLabel.WordWrap := True;
    IntroLabel.Caption := '卸载前请选择要保留的内容。未勾选的项目将被永久删除，且无法恢复。';

    ChkData := TNewCheckBox.Create(Form);
    ChkData.Parent := Form;
    ChkData.Left := TextLeft;
    ChkData.Top := ScaleY(110);
    ChkData.Width := TextW;
    ChkData.Height := ScaleY(24);
    ChkData.Caption := '保留用户数据（配置、配对设备、消息记录、证书和日志）';
    ChkData.Checked := True;

    ChkShare := TNewCheckBox.Create(Form);
    ChkShare.Parent := Form;
    ChkShare.Left := TextLeft;
    ChkShare.Top := ScaleY(142);
    ChkShare.Width := TextW;
    ChkShare.Height := ScaleY(24);
    ChkShare.Caption := '保留共享文件目录（程序目录下的 share 文件夹）';
    ChkShare.Checked := True;

    HintLabel := TNewStaticText.Create(Form);
    HintLabel.Parent := Form;
    HintLabel.Left := TextLeft;
    HintLabel.Top := ScaleY(180);
    HintLabel.Width := TextW;
    HintLabel.Height := ScaleY(54);
    HintLabel.AutoSize := False;
    HintLabel.WordWrap := True;
    HintLabel.Caption := '说明：自定义到其他位置的共享目录不会被删除；程序退出后需要先停止正在运行的 HTTPcore。';

    BtnW := Form.CalculateButtonWidth(['卸载', '取消']);
    BtnGap := ScaleX(16);
    BtnLeft := (Form.ClientWidth - (BtnW * 2 + BtnGap)) div 2;

    OkButton := TNewButton.Create(Form);
    OkButton.Parent := Form;
    OkButton.Caption := '卸载';
    OkButton.Width := BtnW;
    OkButton.Height := ScaleY(25);
    OkButton.Left := BtnLeft;
    OkButton.Top := Form.ClientHeight - ScaleY(54);
    OkButton.ModalResult := mrOk;
    OkButton.Default := True;

    CancelButton := TNewButton.Create(Form);
    CancelButton.Parent := Form;
    CancelButton.Caption := '取消';
    CancelButton.Width := BtnW;
    CancelButton.Height := ScaleY(25);
    CancelButton.Left := BtnLeft + BtnW + BtnGap;
    CancelButton.Top := OkButton.Top;
    CancelButton.ModalResult := mrCancel;
    CancelButton.Cancel := True;

    Form.ActiveControl := CancelButton;
    if Form.ShowModal() = mrOk then
    begin
      KeepUserData := ChkData.Checked;
      KeepShareDir := ChkShare.Checked;
      Result := True;
    end;
  finally
    Form.Free();
  end;
end;

function InitializeUninstall(): Boolean;
begin
  KeepUserData := True;
  KeepShareDir := True;
  if UninstallSilent then
  begin
    { Silent mode cannot show the dialog: default is KEEP both; explicit
      /NOKEEPDATA and /NOKEEPSHARE opt out (also used by automated tests). }
    if HasCmdSwitch('/NOKEEPDATA') or HasCmdSwitch('/NOKEEPUSERDATA') then
      KeepUserData := False;
    if HasCmdSwitch('/NOKEEPSHARE') then
      KeepShareDir := False;
  end
  else
  begin
    if not AskKeepOptions then
    begin
      Result := False;
      Exit;
    end;
  end;
  Result := True;
end;

procedure DeinitializeUninstall;
begin
  { Only succeeds when nothing was kept, so kept data/share are never touched. }
  RemoveDir(ExpandConstant('{app}'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  AppDir: String;
begin
  AppDir := ExpandConstant('{app}');
  if CurUninstallStep = usUninstall then
  begin
    RunUninstallCleanup;
  end
  else if CurUninstallStep = usPostUninstall then
  begin
    if not KeepUserData then
      DelTree(AddBackslash(AppDir) + 'data', True, True, True);
    if not KeepShareDir then
      DelTree(AddBackslash(AppDir) + 'share', True, True, True);
  end;
end;