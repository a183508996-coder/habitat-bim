@echo off
setlocal
powershell.exe -NoProfile -STA -ExecutionPolicy Bypass -File "%~dp0tools\open_project.ps1" "%~1"
if errorlevel 1 (
    pause
    exit /b 1
)
