; Builds the single-file Windows installer from a package staged by build.ps1.
; build-installer.ps1 passes Arch, StageDir, RedistDir, AppVersion, OutputDir and OutputName.

#ifndef Arch
  #define Arch "x64"
#endif

#ifndef StageDir
  #error Pass /DStageDir=<package staged by build.ps1>
#endif
#ifndef RedistDir
  #error Pass /DRedistDir=<folder with vc_redist.<arch>.exe and vc_redist.x86.exe>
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
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
#endif
PrivilegesRequired=admin
MinVersion=10.0
WizardStyle=modern
ChangesAssociations=yes
SetupIconFile=..\..\shells\windows-tsf\chengyi.ico
UninstallDisplayIcon={app}\chengyi.ico
UninstallDisplayName=澄意注音
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
Compression=lzma2/max
SolidCompression=yes
; The TSF DLL is loaded by every app that takes text, so never offer to close them all.
; MoveFilesAside lets an upgrade replace it anyway.
CloseApplications=no

[Files]
; Needed before the installation, so keep it where it is quick to extract.
Source: "users.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs restartreplace uninsrestartdelete
Source: "keyboard.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\shells\windows-tsf\chengyi.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RedistDir}\vc_redist.{#Arch}.exe"; Flags: dontcopy
Source: "{#RedistDir}\vc_redist.x86.exe"; Flags: dontcopy

[InstallDelete]
; Left by the older ZIP packages.
Type: files; Name: "{userstartup}\Chengyi IME.lnk"
Type: files; Name: "{app}\lexicon.tsv"
Type: files; Name: "{app}\setup.ps1"
Type: files; Name: "{app}\package.json"

[Icons]
Name: "{commonstartup}\Chengyi IME"; Filename: "{app}\chengyi-ime-daemon.exe"; WorkingDir: "{app}"; IconFilename: "{app}\chengyi.ico"
Name: "{autoprograms}\澄意注音設定"; Filename: "{app}\chengyi-ime-manager.exe"; WorkingDir: "{app}"; IconFilename: "{app}\chengyi.ico"; Flags: createonlyiffileexists

[Messages]
FinishedLabel=[name] 已安裝完成。已開啟的程式要重新開啟，才會使用新版輸入法。

[Code]
const
  AsideMark = '.replaced-';

var
  AsideFrom, AsideTo: TStringList;
  RestorePending, SetupIncomplete: Boolean;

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

{ Windows can rename a program, DLL or mapped file while it is in use, but cannot overwrite it.
  Moving it aside lets new programs load the new version at once and leaves nothing pending on
  the real name, which would block the next upgrade until a restart. }
procedure MoveFileAside(const Path: String);
var
  Target: String;
begin
  if not FileExists(Path) then
    exit;
  Target := Path + AsideMark + GetDateTimeString('yyyymmddhhnnss', #0, #0);
  if RenameFile(Path, Target) then begin
    AsideFrom.Add(Path);
    AsideTo.Add(Target);
  end else
    Log('Could not move ' + Path + ' aside.');
end;

{ Also takes away the backends that the new version no longer has. }
procedure MoveMatchesAside(const Dir, Pattern: String);
var
  Found: TFindRec;
  Names: TStringList;
  I: Integer;
begin
  Names := TStringList.Create;
  try
    if FindFirst(Dir + '\' + Pattern, Found) then
      try
        repeat
          Names.Add(Found.Name);
        until not FindNext(Found);
      finally
        FindClose(Found);
      end;
    for I := 0 to Names.Count - 1 do
      MoveFileAside(Dir + '\' + Names[I]);
  finally
    Names.Free;
  end;
end;

procedure RemoveAsideFiles(const Dir: String);
var
  Found: TFindRec;
begin
  if not FindFirst(Dir + '\*' + AsideMark + '*', Found) then
    exit;
  try
    repeat
      if not DeleteFile(Dir + '\' + Found.Name) then
        RestartReplace(Dir + '\' + Found.Name, '');
    until not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

procedure MoveFilesAside;
begin
  AsideFrom := TStringList.Create;
  AsideTo := TStringList.Create;
  MoveFileAside(ExpandConstant('{app}\chengyi-tsf.dll'));
  MoveFileAside(ExpandConstant('{app}\chengyi-tsf-arm64.dll'));
  MoveFileAside(ExpandConstant('{app}\chengyi-tsf-x64.dll'));
  MoveFileAside(ExpandConstant('{app}\x86\chengyi-tsf.dll'));
  MoveFileAside(ExpandConstant('{app}\lexicon.bin'));
  MoveFileAside(ExpandConstant('{app}\bigram.bin'));
  MoveFileAside(ExpandConstant('{app}\models\model.gguf'));
  MoveFileAside(ExpandConstant('{app}\chengyi-ime-daemon.exe'));
  MoveMatchesAside(ExpandConstant('{app}'), 'llama*.dll');
  MoveMatchesAside(ExpandConstant('{app}'), 'ggml*.dll');
  MoveFileAside(ExpandConstant('{app}\chengyi-ime-manager.exe'));
end;

procedure CleanUpAsideFiles;
begin
  RemoveAsideFiles(ExpandConstant('{app}'));
  RemoveAsideFiles(ExpandConstant('{app}\x86'));
  RemoveAsideFiles(ExpandConstant('{app}\models'));
  AsideFrom.Clear;
  AsideTo.Clear;
end;

{ Puts back whatever an interrupted installation did not replace. }
procedure RestoreAsideFiles;
var
  I: Integer;
begin
  if AsideFrom = nil then
    exit;
  for I := 0 to AsideFrom.Count - 1 do
    if FileExists(AsideTo[I]) and not FileExists(AsideFrom[I]) then
      RenameFile(AsideTo[I], AsideFrom[I]);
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

{ Handles everyone who is signed in. ExecAsOriginalUser only covers whoever opened the installer. }
function RunForUsers(const Dir, Params: String): Boolean;
var
  Code: Integer;
begin
  Code := RunHidden(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
                    '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + Dir + '\users.ps1" ' +
                    Params + ' -AppDir "' + ExpandConstant('{app}') + '"');
  Result := Code = 0;
  if not Result then
    Log('users.ps1 ' + Params + ' failed with code ' + IntToStr(Code) + '.');
end;

function DaemonUsers: String;
begin
  Result := ExpandConstant('{tmp}\daemon-users.txt');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Details: TArrayOfString;
begin
  if not FileExists(ExpandConstant('{tmp}\users.ps1')) then
    ExtractTemporaryFile('users.ps1');
  if not RunForUsers(ExpandConstant('{tmp}'), '-Action SaveDaemonUsers -List "' + DaemonUsers + '"') or
     not FileExists(DaemonUsers) then begin
    if LoadStringsFromFile(DaemonUsers + '.error', Details) then
      if GetArrayLength(Details) > 0 then Log(Details[0]);
    Result := '無法記錄使用中的輸入法服務，請重試。';
    exit;
  end;
  RestorePending := True;
  StopProcesses;
  Result := '';
end;

function CheckKeyboard: Boolean;
var
  Code: Integer;
begin
  Result := ExecAsOriginalUser(ExpandConstant('{sys}\regsvr32.exe'),
    '/s /n /i:check-user "' + ExpandConstant('{app}\chengyi-tsf.dll') + '"', '',
    SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
end;

function AddKeyboard: Boolean;
var
  Code: Integer;
begin
  Result := ExecAsOriginalUser(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    KeyboardParams('Add'), '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
  if Result then Result := CheckKeyboard;
  if not Result then Log('Could not enable keyboard for the current user. Code ' + IntToStr(Code));
end;

function RetrySetup(const MessageText: String): Boolean;
begin
  Log(MessageText);
  Result := SuppressibleMsgBox(MessageText + ' 可重試，或取消後重新執行安裝程式修復。',
    mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
  if not Result then SetupIncomplete := True;
end;

function GetCustomSetupExitCode: Integer;
begin
  Result := 0;
  if SetupIncomplete then Result := 20;
end;

procedure RegisterInputMethod;
begin
  WizardForm.StatusLabel.Caption := 'Installing the Microsoft Visual C++ runtime...';
  InstallRedist('{#Arch}');
  InstallRedist('x86');
  WizardForm.StatusLabel.Caption := 'Registering the input method...';
  { An ARM64X package registers one forwarder for ARM64 and x64 programs. }
  if FileExists(ExpandConstant('{app}\chengyi-tsf-arm64.dll')) then
    RegisterDll(ExpandConstant('{sys}\regsvr32.exe'), '/n /i:arm64x', ExpandConstant('{app}\chengyi-tsf.dll'))
  else
    RegisterDll(ExpandConstant('{sys}\regsvr32.exe'), '', ExpandConstant('{app}\chengyi-tsf.dll'));
  RegisterDll(ExpandConstant('{syswow64}\regsvr32.exe'), '/n /i:com-only', ExpandConstant('{app}\x86\chengyi-tsf.dll'));
  { Adding the keyboard and starting the programs happen for the signed-in user. }
  if not RegKeyExists(HKLM64, 'SOFTWARE\Classes\CLSID\{1FC34C90-3112-45ED-9E84-DD4B5059E886}\InProcServer32') or
     not RegKeyExists(HKLM32, 'SOFTWARE\Classes\CLSID\{1FC34C90-3112-45ED-9E84-DD4B5059E886}\InProcServer32') then
    RaiseException('TSF 註冊不完整，請重新執行安裝程式。');
  while not AddKeyboard do
    if not RetrySetup('無法將澄意注音加入目前使用者的鍵盤清單。') then break;
end;

{ The previous version may not include users.ps1. Use the copy from setup. }
procedure RestoreDaemons;
var
  Lines: TArrayOfString;
  I: Integer;
begin
  if not RestorePending then exit;
  RestorePending := False;
  if not RunForUsers(ExpandConstant('{tmp}'), '-Action StartDaemons -List "' + DaemonUsers +
                     '"') then
    SuppressibleMsgBox('部分使用者的輸入法服務可能未啟動，請重新登入。', mbError, MB_OK, IDOK);
  if LoadStringsFromFile(DaemonUsers + '.results', Lines) then
    for I := 0 to GetArrayLength(Lines) - 1 do Log('Daemon: ' + Lines[I]);
end;

function StartAndCheckDaemon: Boolean;
var
  Code, I: Integer;
  Exe, Dir: String;
begin
  Dir := ExpandConstant('{app}');
  Exe := Dir + '\chengyi-ime-daemon.exe';
  Result := ExecAsOriginalUser(Exe, '', Dir, SW_HIDE, ewNoWait, Code);
  if not Result then exit;
  for I := 1 to 12 do begin
    Sleep(250);
    Result := ExecAsOriginalUser(Exe, '--check', Dir, SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
    if Result then exit;
  end;
  Log('Daemon check failed with code ' + IntToStr(Code));
end;

procedure StartPrograms;
var
  Code: Integer;
begin
  WizardForm.StatusLabel.Caption := '正在確認背景服務連線…';
  while not StartAndCheckDaemon do
    if not RetrySetup('背景服務未回應，請檢查防毒軟體及安裝目錄。') then break;
  { The manager's update button closes the manager and expects it back. }
  if ExpandConstant('{param:RELAUNCH|0}') = '1' then
    ExecAsOriginalUser(ExpandConstant('{app}\chengyi-ime-manager.exe'), '', ExpandConstant('{app}'), SW_SHOWNORMAL, ewNoWait, Code);
  { StopProcesses also closed the daemons of other people. }
  RestoreDaemons;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
    MoveFilesAside;
  if CurStep <> ssPostInstall then
    exit;
  CleanUpAsideFiles;
  try
#if FileExists(StageDir + "\models\model.gguf")
  if not FileExists(ExpandConstant('{app}\models\model.gguf')) or
     not FileExists(ExpandConstant('{app}\lexicon.bin')) or
     not FileExists(ExpandConstant('{app}\bigram.bin')) or
     not FileExists(ExpandConstant('{app}\english.txt')) or
     not FileExists(ExpandConstant('{app}\unigram.tsv')) then
    RaiseException('缺少必要詞庫或模型，請重新下載完整安裝程式。');
#endif
  { StopProcesses closed the daemon, so start it again even if a later step fails. An upgrade
    keeps the registration of the previous version. }
    RegisterInputMethod;
  finally
    StartPrograms;
  end;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID = wpFinished) and SetupIncomplete then
    WizardForm.FinishedLabel.Caption := '已安裝檔案，但輸入法尚未就緒。請重新執行安裝程式修復。';
end;

procedure DeinitializeSetup;
begin
  RestoreAsideFiles;
  RestoreDaemons;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep <> usUninstall then
    exit;
  StopProcesses;
  RunHidden(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), KeyboardParams('Remove'));
  { An administrator may be removing it from the account of someone else. }
  RunForUsers(ExpandConstant('{app}'), '-Action RemoveKeyboards');
  RunHidden(ExpandConstant('{syswow64}\regsvr32.exe'), '/s /u /n /i:com-only "' + ExpandConstant('{app}\x86\chengyi-tsf.dll') + '"');
  RunHidden(ExpandConstant('{sys}\regsvr32.exe'), '/s /u "' + ExpandConstant('{app}\chengyi-tsf.dll') + '"');
  { Otherwise files in use would be deleted on restart, even if a new version was installed by then. }
  MoveFilesAside;
  CleanUpAsideFiles;
end;
