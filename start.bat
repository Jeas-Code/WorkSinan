@echo off
setlocal

REM ============================================================
REM WorkSinan launcher
REM
REM WorkSinan is a Tauri v2 desktop app. You MUST use "tauri build"
REM to package it: that runs beforeBuildCommand (builds frontend)
REM and embeds dist/ into the exe.
REM "cargo build --release" alone compiles only Rust, the exe has
REM no frontend, and the window shows ERR_CONNECTION_REFUSED.
REM
REM Usage:
REM   start.bat           launch only (fast). Aborts if exe has no frontend.
REM   start.bat /rebuild  rebuild via tauri build first, then launch.
REM ============================================================

cd /d "%~dp0"
set "APP_DIR=%~dp0app"
set "EXE=%APP_DIR%\src-tauri\target\release\worksinan.exe"
set "DIST=%APP_DIR%\dist\index.html"

if /i "%~1"=="/rebuild" goto do_build

REM ---------- launch only ----------
if not exist "%EXE%" (
    echo [ERROR] exe not found: %EXE%
    echo         First run: start.bat /rebuild
    pause
    exit /b 1
)

echo [1/2] Verify frontend is embedded...
powershell -NoProfile -Command "$s=[Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes('%EXE%')); if($s -match 'assets/index-[A-Za-z0-9_-]+\.js'){ Write-Host '    OK'; exit 0 } else { Write-Host '    FAIL: exe has no frontend'; exit 1 }"
if not "%errorlevel%"=="0" (
    echo.
    echo   This exe was built without the frontend ^(cargo build^).
    echo   Run:  start.bat /rebuild
    echo.
    pause
    exit /b 1
)

echo [2/2] Launching...
start "" "%EXE%"
exit /b 0

REM ---------- rebuild ----------
:do_build
echo [1/4] Stopping running instances...
REM Windows locks the exe while it runs; linking then fails with
REM "failed to remove file ... os error 5 (access denied)".
powershell -NoProfile -Command "$p=Get-Process -Name worksinan -EA SilentlyContinue; if($p){ $p | Stop-Process -Force; Start-Sleep -Seconds 2; Write-Host '    stopped ' + ($p.Id -join ',') } else { Write-Host '    none running' }"

echo [2/4] Frontend newer than exe? ^(informational^)
if exist "%DIST%" if exist "%EXE%" powershell -NoProfile -Command "$d=(Get-Item '%DIST%').LastWriteTime; $e=(Get-Item '%EXE%').LastWriteTime; if($d -gt $e){ Write-Host '    yes - rebuilding' } else { Write-Host '    no - /rebuild forces a rebuild anyway' }"

echo [3/4] Running tauri build...
pushd "%APP_DIR%"
call npx tauri build --no-bundle
set "RC=%errorlevel%"
popd
if not "%RC%"=="0" (
    echo.
    echo [ERROR] Build failed. See output above.
    echo   If it says "failed to remove file ... os error 5",
    echo   a worksinan.exe is still running - close it and retry.
    pause
    exit /b 1
)

echo [4/4] Verify and launch...
powershell -NoProfile -Command "$s=[Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes('%EXE%')); if($s -match 'assets/index-[A-Za-z0-9_-]+\.js'){ Write-Host '    OK'; exit 0 } else { Write-Host '    FAIL'; exit 1 }"
if not "%errorlevel%"=="0" (
    echo [ERROR] Build produced an exe without frontend.
    pause
    exit /b 1
)
start "" "%EXE%"
exit /b 0