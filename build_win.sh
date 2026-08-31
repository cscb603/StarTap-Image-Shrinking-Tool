#!/usr/bin/env bash
# 星TAP 图片高速压缩 v4.4.8 - Windows 交叉编译打包脚本（macOS → x86_64-pc-windows-msvc）
# 星 TAP 实验室出品
#
# 依赖：cargo-xwin（已装：/Users/xtap/.cargo/bin/cargo-xwin）、Homebrew LLVM（提供 llvm-rc）
# 说明：build.rs 用 CARGO_CFG_TARGET_OS 判断目标系统并手写 .rc 调 llvm-rc 注入图标；
#       RC 环境变量必须指向 llvm-rc（macOS 上 cc 的 cfg(windows) 永远 false，不能靠 embed-resource）。

set -e

DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$DIR"
source "$HOME/.cargo/env" 2>/dev/null || true

VERSION="4.4.8"
TARGET="x86_64-pc-windows-msvc"

# llvm-rc：交叉编译资源编译器（图标注入需要）
export RC="${RC:-/opt/homebrew/opt/llvm/bin/llvm-rc}"
[ -x "$RC" ] || export RC="$(brew --prefix llvm 2>/dev/null)/bin/llvm-rc"

# 确保 windows 目标已装（cargo-xwin 首次会自动拉 sysroot/CRT）
rustup target add "$TARGET" 2>/dev/null || true

echo "🚀 交叉编译 Windows ($TARGET) ..."
cargo xwin build --release --target "$TARGET" --features "gui,cli"

EXE="target/$TARGET/release/rust_image_compressor.exe"
if [ ! -f "$EXE" ]; then
    echo "❌ 未找到 $EXE"
    exit 1
fi
ls -lh "$EXE"

# 改名用户友好（与 Mac 端 .app 同名，跨平台一致）
OUT="图片高速压缩.exe"
cp "$EXE" "$OUT"

# 打包 zip（含使用说明 + 老电脑零界面兜底 bat），UTF-8 文件名
ZIP="星TAP图片高速压缩_v${VERSION}_Win.zip"
rm -f "$ZIP"
BAT="拖图片到我-压缩.bat"
python3 - "$OUT" "$ZIP" "使用说明_v${VERSION}.txt" "$BAT" <<'PY'
import sys, zipfile, os
exe, zipname, readme, bat = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
with zipfile.ZipFile(zipname, "w", zipfile.ZIP_DEFLATED) as z:
    z.write(exe, os.path.basename(exe))
    if os.path.exists(readme):
        z.write(readme, os.path.basename(readme))
    if os.path.exists(bat):
        z.write(bat, os.path.basename(bat))
print("   zip 内含:", z.namelist())
PY
echo "✅ 发布包：$ZIP ($(du -h "$ZIP" | cut -f1))"
