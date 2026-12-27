; Instalador do Windows. Não compile direto: use installer/build.ps1, que passa a versão e os caminhos.

#ifndef AppVersion
  #error Use installer/build.ps1
#endif

[Setup]
; Identifica o app entre versões: nunca mude, ou a atualização vira uma segunda instalação.
AppId={{6E0B1D0A-5C1B-4E0B-9B57-2F1A7C3D8E46}
AppName=Ars et Labor
AppVersion={#AppVersion}
AppPublisher=Ars et Labor
AppPublisherURL=https://github.com/vkama/ars-et-labor
VersionInfoVersion={#AppVersion}
; Só para o usuário atual, sem pedir administrador.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Ars et Labor
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
LicenseFile=..\LICENSE
SetupIconFile=..\crates\app\assets\icon.ico
UninstallDisplayIcon={app}\ars-et-labor.exe
UninstallDisplayName=Ars et Labor
; O app aberto, ou o servidor MCP, impede trocar o executável: o instalador pede para fechá-los.
CloseApplications=yes
RestartApplications=no
Compression=lzma2/max
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=ars-et-labor-{#AppVersion}-windows-x64

[Languages]
Name: "pt"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\NOTICE"; DestDir: "{app}"; DestName: "NOTICE.txt"; Flags: ignoreversion
Source: "{#Licenses}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Ars et Labor"; Filename: "{app}\ars-et-labor.exe"
Name: "{autodesktop}\Ars et Labor"; Filename: "{app}\ars-et-labor.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\ars-et-labor.exe"; Description: "{cm:LaunchProgram,Ars et Labor}"; Flags: nowait postinstall skipifsilent

[Code]
{ O Windows não deixa abrir para escrita um executável em uso. }
function InUse(FileName: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := False;
  if not FileExists(FileName) then
    Exit;
  try
    Stream := TFileStream.Create(FileName, fmOpenReadWrite);
    Stream.Free;
  except
    Result := True;
  end;
end;

function InitializeUninstall(): Boolean;
begin
  Result := True;
  while Result and InUse(ExpandConstant('{app}\ars-et-labor.exe')) do
    Result := SuppressibleMsgBox('O Ars et Labor está aberto, ou em uso por um cliente MCP, como o Claude Code. ' +
      'Feche-os e tente de novo.', mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;
