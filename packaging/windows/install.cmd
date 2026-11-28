@echo off
rem Double-click to install Sightline Meters for this user (Start menu shortcut).
rem Add -Uninstall to remove it.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" %*
echo.
pause
