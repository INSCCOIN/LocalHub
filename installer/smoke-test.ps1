# Installs LocalHub, starts it, checks that its window really shows, then uninstalls it.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'
$app = "$env:LOCALAPPDATA\Programs\LocalHub"
$repos = "$env:RUNNER_TEMP\my repos"
function Check($ok, $what) { if (-not $ok) { throw "FAILED: $what" }; Write-Host "ok  $what" }

$p = Start-Process (Resolve-Path $Setup) -ArgumentList "/S /REPOS=`"$repos`"" -PassThru -Wait
Check ($p.ExitCode -eq 0) 'installer finished'
Check (Test-Path "$app\LocalHub.exe") 'program installed'
Check (Test-Path $repos) 'repositories folder created'
Check ((Get-ItemProperty HKCU:\Software\LocalHub).ReposDir -eq $repos) 'repositories folder remembered'

$p = Start-Process "$app\LocalHub.exe" -PassThru
$title = ''
foreach ($i in 1..40) { Start-Sleep 1; $p.Refresh(); $title = $p.MainWindowTitle; if ($title) { break } }
Start-Sleep 8
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
[System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
$bmp.Save("$PWD\screenshot.png")
Check (-not $p.HasExited) 'program keeps running'
Check ($title -eq 'LocalHub') "window opened (title '$title')"
Check (@(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object ParentProcessId -eq $p.Id).Count -gt 0) 'page view started'
Check (Test-Path "$env:APPDATA\LocalHub\localhub.db") 'data folder created'
$null = $p.CloseMainWindow()
Check ($p.WaitForExit(15000)) 'program closes'

Start-Sleep 2
Start-Process "$app\Uninstall.exe" -ArgumentList '/S' -Wait
foreach ($i in 1..20) { if (-not (Test-Path "$app\LocalHub.exe")) { break }; Start-Sleep 1 }
Check (-not (Test-Path "$app\LocalHub.exe")) 'uninstalled'
Check (Test-Path $repos) 'repositories kept'
