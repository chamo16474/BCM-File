# Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.
# Installs, updates and removes the program for real. Runs only on the build server.
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'This changes the registry and the start menu, so it runs only in CI.' }
function Assert($what, $ok) { if (-not $ok) { throw "failed: $what" } else { "ok: $what" } }
$setup = (Get-Item target\package\*-setup.exe).FullName
$folder = "$env:LOCALAPPDATA\Programs\APILAGEFile"
$app = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\APILAGEFile'
$defaults = 'HKCU:\Software\RegisteredApplications'
$link = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\APILAGEFile.lnk"
$desktop = Join-Path ([Environment]::GetFolderPath('Desktop')) 'APILAGEFile.lnk'

# The version with the old name, as it was installed until 2026-12-31. Its shortcut on the desktop is replaced, too.
$before = "$env:LOCALAPPDATA\Programs\BCM Files"
$null = New-Item -ItemType Directory $before, "$env:APPDATA\BCM Files"
Copy-Item "$env:SystemRoot\System32\where.exe" "$before\bcm-files.exe"
Set-Content "$before\installed.txt" 'bcm-files.exe' -NoNewline
Set-Content "$env:APPDATA\BCM Files\settings.toml" '# mine'
$classes = 'HKCU:\Software\Classes'
$shell = "$classes\Directory\shell"
$left = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\BCM Files', 'HKCU:\Software\BCM Files', "$classes\BCMFiles.Archive.1", "$shell\bcm-files"
foreach ($key in $left + "$shell\bcm-files\command") { $null = New-Item $key -Force }
$null = New-ItemProperty $left[0] InstallLocation -Value $before
if (-not (Test-Path $defaults)) { $null = New-Item $defaults }
$null = New-ItemProperty $defaults 'BCM Files' -Value 'Software\BCM Files\Capabilities'
Set-Item $shell 'bcm-files'
Set-Item "$shell\bcm-files\command" "`"$before\bcm-files.exe`" `"%1`""
$links = foreach ($place in $link, $desktop) { Join-Path (Split-Path $place) 'BCM Files.lnk' }
foreach ($place in $links) {
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($place)
    $shortcut.TargetPath = "$before\bcm-files.exe"
    $shortcut.Save()
}

foreach ($round in 'install', 'update') {
    $run = Start-Process $setup '/silent' -PassThru -Wait
    Assert "$round ends well" ($run.ExitCode -eq 0)
    foreach ($name in 'apilagefile.exe', 'apilage-shell-host.exe', 'apilage-admin.exe', 'apilage-setup.exe', 'License.txt') {
        Assert "$round $name" (Test-Path "$folder\$name")
    }
}
foreach ($thing in $left + $links + $before + "$env:APPDATA\BCM Files") { Assert "the old version has not left $thing" (-not (Test-Path $thing)) }
Assert 'nor its place in the default apps' (-not (Get-Item $defaults).GetValue('BCM Files'))
Assert 'its settings are used' ((Get-Content "$env:APPDATA\APILAGEFile\settings.toml" -Raw) -match '# mine')
$command = (Get-Item "$shell\apilagefile\command").GetValue('')
Assert 'folders open with the new one' ((Get-Item $shell).GetValue('') -eq 'apilagefile' -and $command -eq "`"$folder\apilagefile.exe`" `"%1`"")
$target = (New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath
Assert 'the start menu starts the program' ($target -eq "$folder\apilagefile.exe")
$target = (New-Object -ComObject WScript.Shell).CreateShortcut($desktop).TargetPath
Assert 'so does the desktop, also after an update' ($target -eq "$folder\apilagefile.exe")
$entry = Get-ItemProperty $app
Assert 'the list of apps knows it' ($entry.DisplayName -eq 'APILAGEFile' -and $entry.EstimatedSize -gt 1000)
Assert 'the list of apps names only the developer' ($entry.Publisher -eq 'APILAGEFile developer')
foreach ($file in Get-Item "$folder\*.exe") {
    $facts = $file.VersionInfo
    Assert "$($file.Name) names only the developer" ("$($facts.CompanyName) $($facts.LegalCopyright)" -eq 'APILAGEFile developer Copyright (c) 2026 APILAGEFile developer. MIT License.')
}
$offer = (Get-ItemProperty $defaults).'APILAGEFile'
$class = (Get-ItemProperty "HKCU:\$offer\FileAssociations").'.zip'
$command = (Get-Item "HKCU:\Software\Classes\$class\shell\open\command").GetValue('')
Assert 'the default apps know it' ($command -eq "`"$folder\apilagefile.exe`" `"%1`"")
$about = Start-Process "$folder\apilagefile.exe" '--version' -PassThru -Wait
Assert 'the program starts' ($about.ExitCode -eq 0)

# The same line that Windows runs, with "/silent" added.
$null = $entry.UninstallString -match '^"(.+)" (.+)$'
Start-Process $Matches[1] "$($Matches[2]) /silent" -Wait
for ($i = 0; $i -lt 60 -and (Test-Path $app); $i++) { Start-Sleep -Milliseconds 500 }
Assert 'the entry is gone' (-not (Test-Path $app))
Assert 'the default apps have forgotten it' (-not ((Get-Item $defaults).GetValue('APILAGEFile') -or (Test-Path "HKCU:\Software\Classes\$class") -or (Test-Path "HKCU:\$offer")))
Assert 'folders open with File Explorer again' (-not ((Get-Item $shell).GetValue('') -or (Test-Path "$shell\apilagefile")))
Assert 'the folder is gone' (-not (Test-Path $folder))
Assert 'the start menu is clean' (-not (Test-Path $link))
Assert 'the desktop is clean' (-not (Test-Path $desktop))

function Installed($what) {
    Assert "$what closes" ($run.WaitForExit(30000) -and $run.ExitCode -eq 0)
    Assert "$what has installed it" ((Test-Path "$folder\apilagefile.exe") -and (Test-Path $desktop) -and (Test-Path $link))
    for ($i = 0; $i -lt 60 -and -not (Get-Process apilagefile -ErrorAction Ignore); $i++) { Start-Sleep -Milliseconds 250 }
    Assert 'the program was started at the end' ([bool](Get-Process apilagefile -ErrorAction Ignore))
    Get-Process apilagefile, apilage-shell-host -ErrorAction Ignore | Stop-Process -Force
    Start-Sleep 1
    Start-Process "$folder\apilage-setup.exe" '/uninstall /silent' -Wait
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
Title 'APILAGEFile setup'; Enter
Title 'Ready - APILAGEFile setup'; Enter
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
