; Builds the Windows installer: iscc /DVersion=0.1.0 installer\levalune.iss
; It installs for the current user only, so it needs no administrator rights.
#ifndef Version
  #define Version "0.0.0"
#endif

[Setup]
AppId={{6E0B7C1D-3B5C-4C55-9C0E-7A1F4B0E9D52}
AppName=Levalune
AppVersion={#Version}
AppVerName=Levalune {#Version}
AppPublisher=Levalune
AppPublisherURL=https://github.com/rlsn/levalune
AppSupportURL=https://github.com/rlsn/levalune/issues
VersionInfoVersion={#Version}
SourceDir=..
OutputDir=target\dist
OutputBaseFilename=Levalune-{#Version}-setup
SetupIconFile=art\levalune.ico
UninstallDisplayIcon={app}\levalune-app.exe
PrivilegesRequired=lowest
DefaultDirName={autopf}\Levalune
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
ChangesEnvironment=yes
; The code below closes Levalune itself, which saves the song first.
CloseApplications=no

[Tasks]
Name: desktop; Description: "Put a shortcut on the desktop"; Flags: unchecked
Name: path; Description: "Let agents and terminals run ""levalune"" by name (adds it to PATH)"

[Files]
Source: "target\release\levalune-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "target\release\levalune.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "target\dist\THIRD-PARTY.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Levalune"; Filename: "{app}\levalune-app.exe"
Name: "{autodesktop}\Levalune"; Filename: "{app}\levalune-app.exe"; Tasks: desktop

[Run]
Filename: "{app}\levalune-app.exe"; Description: "Open Levalune"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\levalune.old*.exe"

[Messages]
ConfirmUninstall=Remove %1 from this PC?%n%nYour songs stay where they are, in Documents\Levalune.

[Code]
const
  WebViewKey = 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

procedure CloseLevalune;
var Code: Integer;
begin
  if FileExists(ExpandConstant('{app}\levalune-app.exe')) then
    Exec(ExpandConstant('{app}\levalune-app.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

{ An agent may be connected through levalune.exe. Windows lets a running program be renamed but not replaced. }
procedure StepAside(Source, Target: String);
var I: Integer; T: String;
begin
  if not FileExists(Source) then exit;
  for I := 0 to 9 do begin
    T := Target + IntToStr(I) + '.exe';
    { This fails while an agent still runs a copy that stepped aside before, so try the next name. }
    DeleteFile(T);
    if not FileExists(T) and RenameFile(Source, T) then exit;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseLevalune;
  StepAside(ExpandConstant('{app}\levalune.exe'), ExpandConstant('{app}\levalune.old'));
  Result := '';
end;

function HasWebView: Boolean;
var V: String;
begin
  Result := (RegQueryStringValue(HKLM32, 'SOFTWARE\' + WebViewKey, 'pv', V) or RegQueryStringValue(HKCU, 'Software\' + WebViewKey, 'pv', V)) and (V <> '') and (V <> '0.0.0.0');
end;

{ Windows 11 always has WebView2, which draws the window. Some Windows 10 PCs do not. }
procedure AddWebView;
var Code: Integer;
begin
  try
    DownloadTemporaryFile('https://go.microsoft.com/fwlink/p/?LinkId=2124703', 'webview2.exe', '', nil);
    Exec(ExpandConstant('{tmp}\webview2.exe'), '/silent /install', '', SW_HIDE, ewWaitUntilTerminated, Code);
  except
  end;
  if not HasWebView then
    SuppressibleMsgBox('Levalune needs Microsoft WebView2 to show its window, and it could not be installed. Get it from https://developer.microsoft.com/microsoft-edge/webview2 and then open Levalune.', mbInformation, MB_OK, IDOK);
end;

{ Adds this folder to the end of the user's PATH, or takes it out and leaves the rest exactly as it was. }
procedure SetOnPath(Wanted: Boolean);
var Path, Dir: String; I: Integer;
begin
  Dir := ExpandConstant('{app}');
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Path) then begin
    { Never write over a PATH that is there but could not be read. }
    if RegValueExists(HKCU, 'Environment', 'Path') then exit;
    Path := '';
  end;
  I := Pos(';' + Lowercase(Dir) + ';', ';' + Lowercase(Path) + ';');
  if Wanted = (I > 0) then exit;
  if Wanted then begin
    if Path = '' then Path := Dir
    else if Path[Length(Path)] = ';' then Path := Path + Dir + ';'
    else Path := Path + ';' + Dir;
  end
  else if I + Length(Dir) <= Length(Path) then Delete(Path, I, Length(Dir) + 1)
  else if I > 1 then Delete(Path, I - 1, Length(Dir) + 1)
  else Path := '';
  { This keeps the kind of value that is already there. }
  RegWriteStringValue(HKCU, 'Environment', 'Path', Path);
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if Step = ssPostInstall then begin
    SetOnPath(WizardIsTaskSelected('path'));
    if not HasWebView then AddWebView;
  end;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var I: Integer;
begin
  if Step = usUninstall then begin
    CloseLevalune;
    StepAside(ExpandConstant('{app}\levalune.exe'), ExpandConstant('{%TEMP}\levalune.removed'));
    for I := 0 to 9 do StepAside(ExpandConstant('{app}\levalune.old') + IntToStr(I) + '.exe', ExpandConstant('{%TEMP}\levalune.removed'));
    SetOnPath(False);
  end;
end;
