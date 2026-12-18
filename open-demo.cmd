@echo off
setlocal
cd /d "%~dp0"
if exist "%~dp0habitat-bim.exe" (
    set "BIM=%~dp0habitat-bim.exe"
) else (
    set "BIM=%~dp0target\release\habitat-bim.exe"
)
if not exist "%BIM%" (
    echo Build habitat-bim.exe with cargo build --release first.
    pause
    exit /b 1
)
set "JOB=examples\drawings.json"
set "PROJECT=out\demo-project.json"
if /i "%~1"=="facade" (
    set "JOB=examples\facade-drawings.json"
    set "PROJECT=out\facade-demo-project.json"
)
if not exist "%PROJECT%" (
    "%BIM%" import "%JOB%" "%PROJECT%" || goto error
)
"%BIM%" view "%PROJECT%" 0 --open
if errorlevel 1 goto error
exit /b 0
:error
pause
exit /b 1
