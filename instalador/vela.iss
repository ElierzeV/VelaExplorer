; Instalador de Vela (Inno Setup 6)
; Genera Vela-Setup.exe: instala por usuario (sin admin), crea accesos directos
; y se registra en "Agregar o quitar programas" con desinstalador.

#define MyAppName "Vela"
#define MyAppVersion "0.1.0"
#define MyAppExeName "vela.exe"
#define SrcDir "C:\_Proyectos\_VelaExplorer\Vela\codigo"
#define SrcExe SrcDir + "\target\release\vela.exe"
#define SrcIcon SrcDir + "\recursos\vela.ico"

[Setup]
AppId={{ECBF1ECA-AC73-40F3-A2BB-CA3BD0EC41F2}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppName}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName} {#MyAppVersion}
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#SrcDir}\instalador
OutputBaseFilename=Vela-Setup
SetupIconFile={#SrcIcon}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SrcExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\Desinstalar {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#MyAppName}}"; Flags: nowait postinstall skipifsilent

[Code]
const
  WV2_CLIENT = 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

function PvValido(Raiz: Integer; const Clave: String): Boolean;
var
  Pv: String;
begin
  Result := False;
  if RegQueryStringValue(Raiz, Clave, 'pv', Pv) then
    Result := (Pv <> '') and (Pv <> '0.0.0.0');
end;

function WebView2Instalado(): Boolean;
begin
  Result :=
    PvValido(HKLM, 'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}') or
    PvValido(HKLM, WV2_CLIENT) or
    PvValido(HKCU, WV2_CLIENT);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and (not WebView2Instalado()) then
    MsgBox('Vela necesita el runtime de Microsoft Edge WebView2, que no parece estar instalado en este equipo.' + #13#10#13#10 +
           'Casi siempre ya viene con Windows 10/11. Si Vela no abre, instalalo gratis (Evergreen Standalone) desde:' + #13#10 +
           'https://go.microsoft.com/fwlink/p/?LinkId=2124703',
           mbInformation, MB_OK);
end;
