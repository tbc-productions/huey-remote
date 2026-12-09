@echo off
rem Builds Huey Remote on Windows using the VS 2022 Build Tools C++ toolset.
rem Usage: build-win.cmd [dev|build|check|test]   (default: build)
setlocal
set "VSDEV="
for /f "usebackq delims=" %%i in (`"%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe" -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -latest -property installationPath`) do set "VSDEV=%%i"
if not defined VSDEV (
  echo Could not find Visual Studio C++ build tools.
  exit /b 1
)
call "%VSDEV%\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
cd /d "%~dp0"
set "MODE=%~1"
if "%MODE%"=="" set "MODE=build"
if /i "%MODE%"=="test" (
  cd src-tauri && cargo test --lib
) else if /i "%MODE%"=="check" (
  cd src-tauri && cargo build
) else if "%~1"=="" (
  call npx tauri build
) else (
  rem Extra arguments go to tauri, e.g. build-win.cmd build --config src-tauri/tauri.release.conf.json
  call npx tauri %*
)
