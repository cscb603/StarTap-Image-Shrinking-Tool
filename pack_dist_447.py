#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""macOS 端出包：生成 图片高速压缩_Mac_v4.4.7.zip 与 图片高速压缩_Win_v4.4.7.zip。

结构镜像 4.4.6，版本升 4.4.7；新增「感知优先（小而美）」GUI 画质档说明。
- Win 包：含「拖图片到我-压缩.bat」（老电脑零 GL 依赖 CLI 兜底）
- 两包：含「首次打开必看_win/mac.txt」

Python zipfile 对含非 ASCII 的文件名会自动设置 UTF-8 标志位（通用位 11），
消除旧版 Windows 资源管理器中文名乱码。
"""
import os, zipfile, shutil

SRC = os.path.dirname(os.path.abspath(__file__))
DIST = SRC  # zip 落在项目根
APP_DIR = os.path.join(SRC, "图片高速压缩.app")
WIN_EXE_BUILT = os.path.join(SRC, "target", "x86_64-pc-windows-msvc", "release", "rust_image_compressor.exe")
BAT_SRC = os.path.join(SRC, "拖图片到我-压缩.bat")

MAC_ZIP = os.path.join(DIST, "图片高速压缩_Mac_v4.4.7.zip")
WIN_ZIP = os.path.join(DIST, "图片高速压缩_Win_v4.4.7.zip")

# 文档（包内文件名统一）
DOCS = [
    ("使用说明_win.txt", "使用说明_win.txt"),
    ("使用说明_v4.4.7.md", "使用说明_v4.4.7.md"),
    ("AGENTS.md", "AGENTS.md"),
    ("Release_Notes_v4.4.7.md", "Release_Notes_v4.4.7.md"),
]
MAC_EXTRA = [("首次打开必看_mac.txt", "首次打开必看_mac.txt")]
WIN_EXTRA = [("首次打开必看_win.txt", "首次打开必看_win.txt")]


def add_dir(zf, base_dir, arc_root):
    """把 base_dir 整个目录加进 zip，arc 名以 arc_root 为前缀。"""
    for root, _dirs, files in os.walk(base_dir):
        for f in files:
            full = os.path.join(root, f)
            rel = os.path.relpath(full, os.path.dirname(base_dir))
            zf.write(full, rel)


def build_mac():
    if not os.path.exists(APP_DIR):
        raise SystemExit(f"缺少 .app：{APP_DIR}，请先运行 build_mac_app.sh")
    items = [APP_DIR] + [s for s, _ in DOCS] + [s for s, _ in MAC_EXTRA]
    if os.path.exists(MAC_ZIP):
        os.remove(MAC_ZIP)
    with zipfile.ZipFile(MAC_ZIP, "w", zipfile.ZIP_DEFLATED) as z:
        add_dir(z, APP_DIR, "图片高速压缩.app")
        for src, pkg in DOCS + MAC_EXTRA:
            s = os.path.join(SRC, src)
            if not os.path.exists(s):
                raise SystemExit(f"缺文档：{s}")
            z.write(s, pkg)
    print("✅ Mac zip:", MAC_ZIP)


def build_win():
    if not os.path.exists(WIN_EXE_BUILT):
        raise SystemExit(f"缺少 Win exe：{WIN_EXE_BUILT}，请先交叉编译")
    if os.path.getsize(WIN_EXE_BUILT) < 1_000_000:
        raise SystemExit("Win exe 体积异常，疑似构建失败")
    if not os.path.exists(BAT_SRC):
        raise SystemExit(f"缺 bat：{BAT_SRC}")

    # 暂存改名后的 exe 到临时位置，再打进包
    stage = os.path.join(SRC, "_pkg_stage_447_win")
    if os.path.exists(stage):
        shutil.rmtree(stage)
    os.makedirs(stage, exist_ok=True)
    exe_pkg = os.path.join(stage, "图片高速压缩.exe")
    shutil.copy2(WIN_EXE_BUILT, exe_pkg)

    if os.path.exists(WIN_ZIP):
        os.remove(WIN_ZIP)
    with zipfile.ZipFile(WIN_ZIP, "w", zipfile.ZIP_DEFLATED) as z:
        z.write(exe_pkg, "图片高速压缩.exe")
        for src, pkg in DOCS + WIN_EXTRA:
            s = os.path.join(SRC, src)
            if not os.path.exists(s):
                raise SystemExit(f"缺文档：{s}")
            z.write(s, pkg)
        # 老电脑兼容 bat（走 CLI 零 GL 依赖路径）
        z.write(BAT_SRC, "拖图片到我-压缩.bat")
    shutil.rmtree(stage, ignore_errors=True)
    print("✅ Win zip:", WIN_ZIP)


def verify():
    for zp in (MAC_ZIP, WIN_ZIP):
        with zipfile.ZipFile(zp) as z:
            names = z.namelist()
            print(f"\n{zp}  条目 {len(names)}：")
            for n in names:
                print("   ", n, z.getinfo(n).file_size)


if __name__ == "__main__":
    build_mac()
    build_win()
    verify()
    print("\n🎉 两个 v4.4.7 包已生成。")
