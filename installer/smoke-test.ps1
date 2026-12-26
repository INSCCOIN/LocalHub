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
$menu = 'HKCU:\Software\Classes\Directory\shell\LocalHub\command'
Check ((Get-ItemProperty $menu).'(default)' -like "*LocalHub.exe*--open*%1*") 'right-click menu added'

# Actions and saved sign-ins, through a separate copy with its own data.
$env:LOCALHUB_DATA = "$env:RUNNER_TEMP\test data"
$s = Start-Process "$app\LocalHub.exe" -ArgumentList '--serve 7399 --no-open' -PassThru -RedirectStandardOutput "$env:RUNNER_TEMP\url.txt"
foreach ($i in 1..30) { Start-Sleep 1; $url = [regex]::Match((Get-Content "$env:RUNNER_TEMP\url.txt" -Raw), 'http\S+').Value; if ($url) { break } }
$null = Invoke-WebRequest $url -SessionVariable web
function Api($method, $path, $body) {
  $a = @{ Method = $method; Uri = "http://127.0.0.1:7399/api/$path"; WebSession = $web; ContentType = 'application/json' }
  if ($body) { $a.Body = $body | ConvertTo-Json }
  Invoke-RestMethod @a
}
$null = Api POST repos @{ name = 'demo'; readme = $true }
function Run($shell, $script, $keep) {
  $id = (Api POST repos/demo/actions @{ name = $shell; shell = $shell; script = $script; artifacts = $keep; place = 'copy'; enabled = $true; timeout = 2 }).id
  $n = (Api POST "repos/demo/actions/$id/run" @{ ref = 'main' }).number
  foreach ($i in 1..60) { Start-Sleep -Milliseconds 500; $r = Api GET "repos/demo/runs/$n"; if ($r.state -notin 'queued', 'running') { break } }
  $log = (Api GET "repos/demo/runs/$n/log").text
  Write-Host "--- $shell $($r.state)`n$log"
  [pscustomobject]@{ state = $r.state; files = @($r.artifacts.name) -join ','; log = $log }
}
$r = Run cmd "echo @echo from batch %%1> b.bat`nb.bat one`nif exist README.md (`n  echo found it`n)`necho x> out.uf2" '*.uf2'
Check ($r.state -eq 'passed' -and $r.files -eq 'out.uf2' -and $r.log -match 'from batch one' -and $r.log -match 'found it') 'cmd action'
$r = Run cmd "cmd /c exit 3`necho never" ''
Check ($r.state -eq 'failed' -and $r.log -notmatch 'never' -and $r.log -match 'exit code 3') 'cmd action stops at a failure'
$r = Run powershell "`$x = 'grün'`nif (`$x) {`n  Write-Output `"color `$x`"`n}`nSet-Content out.uf2 1" '*.uf2'
Check ($r.state -eq 'passed' -and $r.files -eq 'out.uf2' -and $r.log -match 'color grün') 'PowerShell action'
$r = Run powershell "cmd /c exit 4`nWrite-Output never" ''
Check ($r.state -eq 'failed' -and $r.log -notmatch 'never') 'PowerShell action stops at a failure'
$null = Api POST accounts @{ host = 'git.example.com'; user = 'sam'; token = 'not-a-real-token' }
Check ((cmdkey /list | Out-String) -match 'LocalHub:git.example.com') 'sign-in kept in Credential Manager'
$null = Api DELETE 'accounts?host=git.example.com'
Check ((cmdkey /list | Out-String) -notmatch 'LocalHub:git.example.com') 'sign-in removed'
Stop-Process $s
Remove-Item Env:LOCALHUB_DATA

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

# What the right-click menu does: a second launch hands its folder to the open window.
$folder = "$env:RUNNER_TEMP\handed over"
git init -q $folder
$q = Start-Process "$app\LocalHub.exe" -ArgumentList "--open `"$folder\.`"" -PassThru
Check ($q.WaitForExit(15000)) 'second launch leaves it to the first'
Start-Sleep 4
$u = Start-Process "$app\Uninstall.exe" -ArgumentList '/S', "_?=$app" -PassThru -Wait
Check ($u.ExitCode -eq 2 -and (Test-Path "$app\LocalHub.exe")) 'uninstaller waits for a running copy'
$null = $p.CloseMainWindow()
Check ($p.WaitForExit(15000)) 'program closes'
$db = -join (Get-ChildItem "$env:APPDATA\LocalHub\localhub.db*" | ForEach-Object { [Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes($_)) })
Check ($db.Contains('handed over')) 'the folder was added by the open window'

Start-Sleep 2
Start-Process "$app\Uninstall.exe" -ArgumentList '/S' -Wait
foreach ($i in 1..20) { if (-not (Test-Path "$app\LocalHub.exe")) { break }; Start-Sleep 1 }
Check (-not (Test-Path "$app\LocalHub.exe")) 'uninstalled'
Check (-not (Test-Path $menu)) 'right-click menu removed'
Check (Test-Path $repos) 'repositories kept'
