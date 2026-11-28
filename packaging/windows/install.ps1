# Installs OpenMeters for the current user, so Windows Search and the Start menu
# find it: copies openmeters.exe to %LOCALAPPDATA%\Programs\OpenMeters and adds a
# Start menu shortcut. No administrator rights needed.
#
#   install.cmd              install, or update an existing install
#   install.cmd -Uninstall   remove the program and its shortcut (settings stay)
#
# The exe is taken next to this script (release zip), else from target\release
# (a source checkout).

param([switch]$Uninstall)

$ErrorActionPreference = 'Stop'
$target = Join-Path $env:LOCALAPPDATA 'Programs\OpenMeters'
$exe = Join-Path $target 'openmeters.exe'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'OpenMeters.lnk'

function Stop-Installed {
    # Close an installed copy that is running, the way Quit does, so it can be replaced.
    Get-Process openmeters -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq $exe } |
        ForEach-Object {
            $null = $_.CloseMainWindow()
            if (-not $_.WaitForExit(5000)) { Stop-Process -Id $_.Id -Force }
        }
}

if ($Uninstall) {
    Stop-Installed
    Remove-Item $shortcut -ErrorAction SilentlyContinue
    Remove-Item $target -Recurse -Force -ErrorAction SilentlyContinue
    Write-Host 'OpenMeters is uninstalled. Your settings stay in' (Join-Path $env:APPDATA 'openmeters')
    return
}

$candidates = @(
    (Join-Path $PSScriptRoot 'openmeters.exe'),
    (Join-Path $PSScriptRoot '..\..\target\release\openmeters.exe')
)
$source = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $source) {
    throw "openmeters.exe not found next to this script nor in target\release. Build it first: cargo build --release"
}

Stop-Installed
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
$link.Description = 'Audio meters: spectrogram, spectrum, loudness, stereo'
$link.Save()

Write-Host "OpenMeters is installed in $target"
Write-Host 'Find it by typing OpenMeters in Windows Search or the Start menu.'
