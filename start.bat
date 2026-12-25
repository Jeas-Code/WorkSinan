@echo off
chcp 65001 >nul
setlocal

REM ============================================================
REM WorkSinan Windows 一键启动 / 打包脚本
REM
REM 用法：
REM   1. 双击本文件，或终端执行 start.bat
REM      -> 每次都结束旧进程、重新 tauri build 打包、校验前端嵌入并启动最新应用
REM   2. 终端执行 start.bat --rebuild（或 -r / /rebuild）
REM      -> 与无参数行为相同，保留参数以兼容旧用法
REM
REM 说明：WorkSinan 是 Tauri v2 应用，必须用 "tauri build" 打包，
REM       它会先构建前端（dist/）再把资源嵌进 exe。
REM       直接 cargo build --release 打出来的程序没有前端，窗口会显示 ERR_CONNECTION_REFUSED。
REM ============================================================

cd /d "%~dp0"
set "ROOT=%~dp0"
set "APP_DIR=%ROOT%app"
set "EXE=%APP_DIR%\src-tauri\target\release\worksinan.exe"
set "LOG_DIR=%ROOT%logs"
set "LOG=%LOG_DIR%\build.log"

if not "%~1"=="" if /i not "%~1"=="--rebuild" if /i not "%~1"=="-r" if /i not "%~1"=="/rebuild" (
    echo.
    echo [错误] 未知参数：%~1（支持：无参数启动，或 --rebuild / -r / /rebuild）
    echo.
    pause
    exit /b 1
)

echo == WorkSinan Windows 重新打包并启动最新应用 ==
echo 每次启动都会重新构建前端与 Rust，确保不会打开旧版本。
echo.

REM ---------- 重新构建并启动 ----------
:do_build
echo [1/5] 检查构建依赖...
where node >nul 2>&1 || (
    echo [错误] 未找到 Node.js，请先安装 Node 18+（推荐 20+）：https://nodejs.org
    pause
    exit /b 1
)
where cargo >nul 2>&1 || (
    echo [错误] 未找到 Rust（cargo），请先通过 https://rustup.rs 安装
    pause
    exit /b 1
)
for /f "delims=" %%v in ('node -v') do set "NODE_VER=%%v"
for /f "tokens=1,2" %%a in ('cargo --version') do set "CARGO_VER=%%a %%b"
echo     node %NODE_VER% / %CARGO_VER%

if not exist "%APP_DIR%\node_modules" (
    echo     首次运行，安装前端依赖...
    pushd "%APP_DIR%"
    call npm install
    REM 括号块内的 %errorlevel% 会在解析阶段展开，这里必须用 errorlevel 语法判断
    if errorlevel 1 (
        popd
        echo [错误] npm install 失败，请检查网络后重试
        pause
        exit /b 1
    )
    popd
)

echo [2/5] 结束运行中的旧实例...
REM Windows 运行时会锁定 exe 文件，未结束旧进程会导致链接阶段报 os error 5 (access denied)；
REM 同时清理残留的 WorkSinan 专属 WebView2 子进程，避免重启时 EBWebView 目录被锁死导致启动白屏卡死
powershell -NoProfile -Command "$p=Get-Process -Name worksinan -EA SilentlyContinue; if($p){ $p | Stop-Process -Force; Write-Host ('    已结束旧进程: ' + ($p.Id -join ',')) } else { Write-Host '    无运行中的实例' }; $wv=Get-CimInstance Win32_Process -EA SilentlyContinue | Where-Object { $_.Name -eq 'msedgewebview2.exe' -and $_.CommandLine -like '*com.worksinan.desktop*' }; if($wv){ $wv | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -EA SilentlyContinue }; Write-Host ('    已清理残留 WebView2 进程: ' + ($wv.ProcessId -join ',')) }; if($p -or $wv){ Start-Sleep -Seconds 2 }"

echo [3/5] 打包（前端 + Rust），首次编译较慢，请耐心等待...
if not exist "%LOG_DIR%" mkdir "%LOG_DIR%"
pushd "%APP_DIR%"
powershell -NoProfile -Command "& npx tauri build --no-bundle 2>&1 | Tee-Object -FilePath '%LOG%'; exit $LASTEXITCODE"
set "RC=%errorlevel%"
popd
if not "%RC%"=="0" (
    echo.
    echo [错误] 打包失败，完整日志见：%LOG%
    echo        若提示 "failed to remove file ... os error 5"，请先手动关闭 worksinan.exe 后重试。
    echo.
    pause
    exit /b 1
)

echo.
echo [4/5] 校验打包产物...
if not exist "%EXE%" (
    echo [错误] 未找到可执行文件：%EXE%
    pause
    exit /b 1
)
powershell -NoProfile -Command "$s=[Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes('%EXE%')); if($s -match 'assets/index-[A-Za-z0-9_-]+\.js'){ Write-Host '    OK：%EXE%'; exit 0 } else { Write-Host '    FAIL：产物未嵌入前端资源'; exit 1 }"
if not "%errorlevel%"=="0" (
    echo [错误] 产物未嵌入前端资源，窗口会白屏。请确认用 tauri build 打包（不要用 cargo build）。
    pause
    exit /b 1
)

echo.
echo [5/5] 启动 WorkSinan...
start "" "%EXE%"
echo.
echo 完成。数据保存在 %USERPROFILE%\WorkSinan
exit /b 0
