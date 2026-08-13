#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""打包 图片高速压缩_Win_v4.4.5.zip（含 .exe + 四份说明文档，UTF-8 文件名）。"""
import os, shutil, zipfile

SRC = r"H:/py代码3/_work_444_src"
EXE_BUILT = os.path.join(SRC, "target", "release", "rust_image_compressor.exe")
DOC_DIR = os.path.join(SRC, "_pkg_src_445")
ARCHIVE_DIR = r"H:/存档/星 TAP 软件"

EXE_NAME = "图片高速压缩.exe"
ZIP_NAME = "图片高速压缩_Win_v4.4.5.zip"

# (源文件相对 _pkg_src_445, 包内文件名)
DOCS = [
    ("使用说明_win.txt", "使用说明_win.txt"),
    ("使用说明_v4.4.5.md", "使用说明_v4.4.5.md"),
    ("AGENTS.md", "AGENTS.md"),
    ("Release_Notes_v4.4.5.md", "Release_Notes_v4.4.5.md"),
]

def main():
    if not os.path.exists(EXE_BUILT):
        raise SystemExit(f"找不到编译产物：{EXE_BUILT}\n请先完成 release 构建。")
    if os.path.getsize(EXE_BUILT) < 1_000_000:
        raise SystemExit("exe 体积异常偏小，疑似构建失败，终止打包。")

    stage = os.path.join(SRC, "_pkg_stage_445")
    if os.path.exists(stage):
        shutil.rmtree(stage)
    os.makedirs(stage, exist_ok=True)

    # 1) exe 改名拷贝
    shutil.copy2(EXE_BUILT, os.path.join(stage, EXE_NAME))

    # 2) 文档
    for src_rel, pkg_name in DOCS:
        s = os.path.join(DOC_DIR, src_rel)
        if not os.path.exists(s):
            raise SystemExit(f"缺少文档：{s}")
        shutil.copy2(s, os.path.join(stage, pkg_name))

    # 3) 打包（Python zipfile 对含非 ASCII 的文件名自动设置 UTF-8 标志位，消除旧版乱码）
    out_zip = os.path.join(ARCHIVE_DIR, ZIP_NAME)
    if os.path.exists(out_zip):
        os.remove(out_zip)
    with zipfile.ZipFile(out_zip, "w", zipfile.ZIP_DEFLATED) as z:
        for fn in [EXE_NAME] + [p for _, p in DOCS]:
            z.write(os.path.join(stage, fn), fn)

    # 4) 校验
    with zipfile.ZipFile(out_zip) as z:
        names = z.namelist()
        bad = [n for n in names if n not in {EXE_NAME} | {p for _, p in DOCS}]
        print("ZIP:", out_zip)
        print("条目数:", len(names))
        for n in names:
            print("  ", n, z.getinfo(n).file_size)
        assert not bad, f"出现非预期条目：{bad}"
        # 验证 exe 可解压且完整
        exe_bytes = z.read(EXE_NAME)
        assert len(exe_bytes) == os.path.getsize(os.path.join(stage, EXE_NAME)), "exe 大小不符"
    print("\n✅ 打包并校验通过：", out_zip)

if __name__ == "__main__":
    main()
