# Installs the finished setup file on a PC without Levalune, uses it, and removes it again.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'
$app = "$env:LOCALAPPDATA\Programs\Levalune"; $songs = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'Levalune'
if ((Test-Path $app) -or (Test-Path $songs)) { throw 'Levalune is already on this PC, so nothing was touched.' }
function Path { [string][Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames') }
function Check($what, $ok) { if (-not $ok) { throw "Failed: $what" }; "ok: $what" }
function Run($exe) { $p = Start-Process $exe -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -PassThru; if (-not $p.WaitForExit(120000) -or $p.ExitCode -ne 0) { throw "$exe ended with $($p.ExitCode)" } }
$before = Path
Run $Setup
Check 'installed, and on PATH' ((Test-Path "$app\levalune-app.exe") -and (Path).Contains($app))
Start-Process "$app\levalune-app.exe" -ArgumentList '--headless', '--silent'; Start-Sleep 5
& "$app\levalune.exe" add_track instrument=piano name=Check
Check 'plays along with the command line' ((& "$app\levalune.exe" get_song | Out-String).Contains('Check'))
Run $Setup
Check 'updating closes the app' (-not (Get-Process levalune-app -ErrorAction SilentlyContinue))
Run "$app\unins000.exe"; Start-Sleep 3
Check 'removed completely' (-not (Test-Path $app))
Check 'PATH as it was' ((Path) -eq $before)
Check 'songs kept' (Test-Path "$songs\*.json")
