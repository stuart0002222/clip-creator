@echo off
rem Builds Clip Creator and makes a ready-to-share portable folder and zip in "dist".
setlocal
cd /d "%~dp0"
echo Clip Creator portable build
echo.

if not exist "tools\ffmpeg.exe" goto :notools
if not exist "tools\ffprobe.exe" goto :notools

rem --- find Rust (cargo), even if this terminal was opened before Rust was installed ---
where cargo >nul 2>nul && goto :havecargo
if defined CARGO_HOME if exist "%CARGO_HOME%\bin\cargo.exe" set "PATH=%CARGO_HOME%\bin;%PATH%"
if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo >nul 2>nul && goto :havecargo
rem the PATH Windows has saved for this user (updated by the Rust installer)
for /f "usebackq delims=" %%P in (`powershell -NoProfile -Command "[Environment]::GetEnvironmentVariable('Path','User')"`) do set "PATH=%%P;%PATH%"
where cargo >nul 2>nul && goto :havecargo
echo Rust was not found on this PC.
echo Install it from https://rustup.rs, then close and reopen Zed and run this again.
exit /b 1

:havecargo
for /f "delims=" %%C in ('where cargo') do (
  set "CARGO=%%C"
  set "CARGOBIN=%%~dpC"
  goto :build
)

:build
rem Use cargo by its full path, and put its folder first in PATH. A damaged entry earlier in
rem the Windows PATH can stop this window from finding programs listed after it.
set "PATH=%CARGOBIN%;%PATH%"
echo Using %CARGO%
"%CARGO%" tauri --version >nul 2>nul
if errorlevel 1 (
  echo Tauri's build command is missing. Installing it now ^(takes a few minutes^)...
  "%CARGO%" install tauri-cli --version "^2" --locked
  if errorlevel 1 goto :failed
)

"%CARGO%" tauri build --no-bundle
if errorlevel 1 goto :failed

set "OUT=dist\Clip Creator"
if exist "%OUT%" rmdir /s /q "%OUT%"
mkdir "%OUT%"
copy /y "target\release\clip-creator.exe" "%OUT%\Clip Creator.exe" >nul
copy /y "tools\ffmpeg.exe" "%OUT%\" >nul
copy /y "tools\ffprobe.exe" "%OUT%\" >nul
copy /y "README-portable.txt" "%OUT%\README.txt" >nul
if exist "dist\Clip Creator.zip" del /q "dist\Clip Creator.zip"
powershell -NoProfile -Command "Compress-Archive -Path 'dist\Clip Creator' -DestinationPath 'dist\Clip Creator.zip'"
echo.
echo Done: dist\Clip Creator  (and dist\Clip Creator.zip to share)
exit /b 0

:failed
echo.
echo Build failed. Copy the error above and send it to Claude.
exit /b 1

:notools
echo Put ffmpeg.exe and ffprobe.exe in the "tools" folder first.
exit /b 1
