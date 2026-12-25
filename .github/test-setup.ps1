# Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.
# Installs, updates and removes the program for real. Runs only on the build server.
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'This changes the registry and the start menu, so it runs only in CI.' }
function Assert($what, $ok) { if (-not $ok) { throw "failed: $what" } else { "ok: $what" } }
$setup = (Get-Item target\package\*-setup.exe).FullName
$folder = "$env:LOCALAPPDATA\Programs\BCM Files"
$app = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\BCM Files'
$link = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\BCM Files.lnk"
foreach ($round in 'install', 'update') {
    $run = Start-Process $setup '/silent' -PassThru -Wait
    Assert "$round ends well" ($run.ExitCode -eq 0)
    foreach ($name in 'bcm-files.exe', 'bcm-shell-host.exe', 'bcm-admin.exe', 'bcm-setup.exe', 'License.txt') {
        Assert "$round $name" (Test-Path "$folder\$name")
    }
}
$target = (New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath
Assert 'the start menu starts the program' ($target -eq "$folder\bcm-files.exe")
$entry = Get-ItemProperty $app
Assert 'the list of apps knows it' ($entry.DisplayName -eq 'BCM Files' -and $entry.EstimatedSize -gt 1000)
$about = Start-Process "$folder\bcm-files.exe" '--version' -PassThru -Wait
Assert 'the program starts' ($about.ExitCode -eq 0)

# The same line that Windows runs, with "/silent" added.
$null = $entry.UninstallString -match '^"(.+)" (.+)$'
Start-Process $Matches[1] "$($Matches[2]) /silent" -Wait
for ($i = 0; $i -lt 60 -and (Test-Path $app); $i++) { Start-Sleep -Milliseconds 500 }
Assert 'the entry is gone' (-not (Test-Path $app))
Assert 'the folder is gone' (-not (Test-Path $folder))
Assert 'the start menu is clean' (-not (Test-Path $link))
