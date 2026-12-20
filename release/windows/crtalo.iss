; Inno Setup installer script for Crtalo on Windows (per-user install, no admin required).
; Built by .github/workflows/release.yml via:
;   ISCC.exe /DAppVersion=0.2.0 /Odist release\windows\crtalo.iss

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{7B6F8A2E-9C41-4D83-B8E1-6A9F0C1D3B5E}
AppName=Crtalo
AppVersion={#AppVersion}
AppPublisher=Crtalo
AppPublisherURL=https://crtalo.app
AppSupportURL=https://github.com/Kristijan-K/crtalo
AppUpdatesURL=https://github.com/Kristijan-K/crtalo/releases
DefaultDirName={localappdata}\Programs\Crtalo
DefaultGroupName=Crtalo
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DisableProgramGroupPage=yes
OutputBaseFilename=Crtalo-Setup-{#AppVersion}-x86_64
SetupIconFile=..\..\assets\icon\crtalo.ico
UninstallDisplayIcon={app}\crtalo.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "Add Crtalo to your user PATH (for running crtalo in a terminal)"; GroupDescription: "Terminal:"

[Files]
Source: "..\..\target\release\crtalo.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\crtalo-cli.exe"; DestDir: "{app}"; DestName: "crtalo.com"; Flags: ignoreversion
; The browser viewer the service serves: web/index.html plus its wasm and assets,
; installed beside crtalo.exe where the service looks for it (<exe>/web).
Source: "..\..\target\web\*"; DestDir: "{app}\web"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{userprograms}\Crtalo"; Filename: "{app}\crtalo.exe"
Name: "{userdesktop}\Crtalo"; Filename: "{app}\crtalo.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: addtopath; Check: NeedsAddPath(ExpandConstant('{app}'))

[Run]
Filename: "{app}\crtalo.exe"; Description: "{cm:LaunchProgram,Crtalo}"; Flags: nowait postinstall skipifsilent

[Code]
function NeedsAddPath(Param: string): boolean;
var
  OrigPath: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
  begin
    Result := True;
    exit;
  end;
  Result := Pos(';' + Lowercase(Param) + ';', ';' + Lowercase(OrigPath) + ';') = 0;
end;
