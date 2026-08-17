#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""打包 图片高速压缩_Win_v4.4.6.zip（含 .exe + bat + 四份说明文档，UTF-8 文件名）。

注意：
- 本脚本在 Windows 上运行（SRC 为你本机源码 checkout 路径）。
- 文档请从项目根复制到 _pkg_src_446/：使用说明_win.txt、使用说明_v4.4.6.md、
  AGENTS.md、Release_Notes_v4.4.6.md。
- 「拖图片到我-压缩.bat」直接取自 SRC 根（仓库已带，UTF-8+BOM+CRLF）。
"""
import os, shutil, zipfile

SRC = r"H:/py代码3/_work_444_src"  # ← 改成你本机源码 checkout 路径
EXE_BUILT = os.path.join(SRC, "target", "release", "rust_image_compressor.exe")
DOC_DIR = os.path.join(SRC, "_pkg_src_446")
BAT_SRC = os.path.join(SRC, "拖图片到我-压缩.bat")
ARCHIVE_DIR = r"H:/存档/星 TAP 软件"

EXE_NAME = "图片高速压缩.exe"
ZIP_NAME = "图片高速压缩_Win_v4.4.6.zip"

# (源文件相对 _pkg_src_446, 包内文件名)
DOCS = [
    ("使用说明_win.txt", "使用说明_win.txt"),
    ("使用说明_v4.4.6.md", "使用说明_v4.4.6.md"),
    ("AGENTS.md", "AGENTS.md"),
    ("Release_Notes_v4.4.6.md", "Release_Notes_v4.4.6.md"),
]


def main():
    if not os.path.exists(EXE_BUILT):
        raise SystemExit(f"找不到编译产物：{EXE_BUILT}\n请先完成 release 构建。")
    if os.path.getsize(EXE_BUILT) < 1_000_000:
        raise SystemExit("exe 体积异常偏小，疑似构建失败，终止打包。")
    if not os.path.exists(BAT_SRC):
        raise SystemExit(f"缺少 bat：{BAT_SRC}")

    stage = os.path.join(SRC, "_pkg_stage_446")
    if os.path.exists(stage):
        shutil.rmtree(stage)
    os.makedirs(stage, exist_ok=True)

    # 1) exe 改名拷贝
    shutil.copy2(EXE_BUILT, os.path.join(stage, EXE_NAME))

    # 2) 文档
    for src_rel, pkg_name in DOCS:
        s = os.path.join(DOC_DIR, src_rel)
        if not os.path.exists(s):
            raise SystemExit(f"缺少文档：{s}（请先从项目根复制到 {DOC_DIR}）")
        shutil.copy2(s, os.path.join(stage, pkg_name))

    # 3) 老电脑兼容 bat（走 CLI 零 GL 依赖路径）
    shutil.copy2(BAT_SRC, os.path.join(stage, "拖图片到我-压缩.bat"))

    # 4) 打包（Python zipfile 对含非 ASCII 的文件名自动设置 UTF-8 标志位，消除旧版乱码）
    out_zip = os.path.join(ARCHIVE_DIR, ZIP_NAME)
    if os.path.exists(out_zip):
        os.remove(out_zip)
    items = [EXE_NAME, "拖图片到我-压缩.bat"] + [p for _, p in DOCS]
    with zipfile.ZipFile(out_zip, "w", zipfile.ZIP_DEFLATED) as z:
        for fn in items:
            z.write(os.path.join(stage, fn), fn)

    # 5) 校验
    with zipfile.ZipFile(out_zip) as z:
        names = z.namelist()
        bad = [n for n in names if n not in set(items)]
        print("ZIP:", out_zip)
        print("条目数:", len(names))
        for n in names:
            print("  ", n, z.getinfo(n).file_size)
        assert not bad, f"出现非预期条目：{bad}"
        exe_bytes = z.read(EXE_NAME)
        assert len(exe_bytes) == os.path.getsize(os.path.join(stage, EXE_NAME)), "exe 大小不符"
    print("\n✅ 打包并校验通过：", out_zip)


if __name__ == "__main__":
    main()
