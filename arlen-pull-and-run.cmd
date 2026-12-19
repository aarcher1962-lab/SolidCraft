@echo off
rem Fork-only (arlen): double-click to pull the latest Machining work and run SolidCraft.
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\arlen-pull-and-run.ps1"
echo.
pause
