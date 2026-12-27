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
Filename: "{app}\ars-et-labor.exe"; Flags: nowait; Check: Updating

[Code]
var
  Installed: Boolean;

{ O próprio app abriu o instalador, com /atualizar=1 (crates/core/src/update.rs), e está fechando. }
function Updating(): Boolean;
begin
  Result := ExpandConstant('{param:atualizar|0}') = '1';
end;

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

{ Os servidores MCP ainda salvam o que fazem depois que a janela fecha: espera, em vez de encerrá-los. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Exe: String;
  Tries: Integer;
begin
  Result := '';
  if not Updating then
    Exit;
  Exe := ExpandConstant('{app}\ars-et-labor.exe');
  repeat
    Tries := 0;
    while InUse(Exe) and (Tries < 60) do
    begin
      Sleep(500);
      Tries := Tries + 1;
    end;
    if not InUse(Exe) then
      Exit;
  until SuppressibleMsgBox('O Ars et Labor ainda está aberto em outra janela, ou em uso por um cliente MCP, ' +
    'como o Claude Code. Feche-os e tente de novo.', mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY;
  Result := 'O Ars et Labor não foi atualizado, porque continua aberto.';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    Installed := True;
end;

{ Se a atualização falhar, quem estava usando o app não fica sem ele. }
procedure DeinitializeSetup();
var
  Code: Integer;
begin
  if Updating and not Installed then
  try
    Exec(ExpandConstant('{app}\ars-et-labor.exe'), 'atualizacao-falhou', '', SW_SHOWNORMAL, ewNoWait, Code);
  except
    { Falhou antes de saber a pasta: não há o que abrir. }
  end;
end;

function InitializeUninstall(): Boolean;
begin
  Result := True;
  while Result and InUse(ExpandConstant('{app}\ars-et-labor.exe')) do
    Result := SuppressibleMsgBox('O Ars et Labor está aberto, ou em uso por um cliente MCP, como o Claude Code. ' +
      'Feche-os e tente de novo.', mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;
