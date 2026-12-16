; SPDX-FileCopyrightText: 2026 Christopher Anders
; SPDX-License-Identifier: GPL-2.0-or-later

; Setup for netmorph, built with Inno Setup 7. Details: docs/installer.md
;
; Built by scripts/Build-Installer.ps1, which builds the programs, copies them into a staging folder and passes:
;   /DAppVersion=<version>    version of the programs, may carry a suffix such as 0.2.0-beta
;   /DFileVersion=<x.y.z>     numeric version for the version resource of Setup
;   /DStagingDir=<path>       folder with netmorph-app.exe, netmorph.exe, netmorph-service.exe, the policy templates and
;                             the license texts

#ifndef AppVersion
  #error AppVersion is not defined. Build with scripts/Build-Installer.ps1.
#endif
#ifndef FileVersion
  #define FileVersion AppVersion
#endif
#ifndef StagingDir
  #error StagingDir is not defined. Build with scripts/Build-Installer.ps1.
#endif

#define AppName "netmorph"
#define Publisher "Christopher Anders"
; Never change: Setup finds an existing installation through this ID.
#define AppId "{{3C9E5B1A-7D42-4F0E-B6A8-2E91D4C07F35}"
#define AppExe "netmorph-app.exe"
#define ServiceExe "netmorph-service.exe"
; Same as APP_USER_MODEL_ID in netmorph-app; GPUI registers it for notifications.
#define AppUserModelId "netmorph.app"
#define UninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\" + AppId + "_is1"

[Setup]
AppId={#AppId}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#Publisher}
AppCopyright=Copyright (C) 2026 {#Publisher}
VersionInfoVersion={#FileVersion}
VersionInfoProductName={#AppName}
VersionInfoDescription={#AppName} Setup
SetupArchitecture=x64
MinVersion=10.0.26100
PrivilegesRequired=admin
DefaultDirName={autopf}\{#AppName}
; The service may only run from below Program Files (see docs/service.md); PrepareToInstall checks /DIR=.
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=no
UsePreviousTasks=yes
WizardStyle=modern
; Icon of Setup and Uninstall and the image at the top of the wizard, built by scripts/Build-Icons.ps1.
SetupIconFile=..\assets\netmorph.ico
WizardSmallImageFile=..\assets\wizard\netmorph-58.png,..\assets\wizard\netmorph-77.png,..\assets\wizard\netmorph-97.png,..\assets\wizard\netmorph-116.png,..\assets\wizard\netmorph-124.png,..\assets\wizard\netmorph-143.png,..\assets\wizard\netmorph-159.png
; License and source notice. The GPL needs no acceptance, so it is an information page, not a license page.
InfoBeforeFile={#StagingDir}\LICENSE.txt
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
OutputBaseFilename={#AppName}-{#AppVersion}-setup
Compression=lzma2/max
SolidCompression=yes
ChangesEnvironment=yes
; GPUI ends the app on WM_ENDSESSION from the Restart Manager; force covers an app that does not respond.
CloseApplications=force
; Only the app needs closing: Setup stops the service itself. System services such as the cryptographic
; services briefly hold the programs after they were written; checking those would abort a silent update.
CloseApplicationsFilter={#AppExe}
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"

[CustomMessages]
en.AutostartTask=Start netmorph when I sign in to Windows
de.AutostartTask=netmorph bei der Anmeldung an Windows starten
en.AutostartAllTask=Start netmorph for all users of this computer
de.AutostartAllTask=netmorph für alle Benutzer dieses Computers starten
en.ServiceStatus=Setting up the netmorph service...
de.ServiceStatus=Dienst von netmorph wird eingerichtet...
en.ServiceFailed=The netmorph service could not be set up (exit code %1).%n%n%2%nThe programs are installed, but cannot change settings until the service runs. Run "netmorph-service install" as administrator in %3 to retry.
de.ServiceFailed=Der Dienst von netmorph konnte nicht eingerichtet werden (Exit-Code %1).%n%n%2%nDie Programme sind installiert, können aber erst Einstellungen ändern, wenn der Dienst läuft. Zum erneuten Versuch "netmorph-service install" als Administrator in %3 ausführen.
en.DeploymentStatus=Applying profiles and settings...
de.DeploymentStatus=Profile und Einstellungen werden übernommen...
en.DeploymentFailed=The profiles and settings could not be applied (exit code %1).%n%n%2%nThe programs and the service are installed.
de.DeploymentFailed=Die Profile und Einstellungen konnten nicht übernommen werden (Exit-Code %1).%n%n%2%nDie Programme und der Dienst sind installiert.
en.FileMissing=The file %1 does not exist. Nothing was installed.
de.FileMissing=Die Datei %1 ist nicht vorhanden. Es wurde nichts installiert.
en.LocationNotAllowed=netmorph can only be installed below %1, because its service runs with system rights.
de.LocationNotAllowed=netmorph kann nur unterhalb von %1 installiert werden, weil sein Dienst mit Systemrechten läuft.

[Tasks]
Name: "autostart"; Description: "{cm:AutostartTask}"; Check: not IsUpgrade
Name: "autostartall"; Description: "{cm:AutostartAllTask}"; Flags: unchecked
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#StagingDir}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\netmorph.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\{#ServiceExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\policy\*"; DestDir: "{app}\policy"; Flags: ignoreversion recursesubdirs
Source: "{#StagingDir}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\RUST-LIBRARY-LICENSES.html"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; The AppUserModelID ties notifications of the app to this shortcut.
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; AppUserModelID: "{#AppUserModelId}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; Same value as the app's setting "Start with Windows" (netmorph-platform::autostart), for the account that runs Setup.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#AppName}"; ValueData: """{app}\{#AppExe}"" --tray"; Tasks: autostart and not autostartall
; The same for every account. CurStepChanged removes it if the task is not selected.
Root: HKLM; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#AppName}"; ValueData: """{app}\{#AppExe}"" --tray"; Flags: uninsdeletevalue; Tasks: autostartall
; The command line netmorph.exe is put on the system PATH; Uninstall removes it again (RemoveFromPath).
Root: HKLM; Subkey: "SYSTEM\CurrentControlSet\Control\Session Manager\Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: NeedsAddPath(ExpandConstant('{app}'))

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent runasoriginaluser

[UninstallDelete]
; The setup and log of the last update through the service.
Type: filesandordirs; Name: "{app}\updates"

[UninstallRun]
; Stops and removes the service before its files are deleted. Succeeds if the service is not installed.
Filename: "{app}\{#ServiceExe}"; Parameters: "uninstall"; Flags: runhidden waituntilterminated; RunOnceId: "UninstallService"

[Code]
const
  EnvironmentKey = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  StartupApprovedKey = 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run';
  NotificationKey = 'Software\Classes\AppUserModelId\{#AppUserModelId}';
  ServiceSetupFailedExitCode = 100;
  DeploymentFailedExitCode = 101;

var
  Upgrade: Boolean;
  ServiceStopped: Boolean;
  ServiceSetupStarted: Boolean;
  ServiceSetupFailed: Boolean;
  DeploymentFailed: Boolean;

function GetCurrentProcessId: DWORD;
  external 'GetCurrentProcessId@kernel32.dll stdcall';
function ProcessIdToSessionId(ProcessId: DWORD; var SessionId: DWORD): BOOL;
  external 'ProcessIdToSessionId@kernel32.dll stdcall';

function IsUpgrade: Boolean;
begin
  Result := Upgrade;
end;

function InitializeSetup: Boolean;
begin
  Upgrade := RegKeyExists(HKLM, '{#UninstallKey}');
  Result := True;
end;

{ Returns whether the command line contains the switch, e.g. /REMOVEDATA. }
function HasSwitch(const Name: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), Name) = 0 then
    begin
      Result := True;
      Exit;
    end;
end;

function IsBelowProgramFiles(const Dir: String): Boolean;
var
  Root: String;
begin
  Root := AddBackslash(ExpandConstant('{commonpf64}'));
  Result := (Length(Dir) > Length(Root)) and (CompareText(Copy(AddBackslash(Dir), 1, Length(Root)), Root) = 0)
    and (Pos('..', Dir) = 0);
end;

function NeedsAddPath(const Dir: String): Boolean;
var
  Path: String;
begin
  if not RegQueryStringValue(HKLM, EnvironmentKey, 'Path', Path) then
  begin
    Result := True;
    Exit;
  end;
  Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Path) + ';') = 0;
end;

procedure RemoveFromPath(const Dir: String);
var
  Path: String;
  Index: Integer;
begin
  if not RegQueryStringValue(HKLM, EnvironmentKey, 'Path', Path) then
    Exit;
  Path := ';' + Path + ';';
  Index := Pos(';' + Uppercase(Dir) + ';', Uppercase(Path));
  if Index = 0 then
    Exit;
  Delete(Path, Index, Length(Dir) + 1);
  Path := Copy(Path, 2, Length(Path) - 2);
  RegWriteExpandStringValue(HKLM, EnvironmentKey, 'Path', Path);
end;

{ The file of a parameter such as /PROFILES=<file>, empty without it. A relative path starts at the folder
  of Setup, because software deployment does not set the current folder reliably. }
function DeploymentFile(const Name: String): String;
begin
  Result := RemoveQuotes(Trim(ExpandConstant('{param:' + Name + '|}')));
  if (Result <> '') and (Copy(Result, 2, 1) <> ':') and (Copy(Result, 1, 2) <> '\\') then
    Result := AddBackslash(ExpandConstant('{src}')) + Result;
end;

{ Returns whether the file of the parameter exists or the parameter is missing. }
function DeploymentFileIsThere(const Name: String; var Message: String): Boolean;
var
  Path: String;
begin
  Path := DeploymentFile(Name);
  Result := (Path = '') or FileExists(Path);
  if not Result then
    Message := FmtMessage(CustomMessage('FileMissing'), [Path]);
end;

{ Ends the app in the sessions of other users. The Restart Manager closes programs only in the session of
  Setup, which is none of a user if the service or a software deployment runs Setup. }
procedure EndAppInOtherSessions;
var
  Session: DWORD;
  ResultCode: Integer;
begin
  if not ProcessIdToSessionId(GetCurrentProcessId, Session) then
    Exit;
  Exec(ExpandConstant('{sys}\taskkill.exe'), Format('/F /FI "IMAGENAME eq {#AppExe}" /FI "SESSION ne %d"', [Session]),
    '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Log(Format('Ending the app in other sessions than %d returned %d.', [Session, ResultCode]));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ServicePath: String;
  ResultCode: Integer;
begin
  Result := '';
  if not DeploymentFileIsThere('PROFILES', Result) or not DeploymentFileIsThere('SETTINGS', Result) then
    Exit;
  if not IsBelowProgramFiles(ExpandConstant('{app}')) then
  begin
    Result := FmtMessage(CustomMessage('LocationNotAllowed'), [ExpandConstant('{commonpf64}')]);
    Exit;
  end;

  { Stops the service of the previous version so that its program can be replaced. The service stays
    installed; "install" after copying updates its configuration and starts it again. }
  ServicePath := ExpandConstant('{app}\{#ServiceExe}');
  if FileExists(ServicePath) then
  begin
    Exec(ServicePath, 'stop', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Log(Format('Stopping the service returned %d.', [ResultCode]));
    ServiceStopped := ResultCode = 0;
    EndAppInOtherSessions;
  end;
end;

{ Starts the service of the previous version again if Setup stopped it and then ended before installing,
  e.g. because it was canceled or could not close the app. }
procedure DeinitializeSetup;
var
  ServicePath: String;
  ResultCode: Integer;
begin
  ServicePath := ExpandConstant('{app}\{#ServiceExe}');
  if ServiceStopped and not ServiceSetupStarted and FileExists(ServicePath) then
  begin
    Exec(ServicePath, 'start', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Log(Format('Setup did not complete; starting the previous service returned %d.', [ResultCode]));
  end;
end;

procedure InstallService;
var
  AppDir: String;
  ResultCode: Integer;
  Output: TExecOutput;
begin
  ServiceSetupStarted := True;
  AppDir := ExpandConstant('{app}');
  WizardForm.StatusLabel.Caption := CustomMessage('ServiceStatus');
  if ExecAndCaptureOutput(AppDir + '\{#ServiceExe}', 'install', AppDir, SW_HIDE, ewWaitUntilTerminated, ResultCode, Output)
    and (ResultCode = 0) then
  begin
    Log('The service is installed and running.');
    Exit;
  end;

  ServiceSetupFailed := True;
  Log(Format('Setting up the service failed with exit code %d: %s', [ResultCode, StringJoin(#13#10, Output.StdErr)]));
  SuppressibleMsgBox(FmtMessage(CustomMessage('ServiceFailed'), [IntToStr(ResultCode), StringJoin(#13#10, Output.StdErr), AppDir]),
    mbError, MB_OK, IDOK);
end;

{ Hands the files of /PROFILES and /SETTINGS to the service. }
procedure ApplyDeployment;
var
  Profiles, Settings, Parameters: String;
  ResultCode: Integer;
  Output: TExecOutput;
begin
  Profiles := DeploymentFile('PROFILES');
  Settings := DeploymentFile('SETTINGS');
  if (Profiles = '') and (Settings = '') then
    Exit;
  Parameters := 'deploy apply';
  if Profiles <> '' then
    Parameters := Parameters + ' --profiles "' + Profiles + '"';
  if Settings <> '' then
    Parameters := Parameters + ' --settings "' + Settings + '"';

  WizardForm.StatusLabel.Caption := CustomMessage('DeploymentStatus');
  if ExecAndCaptureOutput(ExpandConstant('{app}\netmorph.exe'), Parameters, ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode, Output)
    and (ResultCode = 0) then
  begin
    Log('Deployment applied: ' + StringJoin('; ', Output.StdOut));
    Exit;
  end;

  DeploymentFailed := True;
  Log(Format('Applying the deployment failed with exit code %d: %s', [ResultCode, StringJoin(#13#10, Output.StdErr)]));
  SuppressibleMsgBox(FmtMessage(CustomMessage('DeploymentFailed'), [IntToStr(ResultCode), StringJoin(#13#10, Output.StdErr)]),
    mbError, MB_OK, IDOK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    if not WizardIsTaskSelected('autostartall') then
      RegDeleteValue(HKLM, RunKey, '{#AppName}');
    InstallService;
    if not ServiceSetupFailed then
      ApplyDeployment;
  end;
end;

function GetCustomSetupExitCode: Integer;
begin
  if ServiceSetupFailed then
    Result := ServiceSetupFailedExitCode
  else if DeploymentFailed then
    Result := DeploymentFailedExitCode
  else
    Result := 0;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ResultCode: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    RemoveFromPath(ExpandConstant('{app}'));

    { Uninstall has no Restart Manager; a running app would keep its files until the next restart. }
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM {#AppExe}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Log(Format('Ending running apps returned %d.', [ResultCode]));
  end;

  if CurUninstallStep = usPostUninstall then
  begin
    { Settings of the account that runs Uninstall. Other accounts keep theirs; a leftover autostart entry
      points to a missing program and does nothing. }
    RegDeleteValue(HKCU, RunKey, '{#AppName}');
    RegDeleteValue(HKCU, StartupApprovedKey, '{#AppName}');
    RegDeleteValue(HKLM, StartupApprovedKey, '{#AppName}');
    RegDeleteKeyIncludingSubkeys(HKCU, NotificationKey);

    if HasSwitch('/REMOVEDATA') then
    begin
      Log('Removing profiles, backups and log (/REMOVEDATA).');
      DelTree(ExpandConstant('{commonappdata}\{#AppName}'), True, True, True);
      DelTree(ExpandConstant('{localappdata}\{#AppName}'), True, True, True);
    end;
  end;
end;
