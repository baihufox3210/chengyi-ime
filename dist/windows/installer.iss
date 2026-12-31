; Builds the single-file Windows installer from a package staged by build.ps1.
; build-installer.ps1 passes StageDir, RedistDir, AppVersion, OutputDir and OutputName.

#ifndef StageDir
  #error Pass /DStageDir=<package staged by build.ps1>
#endif
#ifndef RedistDir
  #error Pass /DRedistDir=<folder with vc_redist.x64.exe and vc_redist.x86.exe>
#endif
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif
#ifndef OutputName
  #define OutputName "chengyi-ime-setup"
#endif

[Setup]
AppId={{6E3A1C52-8D47-4B0F-9C21-5F7E2A6D4B19}
AppName=澄意注音
AppVersion={#AppVersion}
AppPublisher=宋宣錕
AppPublisherURL=https://github.com/baihufox3210/chengyi-ime
DefaultDirName={autopf}\Chengyi IME
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
PrivilegesRequired=admin
MinVersion=10.0
WizardStyle=modern
SetupIconFile=..\..\shells\windows-tsf\chengyi.ico
UninstallDisplayIcon={app}\chengyi.ico
UninstallDisplayName=澄意注音
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
Compression=lzma2/max
SolidCompression=yes
; The TSF DLL is loaded by every app that takes text, so never offer to close them all.
CloseApplications=no

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs restartreplace uninsrestartdelete
Source: "keyboard.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\shells\windows-tsf\chengyi.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RedistDir}\vc_redist.x64.exe"; Flags: dontcopy
Source: "{#RedistDir}\vc_redist.x86.exe"; Flags: dontcopy

[InstallDelete]
; Older manual installs started the daemon from a per-user shortcut.
Type: files; Name: "{userstartup}\Chengyi IME.lnk"
; Packages now ship lexicon.bin.
Type: files; Name: "{app}\lexicon.tsv"

[Icons]
Name: "{commonstartup}\Chengyi IME"; Filename: "{app}\chengyi-ime-daemon.exe"; WorkingDir: "{app}"
Name: "{autoprograms}\澄意注音設定"; Filename: "{app}\chengyi-ime-manager.exe"; WorkingDir: "{app}"; Flags: createonlyiffileexists

[Code]
function RunHidden(const Exe, Params: String): Integer;
begin
  if not Exec(Exe, Params, '', SW_HIDE, ewWaitUntilTerminated, Result) then
    Result := -1;
end;

procedure StopProcesses;
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/f /im chengyi-ime-daemon.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/f /im chengyi-ime-manager.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

procedure InstallRedist(const Arch: String);
var
  Code: Integer;
begin
  ExtractTemporaryFile('vc_redist.' + Arch + '.exe');
  Code := RunHidden(ExpandConstant('{tmp}\vc_redist.' + Arch + '.exe'), '/install /quiet /norestart');
  { 1638 means a newer runtime is already installed; 3010 and 1641 ask for a restart. }
  if (Code <> 0) and (Code <> 1638) and (Code <> 3010) and (Code <> 1641) then
    RaiseException('Microsoft Visual C++ Redistributable (' + Arch + ') failed with code ' + IntToStr(Code) + '.');
end;

procedure RegisterDll(const Regsvr, Params, Dll: String);
var
  Code: Integer;
begin
  Code := RunHidden(Regsvr, '/s ' + Params + ' "' + Dll + '"');
  if Code <> 0 then
    RaiseException('regsvr32 failed for ' + Dll + ' with code ' + IntToStr(Code) + '.');
end;

function KeyboardParams(const Action: String): String;
begin
  Result := '-NoProfile -ExecutionPolicy Bypass -File "' + ExpandConstant('{app}\keyboard.ps1') + '" -Action ' + Action;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopProcesses;
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Code: Integer;
begin
  if CurStep <> ssPostInstall then
    exit;
  WizardForm.StatusLabel.Caption := 'Installing the Microsoft Visual C++ runtime...';
  InstallRedist('x64');
  InstallRedist('x86');
  WizardForm.StatusLabel.Caption := 'Registering the input method...';
  RegisterDll(ExpandConstant('{sys}\regsvr32.exe'), '', ExpandConstant('{app}\chengyi-tsf.dll'));
  RegisterDll(ExpandConstant('{syswow64}\regsvr32.exe'), '/n /i:com-only', ExpandConstant('{app}\x86\chengyi-tsf.dll'));
  { Adding the keyboard and starting the daemon happen for the signed-in user. }
  if not ExecAsOriginalUser(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), KeyboardParams('Add'),
                            '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    Log('Could not add the keyboard to the language list (code ' + IntToStr(Code) + ').');
  ExecAsOriginalUser(ExpandConstant('{app}\chengyi-ime-daemon.exe'), '', ExpandConstant('{app}'), SW_HIDE, ewNoWait, Code);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep <> usUninstall then
    exit;
  StopProcesses;
  RunHidden(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), KeyboardParams('Remove'));
  RunHidden(ExpandConstant('{syswow64}\regsvr32.exe'), '/s /u /n /i:com-only "' + ExpandConstant('{app}\x86\chengyi-tsf.dll') + '"');
  RunHidden(ExpandConstant('{sys}\regsvr32.exe'), '/s /u "' + ExpandConstant('{app}\chengyi-tsf.dll') + '"');
end;
