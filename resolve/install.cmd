@echo off
rem Copies the Clip Creator script to where DaVinci Resolve looks for scripts, for this Windows user.
setlocal
set "TO=%APPDATA%\Blackmagic Design\DaVinci Resolve\Support\Fusion\Scripts\Utility"
if not exist "%APPDATA%\Blackmagic Design\DaVinci Resolve" (
  echo DaVinci Resolve's folder wasn't found. Start Resolve once, then run this again.
  pause
  exit /b 1
)
if not exist "%TO%" mkdir "%TO%"
copy /y "%~dp0Clip Creator.py" "%TO%\" >nul
if errorlevel 1 (
  echo The script couldn't be copied to "%TO%".
  pause
  exit /b 1
)
echo Done. In Resolve: Workspace ^> Scripts ^> Clip Creator.
echo If it isn't there, restart Resolve.
pause
