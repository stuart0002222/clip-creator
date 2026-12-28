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

rem Rust writes the folders it was built in into the app. These are replaced by short names, so an
rem app that's shared doesn't show your Windows user name or folders.
set "CARGOHOME=%CARGO_HOME%"
if not defined CARGOHOME set "CARGOHOME=%USERPROFILE%\.cargo"
set "PLAIN=build.rustflags=['--remap-path-prefix=%CD%=clip-creator','--remap-path-prefix=%USERPROFILE%=home','--remap-path-prefix=%CARGOHOME%=cargo']"
"%CARGO%" tauri build --no-bundle -- --config "%PLAIN%"
if errorlevel 1 goto :failed
rem The voice program, for saying who's talking. The first time this downloads sherpa-onnx (9 MB).
"%CARGO%" build --release --locked -p clip-voices --config "%PLAIN%"
if errorlevel 1 goto :failed
for %%F in (clip-voices.exe sherpa-onnx-c-api.dll onnxruntime.dll) do if not exist "target\release\%%F" (
  echo target\release\%%F is missing.
  goto :failed
)

rem Make sure: neither the Windows user folder nor this folder may be in the finished programs.
powershell -NoProfile -Command "foreach ($f in 'clip-creator', 'clip-voices') { $t = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes('target\release\' + $f + '.exe')) -replace [char]0, ''; foreach ($p in $env:USERPROFILE, (Get-Location).Path) { if ($t.IndexOf($p, [StringComparison]::OrdinalIgnoreCase) -ge 0) { exit 1 } } }"
if errorlevel 1 (
  echo.
  echo The app still contains folder names from this PC, so nothing was copied to "dist".
  exit /b 1
)

set "OUT=dist\Clip Creator"
rem The app's folder is updated in place, never emptied: Whisper (several GB), your
rem transcripts and the voices are kept in it.
if not exist "%OUT%" mkdir "%OUT%"
copy /y "target\release\clip-creator.exe" "%OUT%\Clip Creator.exe" >nul
if errorlevel 1 (
  echo.
  echo Couldn't replace "%OUT%\Clip Creator.exe". Close Clip Creator, then run this again.
  exit /b 1
)
for %%F in (clip-voices.exe sherpa-onnx-c-api.dll onnxruntime.dll) do (
  copy /y "target\release\%%F" "%OUT%\" >nul
  if errorlevel 1 goto :voicesbusy
)
copy /y "tools\ffmpeg.exe" "%OUT%\" >nul
copy /y "tools\ffprobe.exe" "%OUT%\" >nul
copy /y "README-portable.txt" "%OUT%\README.txt" >nul

rem --- licences: Clip Creator is MIT; the bundled ffmpeg/ffprobe builds are GPLv3 ---
if not exist "%OUT%\licenses" mkdir "%OUT%\licenses"
copy /y "LICENSE" "%OUT%\licenses\Clip Creator LICENSE.txt" >nul
copy /y "licenses\GPL-3.0.txt" "%OUT%\licenses\ffmpeg GPL-3.0.txt" >nul
copy /y "licenses\voices NOTICE.txt" "%OUT%\licenses\" >nul
copy /y "licenses\Apache-2.0.txt" "%OUT%\licenses\" >nul
call :ffmpegnotice > "%OUT%\licenses\ffmpeg NOTICE.txt"
if errorlevel 1 goto :failed
"tools\ffmpeg.exe" -hide_banner -version | findstr /i /c:"gyan.dev" >nul
if errorlevel 1 (
  echo.
  echo WARNING: tools\ffmpeg.exe does not look like a gyan.dev build.
  echo Check that "licenses\ffmpeg NOTICE.txt" says where its source code can be found.
)
if exist "dist\Clip Creator.zip" del /q "dist\Clip Creator.zip"
if exist "dist\Clip Creator.zip" goto :oldzip
rem Only the app's own files go in the zip, not Whisper, your transcripts or
rem anybody's voice.
set "ZIP=dist\for-zip"
if exist "%ZIP%" rmdir /s /q "%ZIP%"
mkdir "%ZIP%\Clip Creator\licenses"
for %%F in ("Clip Creator.exe" clip-voices.exe sherpa-onnx-c-api.dll onnxruntime.dll ffmpeg.exe ffprobe.exe README.txt) do copy /y "%OUT%\%%~F" "%ZIP%\Clip Creator\" >nul
copy /y "%OUT%\licenses\*" "%ZIP%\Clip Creator\licenses\" >nul
powershell -NoProfile -Command "Compress-Archive -Path '%ZIP%\Clip Creator' -DestinationPath 'dist\Clip Creator.zip' -ErrorAction Stop"
set "ZIPPED=%errorlevel%"
rmdir /s /q "%ZIP%"
if not "%ZIPPED%"=="0" goto :nozip
echo.
echo Done: dist\Clip Creator  (and dist\Clip Creator.zip to share)
exit /b 0

:ffmpegnotice
echo ffmpeg and ffprobe
echo ==================
echo.
echo ffmpeg.exe and ffprobe.exe in this folder are FFmpeg, https://ffmpeg.org
echo They are separate programs that Clip Creator runs. They are not part of
echo Clip Creator and are not covered by its MIT licence.
echo.
echo These are the Windows builds made by Gyan Doshi, https://www.gyan.dev/ffmpeg/builds/
echo They are licensed under the GNU General Public License version 3. The full
echo licence is in "ffmpeg GPL-3.0.txt" next to this file.
echo.
echo Source code
echo -----------
echo The source code for these builds is available from:
echo   - https://www.gyan.dev/ffmpeg/builds/  (build details and source links)
echo   - https://ffmpeg.org/download.html#get-sources  (FFmpeg source releases)
echo   - https://github.com/FFmpeg/FFmpeg  (FFmpeg source, all versions)
echo The exact version and build options of the copies in this folder are below.
echo.
echo Version and build
echo -----------------
"tools\ffmpeg.exe" -hide_banner -version
exit /b %errorlevel%

:voicesbusy
echo.
echo Couldn't replace the voice program in "%OUT%". Close Clip Creator, then run this again.
exit /b 1

:failed
echo.
echo Build failed. Copy the error above and send it to Claude.
exit /b 1

:oldzip
echo.
echo The app is ready in "%OUT%", but "dist\Clip Creator.zip" is still the OLD version.
echo Another program probably has it open. Don't use that zip: close whatever has it open and
echo run this again, or copy the files from "%OUT%".
exit /b 1

:nozip
echo.
echo The app is ready in "%OUT%", but the zip couldn't be made. The error is above.
if exist "dist\Clip Creator.zip" del /q "dist\Clip Creator.zip"
exit /b 1

:notools
echo Put ffmpeg.exe and ffprobe.exe in the "tools" folder first.
exit /b 1
