#!/bin/bash
# ============================================================
# WorkSinan macOS 一键启动 / 打包脚本
#
# 用法：
#   1. 双击本文件，或终端执行 ./start.command
#      -> 每次都结束旧进程、重新 tauri build 打包、覆盖安装并启动最新应用
#   2. 终端执行 ./start.command --rebuild（或 -r / /rebuild）
#      -> 与无参数行为相同，保留参数以兼容旧用法
#
# 说明：WorkSinan 是 Tauri v2 应用，必须用 "tauri build" 打包，
#       它会先构建前端（dist/）再把资源嵌进二进制。
#       直接 cargo build --release 打出来的程序没有前端，窗口会白屏。
# ============================================================

cd "$(dirname "$0")" 2>/dev/null || exit 1
ROOT="$(pwd)"
APP_DIR="$ROOT/app"
APP_PATH="$APP_DIR/src-tauri/target/release/bundle/macos/WorkSinan.app"
BIN_BUILD="$APP_PATH/Contents/MacOS/worksinan"
INSTALL_PATH="/Applications/WorkSinan.app"
LOG="$ROOT/logs/build.log"

# 双击启动时 PATH 很短，补上 rustup 与 Homebrew 的常见路径
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:$PATH"

pause_if_needed() {
  [ -t 0 ] && read -n 1 -s -r -p "按任意键关闭窗口..." && echo
}

fail() {
  echo ""
  echo "[错误] $1"
  echo ""
  pause_if_needed
  exit 1
}

has_embedded_frontend() {
  local target_bin="$1"
  [ -f "$target_bin" ] && grep -Eaq 'assets/index-[A-Za-z0-9_-]+\.js' "$target_bin"
}

case "${1:-}" in
  --rebuild|-r|/rebuild|/REBUILD)
    ;;
  "")
    ;;
  *)
    fail "未知参数：$1（支持：无参数启动，或 --rebuild / -r / /rebuild）"
    ;;
esac

echo "== WorkSinan macOS 重新打包并启动最新应用 =="
echo "每次启动都会重新构建前端与 Rust，确保不会打开旧版本。"
echo ""

# ---------- 1/5 依赖检查 ----------
echo "[1/5] 检查构建依赖..."
command -v node >/dev/null 2>&1 || fail "未找到 Node.js，请先安装 Node 18+（推荐 20+）：https://nodejs.org"
command -v cargo >/dev/null 2>&1 || fail "未找到 Rust（cargo）。安装：curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
xcode-select -p >/dev/null 2>&1 || fail "缺少 Xcode Command Line Tools，请执行：xcode-select --install"
echo "    node $(node -v) / $(cargo --version | awk '{print $1" "$2}')"

if [ ! -d "$APP_DIR/node_modules" ]; then
  echo "    首次运行，安装前端依赖..."
  (cd "$APP_DIR" && npm install) || fail "npm install 失败，请检查网络后重试"
fi

# ---------- 2/5 结束旧实例 ----------
echo "[2/5] 结束运行中的旧实例..."
if pkill -f "WorkSinan.app/Contents/MacOS/worksinan" >/dev/null 2>&1; then
  sleep 1
  echo "    已结束旧进程"
else
  echo "    无运行中的实例"
fi

# ---------- 3/5 打包 ----------
echo "[3/5] 打包（前端 + Rust + .app），首次编译较慢，请耐心等待..."
mkdir -p "$ROOT/logs"
(cd "$APP_DIR" && npx tauri build --bundles app) 2>&1 | tee "$LOG"
RC=${PIPESTATUS[0]}
[ "$RC" -eq 0 ] || fail "打包失败，完整日志见：$LOG"

# ---------- 4/5 校验 ----------
echo ""
echo "[4/5] 校验打包产物..."
[ -f "$BIN_BUILD" ] || fail "未找到可执行文件：$BIN_BUILD"
if ! has_embedded_frontend "$BIN_BUILD"; then
  fail "产物未嵌入前端资源，窗口会白屏。请确认用 tauri build 打包（不要用 cargo build）。"
fi
echo "    OK：$APP_PATH"

# ---------- 5/5 安装到 /Applications 并启动 ----------
echo ""
echo "[5/5] 安装到 /Applications（覆盖旧版本）并启动..."
LAUNCH_PATH="$APP_PATH"
TMP_INSTALL="$INSTALL_PATH.tmp.$$"
if ditto "$APP_PATH" "$TMP_INSTALL" 2>/dev/null && rm -rf "$INSTALL_PATH" 2>/dev/null && mv "$TMP_INSTALL" "$INSTALL_PATH"; then
  # 刷新 LaunchServices 缓存，避免 Dock / 启动台仍显示旧图标或旧版本
  touch "$INSTALL_PATH"
  echo "    已安装：$INSTALL_PATH"
  LAUNCH_PATH="$INSTALL_PATH"
else
  # 先复制到临时目录再替换，避免复制中途失败时把已安装版本删掉
  rm -rf "$TMP_INSTALL" 2>/dev/null
  echo "    跳过安装：没有 /Applications 写权限，直接从构建目录启动"
fi

open "$LAUNCH_PATH" || fail "启动失败，可手动打开：$LAUNCH_PATH"
echo ""
echo "完成。数据保存在 $HOME/WorkSinan"
