@echo off
setlocal

REM ============================================================
REM WorkSinan launcher
REM
REM WorkSinan is a Tauri v2 desktop app. You MUST use "tauri build"
REM to package it. That runs beforeBuildCommand (builds the
REM frontend) and embeds dist/ into the exe.
REM Running "cargo build --release" alone compiles only Rust, the
REM exe has no frontend, and the window shows ERR_CONNECTION_REFUSED.
REM
REM This script: decide if rebuild needed -> tauri build ->
REM verify embedded -> launch
REM ============================================================

cd /d "%~dp0"
set "APP_DIR=%~dp0app"
set "EXE=%APP_DIR%\src-tauri\target\release\worksinan.exe"
set "DIST=%APP_DIR%\dist\index.html"

echo [1/4] Check build artifacts...

powershell -NoProfile -Command "$exe='%EXE%'; $dist='%DIST%'; $nm='%APP_DIR%\node_modules'; if(-not (Test-Path $exe)){ Write-Host '    exe missing'; exit 1 }; if(-not (Test-Path $dist)){ Write-Host '    dist missing'; exit 1 }; if(-not (Test-Path $nm)){ Write-Host '    node_modules missing'; exit 1 }; if((Get-Item $dist).LastWriteTime -gt (Get-Item $exe).LastWriteTime){ Write-Host '    dist newer than exe'; exit 1 }; Write-Host '    up to date'; exit 0"
set "NEED_BUILD=%errorlevel%"

if "%NEED_BUILD%"=="1" goto do_build
echo [2/4] Skip build
goto verify

:do_build
echo [2/4] Running tauri build (frontend + exe)...
pushd "%APP_DIR%"
call npx tauri build --no-bundle
set "RC=%errorlevel%"
popd
if not "%RC%"=="0" (
    echo.
    echo [ERROR] Build failed. See output above.
    pause
    exit /b 1
)

:verify
echo [3/4] Verify frontend is embedded...
powershell -NoProfile -Command "if(-not (Test-Path '%EXE%')){ exit 1 }; $s=[Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes('%EXE%')); if($s -match 'assets/index-[A-Za-z0-9_-]+\.js'){ Write-Host '    OK: frontend embedded'; exit 0 } else { Write-Host '    FAIL: no frontend in exe'; exit 1 }"
if not "%errorlevel%"=="0" (
    echo.
    echo   The exe has no frontend resources.
    echo   Do NOT use cargo build. Use: npx tauri build
    echo.
    pause
    exit /b 1
)

echo [4/4] Launching WorkSinan...
start "" "%EXE%"
echo Launched.

endlocal