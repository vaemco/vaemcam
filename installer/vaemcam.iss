#ifndef AppVersion
  #define AppVersion "0.2.0-pre-alpha"
#endif
#ifndef OutputBaseFilename
  #define OutputBaseFilename "vaemCam-0.2.0-pre-alpha-windows-x64-setup"
#endif

[Setup]
AppId={{92F4D485-1942-4F24-B1F3-627C6E69C421}
AppName=vaemCam
AppVersion={#AppVersion}
AppPublisher=vaemCam Contributors
AppPublisherURL=https://github.com/vaemco/vaemcam
AppSupportURL=https://github.com/vaemco/vaemcam/issues
AppUpdatesURL=https://github.com/vaemco/vaemcam/releases
DefaultDirName={autopf}\vaemCam
DefaultGroupName=vaemCam
DisableProgramGroupPage=yes
MinVersion=10.0.22000
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
LicenseFile=..\LICENSE
InfoBeforeFile=PRE_INSTALL_NOTES.txt
SetupIconFile=..\assets\vaemcam.ico
UninstallDisplayIcon={app}\vaemcam.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
OutputDir=..\dist
OutputBaseFilename={#OutputBaseFilename}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\vaemcam.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\vaemcam-camera.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\vaemcam-source.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\vaemCam"; Filename: "{app}\vaemcam.exe"; Parameters: "--show"
Name: "{group}\Uninstall vaemCam"; Filename: "{uninstallexe}"
Name: "{autodesktop}\vaemCam"; Filename: "{app}\vaemcam.exe"; Parameters: "--show"; Tasks: desktopicon

[Registry]
Root: HKLM64; Subkey: "SOFTWARE\Classes\CLSID\{{92f4d485-1942-4f24-b1f3-627c6e69c421}"; Flags: uninsdeletekey
Root: HKLM64; Subkey: "SOFTWARE\Classes\CLSID\{{92f4d485-1942-4f24-b1f3-627c6e69c421}\InprocServer32"; ValueType: string; ValueName: ""; ValueData: "{app}\vaemcam-source.dll"; Flags: uninsdeletekey
Root: HKLM64; Subkey: "SOFTWARE\Classes\CLSID\{{92f4d485-1942-4f24-b1f3-627c6e69c421}\InprocServer32"; ValueType: string; ValueName: "ThreadingModel"; ValueData: "Both"

[Run]
Filename: "{app}\vaemcam-camera.exe"; Parameters: "install"; Flags: runasoriginaluser runhidden waituntilterminated; StatusMsg: "Registering vaemCam virtual camera..."
Filename: "{app}\vaemcam.exe"; Parameters: "--show"; Description: "Launch vaemCam"; Flags: nowait postinstall skipifsilent runasoriginaluser

[UninstallRun]
Filename: "{app}\vaemcam-camera.exe"; Parameters: "remove"; Flags: runasoriginaluser runhidden waituntilterminated; RunOnceId: "RemoveVirtualCamera"

[Code]
var
  RestartFrameServer: Boolean;

function IsFrameServerRunning(): Boolean;
var
  ResultCode: Integer;
begin
  Result := False;
  if Exec(ExpandConstant('{sys}\cmd.exe'), '/C sc.exe query FrameServer | findstr /C:"RUNNING" >nul', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    Result := (ResultCode = 0);
end;

procedure StopFrameServerIfRunning();
var
  ResultCode: Integer;
  Attempt: Integer;
begin
  RestartFrameServer := False;
  if IsFrameServerRunning() then
  begin
    RestartFrameServer := True;
    Exec(ExpandConstant('{sys}\sc.exe'), 'stop FrameServer', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    for Attempt := 1 to 10 do
    begin
      if not IsFrameServerRunning() then
        Break;
      Sleep(500);
    end;
  end;
end;

procedure StartFrameServerIfNeeded();
var
  ResultCode: Integer;
begin
  if RestartFrameServer then
  begin
    Exec(ExpandConstant('{sys}\sc.exe'), 'start FrameServer', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    RestartFrameServer := False;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopFrameServerIfRunning();
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    StartFrameServerIfNeeded();
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    StopFrameServerIfRunning()
  else if CurUninstallStep = usPostUninstall then
    StartFrameServerIfNeeded();
end;
