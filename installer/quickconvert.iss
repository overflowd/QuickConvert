; QuickConvert Per-User Windows Installer (Inno Setup 6)
; Requires no Administrator privileges (installs to %LocalAppData%\QuickConvert).

#define MyAppName "QuickConvert"
#define MyAppVersion "0.4.3"
#define MyAppPublisher "Atalay Çelik"
#define MyAppURL "https://github.com/overflowd/QuickConvert"
#define MyAppExeName "quickconvert.exe"

[Setup]
AppId={{8E4C7A2D-5F1B-4C9E-9A3D-2E6F8B1C4D7A}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={localappdata}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\crates\qc-app\assets\quickconvert.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
OutputDir=Output
OutputBaseFilename=QuickConvert-Setup-{#MyAppVersion}-x64
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Parameters: "settings"; WorkingDir: "{app}"; IconFilename: "{app}\{#MyAppExeName}"; AppUserModelID: "QuickConvert.App"; Comment: "Configure QuickConvert formats, visibility modes, and engines"

[Run]
Filename: "{app}\{#MyAppExeName}"; Parameters: "register"; Flags: runhidden waituntilterminated; StatusMsg: "Registering Windows Explorer context menu..."

[UninstallRun]
Filename: "{app}\{#MyAppExeName}"; Parameters: "unregister"; Flags: runhidden waituntilterminated; RunOnceId: "UnregisterQuickConvert"

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  EnginesDir: String;
  SettingsDir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    EnginesDir := ExpandConstant('{localappdata}\QuickConvert\engines');
    SettingsDir := ExpandConstant('{userappdata}\QuickConvert');
    if DirExists(EnginesDir) or DirExists(SettingsDir) then
    begin
      if SuppressibleMsgBox(
        'Do you also want to delete cached conversion engines (' + EnginesDir + ') and user settings (' + SettingsDir + ')?',
        mbConfirmation,
        MB_YESNO or MB_DEFBUTTON2,
        IDNO
      ) = IDYES then
      begin
        if DirExists(EnginesDir) then
          DelTree(EnginesDir, True, True, True);
        if DirExists(SettingsDir) then
          DelTree(SettingsDir, True, True, True);
        RemoveDir(ExpandConstant('{localappdata}\QuickConvert'));
      end;
    end;
  end;
end;
