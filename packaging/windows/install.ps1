# Installs Sightline Meters for the current user, so Windows Search and the
# Start menu find it: copies the exe to %LOCALAPPDATA%\Programs\Sightline Meters
# and adds a Start menu shortcut. No administrator rights needed. An install
# from the days it was called OpenMeters is replaced.
#
#   install.cmd              install, or update an existing install
#   install.cmd -Uninstall   remove the program and its shortcut (settings stay)
#
# The exe is taken next to this script (release zip), else from target\release
# (a source checkout, where cargo names it openmeters.exe).

param([switch]$Uninstall)

$ErrorActionPreference = 'Stop'
$name = 'Sightline Meters'
$programs = Join-Path $env:LOCALAPPDATA 'Programs'
$startMenu = [Environment]::GetFolderPath('Programs')
$target = Join-Path $programs $name
$exe = Join-Path $target 'sightline-meters.exe'
$shortcut = Join-Path $startMenu "$name.lnk"
# Where builds named OpenMeters were installed.
$oldTarget = Join-Path $programs 'OpenMeters'
$oldExe = Join-Path $oldTarget 'openmeters.exe'
$oldShortcut = Join-Path $startMenu 'OpenMeters.lnk'

function Stop-Installed {
    # Close an installed copy that is running, the way Quit does, so it can be replaced.
    Get-Process openmeters, sightline-meters -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq $exe -or $_.Path -eq $oldExe } |
        ForEach-Object {
            $null = $_.CloseMainWindow()
            if (-not $_.WaitForExit(5000)) { Stop-Process -Id $_.Id -Force }
        }
}

function Remove-OldInstall {
    Remove-Item $oldShortcut -ErrorAction SilentlyContinue
    if (Test-Path $oldExe) { Remove-Item $oldTarget -Recurse -Force -ErrorAction SilentlyContinue }
}

if ($Uninstall) {
    Stop-Installed
    Remove-Item $shortcut -ErrorAction SilentlyContinue
    Remove-Item $target -Recurse -Force -ErrorAction SilentlyContinue
    Remove-OldInstall
    Write-Host "$name is uninstalled. Your settings stay in" (Join-Path $env:APPDATA $name)
    return
}

$candidates = @(
    (Join-Path $PSScriptRoot 'sightline-meters.exe'),
    (Join-Path $PSScriptRoot 'openmeters.exe'),
    (Join-Path $PSScriptRoot '..\..\target\release\openmeters.exe')
)
$source = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $source) {
    throw "sightline-meters.exe not found next to this script nor openmeters.exe in target\release. Build it first: cargo build --release"
}

Stop-Installed
Remove-OldInstall
New-Item -ItemType Directory -Force $target | Out-Null
Copy-Item $source $exe -Force
foreach ($extra in 'LICENSE.txt', 'README.md') {
    $file = Join-Path (Split-Path $source) $extra
    if (Test-Path $file) { Copy-Item $file $target -Force }
}

$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut($shortcut)
$link.TargetPath = $exe
$link.WorkingDirectory = $target
$link.IconLocation = "$exe,0"
$link.Description = 'Audio meters: spectrogram, spectrum, loudness, stereo. Based on OpenMeters.'
$link.Save()

Write-Host "$name is installed in $target"
Write-Host "Find it by typing $name in Windows Search or the Start menu."
