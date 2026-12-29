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
Type: files; Name: "{app}\levalune.old.exe"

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
procedure StepAside(Target: String);
begin
  DeleteFile(Target);
  RenameFile(ExpandConstant('{app}\levalune.exe'), Target);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseLevalune;
  StepAside(ExpandConstant('{app}\levalune.old.exe'));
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

function Without(Path, Dir: String): String;
var Part: String; I: Integer;
begin
  Result := '';
  while Path <> '' do begin
    I := Pos(';', Path);
    if I = 0 then I := Length(Path) + 1;
    Part := Copy(Path, 1, I - 1);
    Delete(Path, 1, I);
    if (Part <> '') and (CompareText(RemoveBackslash(Part), Dir) <> 0) then begin
      if Result <> '' then Result := Result + ';';
      Result := Result + Part;
    end;
  end;
end;

procedure SetOnPath(Wanted: Boolean);
var Old, New, Dir: String;
begin
  Dir := ExpandConstant('{app}');
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Old) then begin
    { Never write over a PATH that is there but could not be read. }
    if RegValueExists(HKCU, 'Environment', 'Path') then exit;
    Old := '';
  end;
  if Wanted = (Pos(';' + Lowercase(Dir) + ';', ';' + Lowercase(Old) + ';') > 0) then exit;
  New := Without(Old, Dir);
  if Wanted then begin
    if New <> '' then New := New + ';';
    New := New + Dir;
  end;
  if New <> Old then RegWriteExpandStringValue(HKCU, 'Environment', 'Path', New);
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if Step = ssPostInstall then begin
    SetOnPath(WizardIsTaskSelected('path'));
    if not HasWebView then AddWebView;
  end;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then begin
    CloseLevalune;
    StepAside(ExpandConstant('{%TEMP}\levalune-removed.exe'));
    SetOnPath(False);
  end;
end;
