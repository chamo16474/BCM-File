# Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.
# Installs, updates and removes the program for real. Runs only on the build server.
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'This changes the registry and the start menu, so it runs only in CI.' }
function Assert($what, $ok) { if (-not $ok) { throw "failed: $what" } else { "ok: $what" } }
$setup = (Get-Item target\package\*-setup.exe).FullName
$folder = "$env:LOCALAPPDATA\Programs\BCM Files"
$app = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\BCM Files'
$defaults = 'HKCU:\Software\RegisteredApplications'
$link = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\BCM Files.lnk"
$desktop = Join-Path ([Environment]::GetFolderPath('Desktop')) 'BCM Files.lnk'
foreach ($round in 'install', 'update') {
    $run = Start-Process $setup $(if ($round -eq 'install') { '/silent /desktop' } else { '/silent' }) -PassThru -Wait
    Assert "$round ends well" ($run.ExitCode -eq 0)
    foreach ($name in 'bcm-files.exe', 'bcm-shell-host.exe', 'bcm-admin.exe', 'bcm-setup.exe', 'License.txt') {
        Assert "$round $name" (Test-Path "$folder\$name")
    }
}
$target = (New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath
Assert 'the start menu starts the program' ($target -eq "$folder\bcm-files.exe")
$target = (New-Object -ComObject WScript.Shell).CreateShortcut($desktop).TargetPath
Assert 'so does the desktop, also after an update' ($target -eq "$folder\bcm-files.exe")
$entry = Get-ItemProperty $app
Assert 'the list of apps knows it' ($entry.DisplayName -eq 'BCM Files' -and $entry.EstimatedSize -gt 1000)
$offer = (Get-ItemProperty $defaults).'BCM Files'
$class = (Get-ItemProperty "HKCU:\$offer\FileAssociations").'.zip'
$command = (Get-Item "HKCU:\Software\Classes\$class\shell\open\command").GetValue('')
Assert 'the default apps know it' ($command -eq "`"$folder\bcm-files.exe`" `"%1`"")
$about = Start-Process "$folder\bcm-files.exe" '--version' -PassThru -Wait
Assert 'the program starts' ($about.ExitCode -eq 0)

# The same line that Windows runs, with "/silent" added.
$null = $entry.UninstallString -match '^"(.+)" (.+)$'
Start-Process $Matches[1] "$($Matches[2]) /silent" -Wait
for ($i = 0; $i -lt 60 -and (Test-Path $app); $i++) { Start-Sleep -Milliseconds 500 }
Assert 'the entry is gone' (-not (Test-Path $app))
Assert 'the default apps have forgotten it' (-not ((Get-Item $defaults).GetValue('BCM Files') -or (Test-Path "HKCU:\Software\Classes\$class") -or (Test-Path "HKCU:\$offer")))
Assert 'the folder is gone' (-not (Test-Path $folder))
Assert 'the start menu is clean' (-not (Test-Path $link))
Assert 'the desktop is clean' (-not (Test-Path $desktop))

function Installed($what) {
    Assert "$what closes" ($run.WaitForExit(30000) -and $run.ExitCode -eq 0)
    Assert "$what has installed it" ((Test-Path "$folder\bcm-files.exe") -and (Test-Path $desktop) -and (Test-Path $link))
    for ($i = 0; $i -lt 60 -and -not (Get-Process bcm-files -ErrorAction Ignore); $i++) { Start-Sleep -Milliseconds 250 }
    Assert 'the program was started at the end' ([bool](Get-Process bcm-files -ErrorAction Ignore))
    Get-Process bcm-files, bcm-shell-host -ErrorAction Ignore | Stop-Process -Force
    Start-Sleep 1
    Start-Process "$folder\bcm-setup.exe" '/uninstall /silent' -Wait
    for ($i = 0; $i -lt 60 -and (Test-Path $app); $i++) { Start-Sleep -Milliseconds 500 }
    Assert 'all of it is gone again' (-not ((Test-Path $folder) -or (Test-Path $desktop) -or (Test-Path $link) -or (Test-Path $app)))
}

# The same with our own window, with only the Enter key. Its title tells the page.
Add-Type 'using System; using System.Runtime.InteropServices; public class U { [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr w, uint m, IntPtr a, IntPtr b); [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr w, uint m, IntPtr a, IntPtr b); }'
$PRESS = 0x471; $NEXT = [IntPtr]1; $FINISH = [IntPtr]2; $none = [IntPtr]::Zero
$run = Start-Process $setup -PassThru
$null = $run.Handle
function Title($text) {
    for ($i = 0; $i -lt 240; $i++) { $run.Refresh(); if ($run.HasExited -or $run.MainWindowTitle -eq $text) { break }; Start-Sleep -Milliseconds 250 }
    if ($run.HasExited) { throw "setup has ended with $($run.ExitCode) before '$text'" }
    Assert "the window says '$text', not '$($run.MainWindowTitle)'" ($run.MainWindowTitle -eq $text)
    # Until the page is drawn and has the keyboard.
    Start-Sleep 2
}
function Enter { foreach ($message in 0x100, 0x101) { $null = [U]::PostMessageW($run.MainWindowHandle, $message, [IntPtr]13, [IntPtr]1) } }
Title 'BCM Files setup'; Enter
Title 'Ready - BCM Files setup'; Enter
Installed 'our own window'

# And with the wizard of Windows, which is there if our window cannot be drawn.
$run = Start-Process $setup '/classic' -PassThru
$null = $run.Handle
function Page { $run.Refresh(); if ($run.MainWindowHandle -eq 0) { return -1 }
    $page = [U]::SendMessageW($run.MainWindowHandle, 0x476, $none, $none)
    [int][U]::SendMessageW($run.MainWindowHandle, 0x481, $page, $none) }
function WaitFor($number) { for ($i = 0; $i -lt 240 -and (Page) -ne $number; $i++) { Start-Sleep -Milliseconds 250 }
    Assert "page $number of the wizard" ((Page) -eq $number); Start-Sleep -Milliseconds 300 }
foreach ($number in 0, 1, 2) { WaitFor $number; $null = [U]::PostMessageW($run.MainWindowHandle, $PRESS, $NEXT, $none) }
WaitFor 4
$null = [U]::PostMessageW($run.MainWindowHandle, $PRESS, $FINISH, $none)
Installed 'the wizard'
