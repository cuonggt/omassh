; The Windows installer, compiled by desktop-windows.sh. It installs for one
; person, so it asks for no administrator.
[Setup]
AppId=dev.omassh.desktop
AppName=Omassh
AppVersion={#Version}
AppPublisher=Omassh
AppPublisherURL=https://github.com/cuonggt/omassh
VersionInfoVersion={#Version}
SetupIconFile=..\crates\omassh-app\assets\omassh.ico
UninstallDisplayName=Omassh
UninstallDisplayIcon={app}\omassh.exe
DefaultDirName={autopf}\Omassh
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 11. The OpenSSH that older ones come with can hang after a login,
; and pty.rs cannot wake it there.
MinVersion=10.0.22000
; Setup would offer to close whatever runs from the program, and end every
; session with it.
CloseApplications=no
OutputBaseFilename=Omassh-{#Version}-windows-setup
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "{#Files}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\Omassh"; Filename: "{app}\omassh.exe"

[Run]
Filename: "{app}\omassh.exe"; Description: "Open Omassh"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\omassh-old-*.exe"

[Code]
{ The program, and older ones that an update left to their sessions. }
function Programs: TArrayOfString;
var
  Found: TFindRec;
begin
  if FindFirst(ExpandConstant('{app}\omassh*.exe'), Found) then
    try
      repeat
        SetArrayLength(Result, GetArrayLength(Result) + 1);
        Result[GetArrayLength(Result) - 1] := ExpandConstant('{app}\') + Found.Name;
      until not FindNext(Found);
    finally
      FindClose(Found);
    end;
end;

function Running(Name: String): Boolean;
begin
  Result := False;
  try
    TFileStream.Create(Name, fmOpenReadWrite).Free;
  except
    Result := True;
  end;
end;

{ Sessions and tunnels run from the program file. Windows lets nobody replace
  it while they do, but it can get another name. The first update after they
  ended takes it away. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Current, Aside: String;
  Known: TArrayOfString;
  I: Integer;
begin
  Current := ExpandConstant('{app}\omassh.exe');
  Known := Programs;
  for I := 0 to GetArrayLength(Known) - 1 do
    if CompareText(Known[I], Current) <> 0 then
      DeleteFile(Known[I]);
  if FileExists(Current) and Running(Current) then
  begin
    I := 1;
    repeat
      Aside := ExpandConstant('{app}\omassh-old-') + IntToStr(I) + '.exe';
      I := I + 1;
    until not FileExists(Aside);
    if not RenameFile(Current, Aside) then
      Result := 'Another program is using Omassh. Close it and try again.';
  end;
end;

function InitializeUninstall: Boolean;
var
  Known: TArrayOfString;
  I: Integer;
begin
  Result := False;
  while not Result do
  begin
    Result := True;
    Known := Programs;
    for I := 0 to GetArrayLength(Known) - 1 do
      if Running(Known[I]) then
        Result := False;
    if not Result then
      if SuppressibleMsgBox('Omassh is still running. Close it, and end its sessions and tunnels first.',
        mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
        Exit;
  end;
end;
