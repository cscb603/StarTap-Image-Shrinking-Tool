#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""端到端验证 v4.4.5 ICC→sRGB 色彩管理（使用真实尺寸图像，避开 4x4 微小图的重采样伪影）。

验证点：
  1. JSON 接口 color_space 字段驱动转换（srgb / keep 两条路径都走通，GUI/CLI/AI 共用同一通路）。
  2. srgb 模式：Display P3 像素正确转 sRGB + 输出嵌入 sRGB ICC。
  3. keep 模式：不转换、保留原 P3 ICC（零色彩回归）。
  4. 不依赖 Pillow 色彩管理：源图用 subsampling=0 逐位存储 + 手动注入 P3 ICC。
"""
import os, math, struct, subprocess, shutil, json, io, time

HERE = os.path.dirname(os.path.abspath(__file__))
EXE = os.path.join(HERE, "target", "release", "rust_image_compressor" + (".exe" if os.name == "nt" else ""))
# 每次用全新时间戳目录，避开 safe-delete 钩子（rmtree 被拦截、旧目录不清理）导致的陈旧输出跳过
WORK = os.path.join(HERE, "_e2e_work_%d" % int(time.time() * 1000))
os.makedirs(WORK, exist_ok=True)

D50 = (0.9642, 1.0, 0.8249)

def s15f16(v): return struct.pack(">i", int(math.floor(v * 65536.0 + 0.5)))
def xyz_tag(v): return b"XYZ " + b"\x00" * 4 + s15f16(v[0]) + s15f16(v[1]) + s15f16(v[2])
def para_srgb_tag():
    d = b"para" + b"\x00" * 4 + struct.pack(">H", 3) + b"\x00" * 2
    for v in [2.4, 1.0/1.055, 0.055/1.055, 1.0/12.92, 0.04045, 0.0, 0.0]:
        d += s15f16(v)
    return d
def text_desc_tag(s):
    asc = s.encode("ascii"); n = len(asc) + 1
    d = b"desc" + b"\x00" * 4 + struct.pack(">I", n) + asc + b"\x00"
    d += b"\x00" * 4 + b"\x00" * 4 + b"\x00" * 3 + b"\x00" * 67
    return d
def build_icc(r, g, b, name, trc):
    tags = [(b"desc", text_desc_tag(name)), (b"wtpt", xyz_tag(D50)),
            (b"rXYZ", xyz_tag(r)), (b"gXYZ", xyz_tag(g)), (b"bXYZ", xyz_tag(b)),
            (b"rTRC", trc), (b"gTRC", trc), (b"bTRC", trc)]
    cnt = len(tags); ts = 4 + cnt * 12; body = bytearray(); entries = []; seen = []
    for sig, data in tags:
        hit = next(((d, o) for d, o in seen if d == data), None)
        if hit:
            entries.append((sig, hit[1], len(data))); continue
        off = 128 + ts + len(body); entries.append((sig, off, len(data)))
        seen.append((data, off)); body += data
        while len(body) % 4 != 0: body += b"\x00"
    total = 128 + ts + len(body); out = bytearray()
    out += struct.pack(">I", total) + b"none" + struct.pack(">I", 0x02300000)
    out += b"mntr" + b"RGB " + b"XYZ " + b"\x00" * 12 + b"acsp"
    out += b"\x00" * 4 + b"\x00" * 4 + b"\x00" * 4 + b"\x00" * 4 + b"\x00" * 8 + struct.pack(">I", 0)
    out += s15f16(D50[0]) + s15f16(D50[1]) + s15f16(D50[2]) + b"\x00" * 4 + b"\x00" * 16 + b"\x00" * 28
    out += struct.pack(">I", cnt)
    for sig, off, size in entries: out += sig + struct.pack(">I", off) + struct.pack(">I", size)
    out += bytes(body); return bytes(out)

def parse_rxyz(icc):
    c = struct.unpack(">I", icc[128:132])[0]
    for i in range(c):
        b = 132 + i * 12
        if icc[b:b+4] == b"rXYZ":
            o = struct.unpack(">I", icc[b+4:b+8])[0]
            return (struct.unpack(">i", icc[o+8:o+12])[0]/65536.0,
                    struct.unpack(">i", icc[o+12:o+16])[0]/65536.0,
                    struct.unpack(">i", icc[o+16:o+20])[0]/65536.0)
    return None

# 自包含构造与 Rust p3_icc() 同源的 Display P3 profile（rXYZ/gXYZ/bXYZ 原色一致）
P3 = build_icc(
    (0.51512146, 0.24119568, -0.00105286),
    (0.29197693, 0.69224548, 0.04188538),
    (0.15710449, 0.06657410, 0.78407288),
    "Display P3", para_srgb_tag(),
)
P3_RXYZ = parse_rxyz(P3)
print("P3 profile 长度:", len(P3), "rXYZ:", tuple(round(x, 4) for x in P3_RXYZ))

from PIL import Image

def inject_icc(jb, icc):
    assert jb[:2] == b"\xff\xd8"
    payload = b"ICC_PROFILE\0" + bytes([1, 1]) + icc
    seg = b"\xff\xe2" + struct.pack(">H", len(payload) + 2) + payload
    return jb[:2] + seg + jb[2:]
def strip_icc(jb):
    out = bytearray(); i = 0; out += jb[:2]; i = 2
    while i < len(jb):
        if jb[i] != 0xFF: break
        m = jb[i+1]
        if m == 0xD8 or m == 0xD9 or 0xD0 <= m <= 0xD7: out += jb[i:i+2]; i += 2; continue
        sl = struct.unpack(">H", jb[i+2:i+4])[0]; seg = jb[i:i+2+sl]
        if m == 0xE2 and seg[4:16] == b"ICC_PROFILE\0": i += 2 + sl; continue
        out += seg; i += 2 + sl
    out += jb[i:]; return bytes(out)

# 已知 P3 编码 → 期望 sRGB（与 colorspace.rs 单元测试一致；纯原色，子采样安全）
S = 128
samples = {
    "red":    ((234, 51, 35),  (255, 0, 0)),
    "green":  ((117, 251, 76), (0, 255, 0)),
    "blue":   ((0, 0, 245),    (0, 0, 255)),
}
img = Image.new("RGB", (S, S))
px = img.load()
# 把图像切成 3 个竖条，分别填红/绿/蓝（P3 编码值）
col_w = S // 3
for x in range(S):
    if x < col_w: c = samples["red"][0]
    elif x < 2 * col_w: c = samples["green"][0]
    else: c = samples["blue"][0]
    for y in range(S):
        px[x, y] = c
raw = io.BytesIO()
img.save(raw, "JPEG", quality=100, subsampling=0)
src = inject_icc(raw.getvalue(), P3)
SRC = os.path.join(WORK, "p3_src.jpg")
with open(SRC, "wb") as f:
    f.write(src)
# 校验：剥离 ICC 后重开应仍是字面量（避免 Pillow 加载时按 ICC 色彩管理）
chk = Image.open(io.BytesIO(strip_icc(src))).convert("RGB")
assert chk.load()[0, 0] == (234, 51, 35), "源图字面像素未保留，测试构造失败"
assert chk.load()[col_w + 1, 0] == (117, 251, 76), "源图绿条字面像素未保留"
print("源图字面像素校验通过 ✅（逐位保留 P3 编码）")

def run(mode, outdir):
    cmd = [EXE, "--json-in", json.dumps({
        "files": [SRC], "color_space": mode, "output_dir": outdir,
        "keep_original_name": True, "quality": 100, "force": True,
    })]
    r = subprocess.run(cmd, capture_output=True, text=True, cwd=HERE, timeout=180)
    print(f"[{mode}] returncode={r.returncode}")
    if r.stderr.strip():
        print("  stderr:", r.stderr.strip()[:400])
    return r

# --- srgb 模式 ---
srgb_dir = os.path.join(WORK, "srgb")
run("srgb", srgb_dir)
out_srgb = os.path.join(srgb_dir, "p3_src.jpg")
assert os.path.exists(out_srgb), "srgb 模式无输出"
im = Image.open(out_srgb)
icc = im.info.get("icc_profile")
assert icc, "srgb 输出未嵌入 ICC"
out_rxyz = parse_rxyz(icc)
print("srgb 输出 ICC rXYZ:", tuple(round(x, 4) for x in out_rxyz))
assert abs(out_rxyz[0]-0.436) < 0.01 and abs(out_rxyz[1]-0.222) < 0.01, "嵌入的不是 sRGB profile"
op = im.convert("RGB").load()
ok = True
checks = [("红条", 1, samples["red"][1]), ("绿条", col_w+1, samples["green"][1]), ("蓝条", 2*col_w+1, samples["blue"][1])]
for label, xpos, want in checks:
    got = op[xpos, S//2]
    diff = max(abs(got[c]-want[c]) for c in range(3))
    flag = "OK" if diff <= 8 else "FAIL"
    if diff > 8: ok = False
    print(f"  {label} 期望{want} 得到{got} 最大偏差{diff} {flag}")
assert ok, "srgb 模式转换结果偏差过大"

# --- keep 模式（零色彩回归：不转换、保留原 P3 ICC）---
keep_dir = os.path.join(WORK, "keep")
run("keep", keep_dir)
out_keep = os.path.join(keep_dir, "p3_src.jpg")
assert os.path.exists(out_keep), "keep 模式无输出"
kim = Image.open(out_keep)
kicc = kim.info.get("icc_profile")
assert kicc, "keep 模式未保留 ICC"
keep_rxyz = parse_rxyz(kicc)
print("keep 输出 ICC rXYZ:", tuple(round(x, 4) for x in keep_rxyz))
# 关键：keep 必须保留原 P3（红原色与 sRGB 明显不同），绝不能偷偷转成 sRGB；
# 同时整体 rXYZ 应与源 P3 一致（P3 绿原色 0.241 与 sRGB 0.222 接近，故用红原色区分）。
assert abs(keep_rxyz[0]-0.436) > 0.03, "keep 模式错误地转成了 sRGB（色彩回归！）"
assert max(abs(keep_rxyz[i]-P3_RXYZ[i]) for i in range(3)) < 0.02, \
    "keep 模式未保留原始 P3 ICC"
kp = kim.convert("RGB").load()
# 纯原色子采样安全：keep 输出像素应≈源 P3 编码值
for label, xpos, (p3, _) in [("红条", 1, samples["red"]), ("绿条", col_w+1, samples["green"]), ("蓝条", 2*col_w+1, samples["blue"])]:
    got = kp[xpos, S//2]
    diff = max(abs(got[c]-p3[c]) for c in range(3))
    print(f"  keep {label} 源P3{p3} 输出{got} 偏差{diff} {'OK' if diff<=8 else 'FAIL'}")
    assert diff <= 8, f"keep 模式 {label} 像素偏差过大（非预期转换）"
print("keep 模式保留原 P3 ICC、像素未转换 ✅")

print("\n✅ 端到端通过：srgb 模式正确转换并嵌入 sRGB ICC；keep 模式逐位保留原 P3 ICC，零回归。")
