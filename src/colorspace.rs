//! 输入端色彩管理（纯算法，零新依赖）
//!
//! # 为什么需要这个模块
//!
//! `image::load_from_memory` / `image::open` 只解码像素，**完全忽略文件里的 ICC
//! profile**。而现代相机（iPhone 全系、多数微单）默认输出 **Display P3**，专业修图
//! 链路常见 **Adobe RGB**。同一个颜色在不同色域里的编码数值完全不同：
//!
//! | 颜色 | sRGB 编码 | Display P3 编码 | Adobe RGB 编码 |
//! |------|-----------|-----------------|----------------|
//! | 纯红 | (255,0,0) | (234,51,35)     | (219,0,0)      |
//! | 纯绿 | (0,255,0) | (117,251,76)    | (144,255,60)   |
//!
//! 如果把 P3 的 `(234,51,35)` 当作 sRGB 直接送进管线，红色就会**明显变淡偏橙**——
//! 这不是"风格"，是系统性偏色，而且发生在最主流的输入源上。
//!
//! # 做法
//!
//! 解析源文件的 ICC profile（matrix/TRC 类，覆盖 sRGB / Display P3 / Adobe RGB /
//! ProPhoto / 各种相机与显示器 profile），把像素转换成**等效 sRGB 编码**，再进管线。
//! 整条压缩管线因此完全不用改动，也不会增加内存或体积。
//!
//! 转换链：`device 值 --TRC--> profile 线性 --3x3--> XYZ(D50) --Bradford--> XYZ(D65)
//! --3x3--> 线性 sRGB --sRGB TRC--> sRGB 编码`
//!
//! # 恒等保证
//!
//! 源文件本身就是 sRGB（或无 ICC）时，[`IccTransform::from_icc`] 返回 `None`，
//! 像素**逐位不变**——不会因为"多走了一道色彩管理"而让老用户的图发生任何变化。
//!
//! # 不做什么
//!
//! - 不解析 LUT 型（`mAB `/`mBA `）profile：那是打印机/CMYK 的路子，照片输入基本
//!   都是 matrix/TRC。解析失败就原样放行，绝不因为色彩管理让图打不开。
//! - 不做输出端广色域：管线内部是 8bit sRGB，转出 P3 只会损失精度、不会多出色彩。
//!   导出统一 sRGB 并嵌入 ICC 标签（见 [`srgb_icc_profile`]）消除下游歧义。
//!
//! 本模块从初色（Chuse）`colorspace.rs` 移植，仅依赖 `image` + `rayon`，无任何外部
//! ICC 库（LittleCMS 等）。

use rayon::prelude::*;

// ──────────────────────────────────────────────
// 常量矩阵
// ──────────────────────────────────────────────

/// Bradford 色度适应矩阵（锥体响应域）。
const BRADFORD: [[f32; 3]; 3] = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];

/// Bradford 逆矩阵。
const BRADFORD_INV: [[f32; 3]; 3] = [
    [0.9869929, -0.1470543, 0.1599627],
    [0.4323053, 0.5183603, 0.0492912],
    [-0.0085287, 0.0400428, 0.9684867],
];

/// XYZ(D65) → 线性 sRGB。
const XYZ_D65_TO_LIN_SRGB: [[f32; 3]; 3] = [
    [3.2404542, -1.5371385, -0.4985314],
    [-0.969266, 1.8760108, 0.041556],
    [0.0556434, -0.2040259, 1.0572252],
];

/// ICC PCS 标准照明体 D50 的 XYZ。
const D50: [f32; 3] = [0.9642, 1.0, 0.8249];
/// D65 白点 XYZ。
const D65: [f32; 3] = [0.95047, 1.0, 1.08883];

// ──────────────────────────────────────────────
// 传输曲线（TRC）
// ──────────────────────────────────────────────

/// ICC 传输曲线：把设备编码值 `[0,1]` 映射到线性光 `[0,1]`。
#[derive(Debug, Clone, PartialEq)]
pub enum Trc {
    /// 恒等（`curv` count=0）。
    Identity,
    /// 纯幂函数 `y = x^g`（`curv` count=1 或 `para` type 0）。
    Gamma(f32),
    /// 采样表（`curv` count>1），输入等间距，线性插值。
    Table(Vec<f32>),
    /// 参数化曲线（`para` type 1..4）：
    /// `x >= d` 时 `y = (a*x + b)^g + e`，否则 `y = c*x + f`。
    Parametric {
        g: f32,
        a: f32,
        b: f32,
        c: f32,
        d: f32,
        e: f32,
        f: f32,
    },
}

impl Trc {
    /// 求值：设备编码 → 线性光。输入超界会被夹到 `[0,1]`。
    pub fn eval(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Trc::Identity => x,
            Trc::Gamma(g) => x.powf(*g),
            Trc::Table(t) => {
                if t.is_empty() {
                    return x;
                }
                if t.len() == 1 {
                    return t[0];
                }
                let pos = x * (t.len() - 1) as f32;
                let i = pos.floor() as usize;
                if i + 1 >= t.len() {
                    return t[t.len() - 1];
                }
                let frac = pos - i as f32;
                t[i] * (1.0 - frac) + t[i + 1] * frac
            }
            Trc::Parametric {
                g,
                a,
                b,
                c,
                d,
                e,
                f,
            } => {
                if x >= *d {
                    let base = a * x + b;
                    if base <= 0.0 {
                        *e
                    } else {
                        base.powf(*g) + e
                    }
                } else {
                    c * x + f
                }
            }
        }
    }

    /// 标准 sRGB 传输曲线（用于比对源 profile 是否已经就是 sRGB）。
    pub fn srgb() -> Trc {
        Trc::Parametric {
            g: 2.4,
            a: 1.0 / 1.055,
            b: 0.055 / 1.055,
            c: 1.0 / 12.92,
            d: 0.04045,
            e: 0.0,
            f: 0.0,
        }
    }

    /// 与另一条曲线在 32 个采样点上是否处处接近。
    fn close_to(&self, other: &Trc, tol: f32) -> bool {
        (0..=32).all(|i| {
            let x = i as f32 / 32.0;
            (self.eval(x) - other.eval(x)).abs() <= tol
        })
    }
}

// ──────────────────────────────────────────────
// ICC 解析
// ──────────────────────────────────────────────

#[inline]
fn be_u32(d: &[u8], off: usize) -> Option<u32> {
    d.get(off..off + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

#[inline]
fn be_u16(d: &[u8], off: usize) -> Option<u16> {
    d.get(off..off + 2)
        .map(|s| u16::from_be_bytes([s[0], s[1]]))
}

/// s15Fixed16Number → f32。
#[inline]
fn s15f16(d: &[u8], off: usize) -> Option<f32> {
    be_u32(d, off).map(|v| (v as i32) as f32 / 65536.0)
}

/// 在 tag table 里找一个 tag，返回其数据切片。
fn find_tag<'a>(icc: &'a [u8], sig: &[u8; 4]) -> Option<&'a [u8]> {
    let count = be_u32(icc, 128)? as usize;
    // 防御：tag table 自身必须落在 profile 内，且数量合理（ICC 实际不会超过几十个）。
    if count > 1024 || 132 + count * 12 > icc.len() {
        return None;
    }
    for i in 0..count {
        let base = 132 + i * 12;
        let s = icc.get(base..base + 4)?;
        if s == sig {
            let off = be_u32(icc, base + 4)? as usize;
            let size = be_u32(icc, base + 8)? as usize;
            return icc.get(off..off.checked_add(size)?);
        }
    }
    None
}

/// 解析 XYZType tag，返回第一组 XYZ。
fn parse_xyz(tag: &[u8]) -> Option<[f32; 3]> {
    if tag.len() < 20 || &tag[0..4] != b"XYZ " {
        return None;
    }
    Some([s15f16(tag, 8)?, s15f16(tag, 12)?, s15f16(tag, 16)?])
}

/// 解析 curveType / parametricCurveType tag。
fn parse_trc(tag: &[u8]) -> Option<Trc> {
    if tag.len() < 12 {
        return None;
    }
    match &tag[0..4] {
        b"curv" => {
            let n = be_u32(tag, 8)? as usize;
            match n {
                0 => Some(Trc::Identity),
                1 => {
                    // u8Fixed8Number
                    let raw = be_u16(tag, 12)?;
                    Some(Trc::Gamma(raw as f32 / 256.0))
                }
                _ => {
                    if n > 1 << 16 || 12 + n * 2 > tag.len() {
                        return None;
                    }
                    let t = (0..n)
                        .map(|i| be_u16(tag, 12 + i * 2).unwrap_or(0) as f32 / 65535.0)
                        .collect();
                    Some(Trc::Table(t))
                }
            }
        }
        b"para" => {
            let ftype = be_u16(tag, 8)?;
            let p = |i: usize| s15f16(tag, 12 + i * 4);
            match ftype {
                0 => Some(Trc::Gamma(p(0)?)),
                1 => {
                    let (g, a, b) = (p(0)?, p(1)?, p(2)?);
                    Some(Trc::Parametric {
                        g,
                        a,
                        b,
                        c: 0.0,
                        d: safe_div(-b, a),
                        e: 0.0,
                        f: 0.0,
                    })
                }
                2 => {
                    let (g, a, b, c) = (p(0)?, p(1)?, p(2)?, p(3)?);
                    Some(Trc::Parametric {
                        g,
                        a,
                        b,
                        c: 0.0,
                        d: safe_div(-b, a),
                        e: c,
                        f: c,
                    })
                }
                3 => {
                    let (g, a, b, c, d) = (p(0)?, p(1)?, p(2)?, p(3)?, p(4)?);
                    Some(Trc::Parametric {
                        g,
                        a,
                        b,
                        c,
                        d,
                        e: 0.0,
                        f: 0.0,
                    })
                }
                4 => Some(Trc::Parametric {
                    g: p(0)?,
                    a: p(1)?,
                    b: p(2)?,
                    c: p(3)?,
                    d: p(4)?,
                    e: p(5)?,
                    f: p(6)?,
                }),
                _ => None,
            }
        }
        _ => None,
    }
}

#[inline]
fn safe_div(n: f32, d: f32) -> f32 {
    if d.abs() < 1e-9 {
        0.0
    } else {
        n / d
    }
}

// ──────────────────────────────────────────────
// 矩阵工具
// ──────────────────────────────────────────────

fn mat_mul(a: &[[f32; 3]; 3], b: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut out = [[0.0f32; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

#[inline]
fn mat_apply(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// Bradford 色度适应：`src_white` → `dst_white`。
fn adaptation_matrix(src_white: [f32; 3], dst_white: [f32; 3]) -> [[f32; 3]; 3] {
    let s = mat_apply(&BRADFORD, src_white);
    let d = mat_apply(&BRADFORD, dst_white);
    let diag = [
        [safe_div(d[0], s[0]), 0.0, 0.0],
        [0.0, safe_div(d[1], s[1]), 0.0],
        [0.0, 0.0, safe_div(d[2], s[2])],
    ];
    mat_mul(&BRADFORD_INV, &mat_mul(&diag, &BRADFORD))
}

// ──────────────────────────────────────────────
// sRGB 传输函数
// ──────────────────────────────────────────────

#[inline]
fn lin_to_srgb_f32(l: f32) -> f32 {
    let l = l.clamp(0.0, 1.0);
    if l <= 0.0031308 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

// ──────────────────────────────────────────────
// 转换器
// ──────────────────────────────────────────────

/// 从源 profile 到 sRGB 的完整转换（TRC + 3x3 矩阵）。
///
/// 只有当源确实不是 sRGB 时才会被构造出来；否则 [`IccTransform::from_icc`]
/// 返回 `None`，调用方直接放行原像素（逐位不变）。
#[derive(Debug, Clone)]
pub struct IccTransform {
    /// 每通道 256 项查表：u8 设备值 → profile 线性光。
    decode: [[f32; 256]; 3],
    /// profile 线性 RGB → 线性 sRGB。
    matrix: [[f32; 3]; 3],
    /// 人类可读的源空间名（用于 UI 提示）。
    pub source_name: String,
}

impl IccTransform {
    /// 解析 ICC 字节流。返回：
    /// - `Some(t)`：源不是 sRGB，需要按 `t` 转换；
    /// - `None`：源已是 sRGB / 无法识别 / 非 matrix-TRC，原样放行。
    pub fn from_icc(icc: &[u8]) -> Option<IccTransform> {
        // header 128 字节 + tag count 4 字节
        if icc.len() < 132 {
            return None;
        }
        // 只处理 RGB 输入且 PCS 为 XYZ 的 matrix/TRC profile。
        // PCS=Lab 的 profile 走 LUT 路径，本模块不覆盖（照片输入极罕见）。
        if icc.get(16..20)? != b"RGB " || icc.get(20..24)? != b"XYZ " {
            return None;
        }

        let r_xyz = parse_xyz(find_tag(icc, b"rXYZ")?)?;
        let g_xyz = parse_xyz(find_tag(icc, b"gXYZ")?)?;
        let b_xyz = parse_xyz(find_tag(icc, b"bXYZ")?)?;

        let r_trc = parse_trc(find_tag(icc, b"rTRC")?)?;
        let g_trc = parse_trc(find_tag(icc, b"gTRC")?)?;
        let b_trc = parse_trc(find_tag(icc, b"bTRC")?)?;

        // profile 线性 RGB → PCS XYZ（列向量拼成矩阵）
        let m_prof = [
            [r_xyz[0], g_xyz[0], b_xyz[0]],
            [r_xyz[1], g_xyz[1], b_xyz[1]],
            [r_xyz[2], g_xyz[2], b_xyz[2]],
        ];

        // 源白点取三原色之和 —— 即 RGB=(1,1,1) 映射到的 XYZ，定义上就是这个矩阵的白点。
        //
        // 为什么不读 `wtpt`：实测 Apple / Adobe 的 sRGB、Adobe RGB profile 里 `wtpt`
        // 写的是 D65 `[0.9505, 1.0, 1.0891]`，但 rXYZ+gXYZ+bXYZ 求和却是 D50
        // `[0.9642, 1.0, 0.8249]`（原色已按 ICC 要求适应到 PCS 白点）。照搬 `wtpt`
        // 会做反色适应、把整张图弄偏。用求和推导则两种写法都正确。
        let src_white = [
            r_xyz[0] + g_xyz[0] + b_xyz[0],
            r_xyz[1] + g_xyz[1] + b_xyz[1],
            r_xyz[2] + g_xyz[2] + b_xyz[2],
        ];
        // 退化 profile（全零 / 负白点）直接放弃转换，绝不让图变成一团黑。
        if src_white[1] < 1e-4 || src_white[0] <= 0.0 || src_white[2] <= 0.0 {
            return None;
        }
        let adapt = adaptation_matrix(src_white, D65);
        let matrix = mat_mul(&XYZ_D65_TO_LIN_SRGB, &mat_mul(&adapt, &m_prof));

        // 已经是 sRGB？矩阵接近单位阵 + TRC 接近 sRGB 曲线 → 不转换（逐位不变）。
        let srgb_trc = Trc::srgb();
        let mat_is_identity = (0..3).all(|i| {
            (0..3).all(|j| {
                let want = if i == j { 1.0 } else { 0.0 };
                (matrix[i][j] - want).abs() < 0.01
            })
        });
        if mat_is_identity
            && r_trc.close_to(&srgb_trc, 0.004)
            && g_trc.close_to(&srgb_trc, 0.004)
            && b_trc.close_to(&srgb_trc, 0.004)
        {
            return None;
        }

        let mut decode = [[0.0f32; 256]; 3];
        for (ch, trc) in [&r_trc, &g_trc, &b_trc].iter().enumerate() {
            for (i, slot) in decode[ch].iter_mut().enumerate() {
                *slot = trc.eval(i as f32 / 255.0);
            }
        }

        Some(IccTransform {
            decode,
            matrix,
            source_name: profile_description(icc).unwrap_or_else(|| "嵌入色彩配置".to_string()),
        })
    }

    /// 转换一个 8bit 像素到 sRGB 编码。
    #[inline]
    pub fn apply_pixel(&self, r: u8, g: u8, b: u8) -> [u8; 3] {
        let lin = [
            self.decode[0][r as usize],
            self.decode[1][g as usize],
            self.decode[2][b as usize],
        ];
        let s = mat_apply(&self.matrix, lin);
        [
            (lin_to_srgb_f32(s[0]) * 255.0).round() as u8,
            (lin_to_srgb_f32(s[1]) * 255.0).round() as u8,
            (lin_to_srgb_f32(s[2]) * 255.0).round() as u8,
        ]
    }

    /// 就地转换 RGB8 缓冲（rayon 并行，4000×3000 约几十毫秒）。
    pub fn apply_rgb8(&self, buf: &mut [u8]) {
        buf.par_chunks_mut(3).for_each(|px| {
            if px.len() == 3 {
                let out = self.apply_pixel(px[0], px[1], px[2]);
                px.copy_from_slice(&out);
            }
        });
    }

    /// 就地转换 RGBA8 缓冲（alpha 原样保留）。
    pub fn apply_rgba8(&self, buf: &mut [u8]) {
        buf.par_chunks_mut(4).for_each(|px| {
            if px.len() == 4 {
                let out = self.apply_pixel(px[0], px[1], px[2]);
                px[0] = out[0];
                px[1] = out[1];
                px[2] = out[2];
            }
        });
    }
}

/// 从 `desc`（v2）或 `dscm`/`desc`（v4 multiLocalizedUnicode）里抠出 profile 名字。
fn profile_description(icc: &[u8]) -> Option<String> {
    let tag = find_tag(icc, b"desc")?;
    match tag.get(0..4)? {
        // v2 textDescriptionType: 8..12 = ASCII 长度（含结尾 \0）
        b"desc" => {
            let n = be_u32(tag, 8)? as usize;
            if n == 0 || 12 + n > tag.len() {
                return None;
            }
            let raw = &tag[12..12 + n - 1]; // 去掉结尾 \0
            Some(String::from_utf8_lossy(raw).trim().to_string())
        }
        // v4 multiLocalizedUnicodeType: UTF-16BE
        b"mluc" => {
            let len = be_u32(tag, 20)? as usize;
            let off = be_u32(tag, 24)? as usize;
            if len == 0 || off + len > tag.len() {
                return None;
            }
            let units: Vec<u16> = tag[off..off + len]
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            Some(String::from_utf16_lossy(&units).trim().to_string())
        }
        _ => None,
    }
}

// ──────────────────────────────────────────────
// 色彩管理的解码入口
// ──────────────────────────────────────────────

/// 一次色彩管理解码的结果。
pub struct ManagedImage {
    pub image: image::DynamicImage,
    /// `Some(名字)` = 做了色域转换（用于 UI 提示"已从 Display P3 转换"）；
    /// `None` = 源本身就是 sRGB 或无 ICC，像素逐位未动。
    pub converted_from: Option<String>,
}

/// 对已解码的图像套用 ICC 转换（供内存中已有图像 / 下游复用）。
///
/// 与 `image::open()` 的唯一区别：会读取文件里的 ICC profile，若源不是 sRGB
/// （P3 / Adobe RGB / 相机 profile 等）则把像素转换成等效 sRGB 编码。
/// 源是 sRGB 或无 ICC 时行为与 `image::open()` **完全一致**（逐位不变）。
///
/// 任何一步出问题（ICC 畸形、格式不支持读 profile）都会安静降级为普通解码——
/// 色彩管理绝不能成为"图打不开"的新理由。
pub fn color_manage(image: image::DynamicImage, icc: Option<&[u8]>) -> ManagedImage {
    let Some(transform) = icc.and_then(IccTransform::from_icc) else {
        return ManagedImage {
            image,
            converted_from: None,
        };
    };

    // 只在确实要转换时才规整为 8bit：sRGB 图保持原有位深与通道，行为零变化。
    let converted = if image.color().has_alpha() {
        let mut buf = image.to_rgba8();
        transform.apply_rgba8(buf.as_mut());
        image::DynamicImage::ImageRgba8(buf)
    } else {
        let mut buf = image.to_rgb8();
        transform.apply_rgb8(buf.as_mut());
        image::DynamicImage::ImageRgb8(buf)
    };

    ManagedImage {
        image: converted,
        converted_from: Some(transform.source_name),
    }
}

// ──────────────────────────────────────────────
// 输出端：手写 sRGB ICC profile + JPEG 嵌入
// ──────────────────────────────────────────────

/// 生成一份最小合规的 sRGB v2 matrix/TRC ICC profile（约 400 字节）。
///
/// 导出时嵌入它，下游软件（浏览器 / 微信 / Photoshop / 系统预览）就不会因为
/// 源文件残留的 `ColorSpace=Uncalibrated` EXIF 标签而误判色彩空间。
/// 纯代码构造，不引入任何外部 profile 文件，体积代价可忽略。
pub fn srgb_icc_profile() -> Vec<u8> {
    // sRGB 原色的 XYZ(D50)，即 ICC 官方 sRGB profile 里的 rXYZ/gXYZ/bXYZ 值。
    const R: [f32; 3] = [0.436_065_67, 0.222_488_4, 0.013_916_016];
    const G: [f32; 3] = [0.385_147_1, 0.716_873_1, 0.097_076_416];
    const B: [f32; 3] = [0.143_066_4, 0.060_607_91, 0.714_096_37];

    // tag 表：(签名, 数据)
    let trc = para_srgb_tag();
    let tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"desc", text_desc_tag("sRGB IEC61966-2.1")),
        (b"wtpt", xyz_tag(D50)),
        (b"rXYZ", xyz_tag(R)),
        (b"gXYZ", xyz_tag(G)),
        (b"bXYZ", xyz_tag(B)),
        (b"rTRC", trc.clone()),
        (b"gTRC", trc.clone()),
        (b"bTRC", trc),
        (b"cprt", text_tag("Public Domain")),
    ];

    let count = tags.len();
    let table_size = 4 + count * 12;
    let mut body = Vec::new();
    let mut entries: Vec<(&[u8; 4], u32, u32)> = Vec::new();
    // 相同内容的 tag（三条 TRC）共享同一段数据，ICC 明确允许，省 60 字节。
    let mut seen: Vec<(Vec<u8>, u32)> = Vec::new();
    for (sig, data) in &tags {
        if let Some((_, off)) = seen.iter().find(|(d, _)| d == data) {
            entries.push((sig, *off, data.len() as u32));
            continue;
        }
        let off = (128 + table_size + body.len()) as u32;
        entries.push((sig, off, data.len() as u32));
        seen.push((data.clone(), off));
        body.extend_from_slice(data);
        while body.len() % 4 != 0 {
            body.push(0); // tag 数据 4 字节对齐
        }
    }

    let total = 128 + table_size + body.len();
    let mut out = Vec::with_capacity(total);

    // ── header (128 bytes) ──
    out.extend_from_slice(&(total as u32).to_be_bytes()); // 0  profile size
    out.extend_from_slice(b"none"); // 4  preferred CMM
    out.extend_from_slice(&0x0230_0000u32.to_be_bytes()); // 8  version 2.3
    out.extend_from_slice(b"mntr"); // 12 device class = display
    out.extend_from_slice(b"RGB "); // 16 data colour space
    out.extend_from_slice(b"XYZ "); // 20 PCS
    out.extend_from_slice(&[0u8; 12]); // 24 date/time（全 0 = 未指定）
    out.extend_from_slice(b"acsp"); // 36 signature
    out.extend_from_slice(&[0u8; 4]); // 40 platform
    out.extend_from_slice(&[0u8; 4]); // 44 flags
    out.extend_from_slice(&[0u8; 4]); // 48 device manufacturer
    out.extend_from_slice(&[0u8; 4]); // 52 device model
    out.extend_from_slice(&[0u8; 8]); // 56 device attributes
    out.extend_from_slice(&0u32.to_be_bytes()); // 64 rendering intent = perceptual
    for v in D50 {
        out.extend_from_slice(&to_s15f16(v).to_be_bytes()); // 68 PCS illuminant
    }
    out.extend_from_slice(&[0u8; 4]); // 80 profile creator
    out.extend_from_slice(&[0u8; 16]); // 84 profile ID
    out.extend_from_slice(&[0u8; 28]); // 100 reserved
    debug_assert_eq!(out.len(), 128);

    // ── tag table ──
    out.extend_from_slice(&(count as u32).to_be_bytes());
    for (sig, off, size) in &entries {
        out.extend_from_slice(*sig);
        out.extend_from_slice(&off.to_be_bytes());
        out.extend_from_slice(&size.to_be_bytes());
    }

    // ── tag data ──
    out.extend_from_slice(&body);
    out
}

/// 进程级缓存的手写 sRGB profile。
///
/// 每张输出 JPEG 都要嵌一份 sRGB ICC，`srgb_icc_profile()` 每次重建约 400 字节
/// （多次堆分配）。转 sRGB 是默认主路径，批量处理时这笔开销会放大；用
/// `OnceLock` 缓存一次、全局复用，零额外分配。
static SRGB_ICC_CACHE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

/// 返回进程内唯一的手写 sRGB profile 副本引用。
pub fn srgb_icc_profile_cached() -> &'static [u8] {
    SRGB_ICC_CACHE.get_or_init(srgb_icc_profile)
}

#[inline]
fn to_s15f16(v: f32) -> i32 {
    (v * 65536.0).round() as i32
}

fn xyz_tag(v: [f32; 3]) -> Vec<u8> {
    let mut d = Vec::with_capacity(20);
    d.extend_from_slice(b"XYZ ");
    d.extend_from_slice(&[0u8; 4]);
    for c in v {
        d.extend_from_slice(&to_s15f16(c).to_be_bytes());
    }
    d
}

/// parametricCurveType type 3 = 精确 sRGB 曲线。
/// 参数顺序（ICC）：[γ, a, b, c, d, e, f]，共 7 个 s15f16。
/// 注意 `Trc::Parametric` 的字段命名（c=线性斜率/e=幂分支偏移）与本模块 eval 自洽：
/// 此处写入 c=1/12.92、e=0、f=0，解析后与 `Trc::srgb()` 完全一致。
fn para_srgb_tag() -> Vec<u8> {
    let mut d = Vec::with_capacity(40);
    d.extend_from_slice(b"para");
    d.extend_from_slice(&[0u8; 4]);
    d.extend_from_slice(&3u16.to_be_bytes()); // function type 3
    d.extend_from_slice(&[0u8; 2]); // reserved
    for v in [
        2.4f32,
        1.0 / 1.055,
        0.055 / 1.055,
        1.0 / 12.92,
        0.04045,
        0.0,
        0.0,
    ] {
        d.extend_from_slice(&to_s15f16(v).to_be_bytes());
    }
    d
}

/// v2 textDescriptionType。
fn text_desc_tag(s: &str) -> Vec<u8> {
    let ascii: Vec<u8> = s.bytes().filter(|b| b.is_ascii()).collect();
    let n = ascii.len() + 1; // 含结尾 \0
    let mut d = Vec::with_capacity(90 + n);
    d.extend_from_slice(b"desc");
    d.extend_from_slice(&[0u8; 4]);
    d.extend_from_slice(&(n as u32).to_be_bytes());
    d.extend_from_slice(&ascii);
    d.push(0);
    d.extend_from_slice(&[0u8; 4]); // Unicode language code
    d.extend_from_slice(&[0u8; 4]); // Unicode count
    d.extend_from_slice(&[0u8; 3]); // ScriptCode code + count
    d.extend_from_slice(&[0u8; 67]); // ScriptCode 描述固定 67 字节
    d
}

/// v2 textType。
fn text_tag(s: &str) -> Vec<u8> {
    let mut d = Vec::with_capacity(12 + s.len());
    d.extend_from_slice(b"text");
    d.extend_from_slice(&[0u8; 4]);
    d.extend_from_slice(s.as_bytes());
    d.push(0);
    d
}

/// 在 JPEG 字节流里嵌入 sRGB ICC profile（APP2 `ICC_PROFILE` 段），
/// 同时移除任何已有的 `ICC_PROFILE` 段，避免重复/冲突。其他段
/// （EXIF/XMP/Adobe 等）原样保留。解析失败或不是 JPEG 则原样返回。
///
/// 仅用于「转 sRGB」模式的 JPEG 输出（社交分享主路径），确保微信 / 公众号 /
/// 浏览器按标准 sRGB 解释像素，不再因残留广色域标签而偏色。
pub fn embed_jpeg_srgb_profile(data: &[u8], icc: &[u8]) -> Vec<u8> {
    // 必须是 JPEG（以 SOI FFD8 开头）
    if data.len() < 4 || data[0..2] != [0xFF, 0xD8] {
        return data.to_vec();
    }
    let icc_chunk = build_jpeg_icc_segment(icc);

    let mut out = Vec::with_capacity(data.len() + icc_chunk.len());
    out.extend_from_slice(&data[0..2]); // SOI
    out.extend_from_slice(&icc_chunk); // 紧跟 SOI 插入我们的 sRGB 段
    let mut pos = 2usize;
    while pos + 1 < data.len() {
        let b0 = data[pos];
        let b1 = data[pos + 1];
        if b0 != 0xFF {
            out.push(b0);
            pos += 1;
            continue;
        }
        let marker = b1;
        if marker == 0xDA {
            // SOS：后面是压缩数据，直到 EOI；原样复制剩余全部
            out.extend_from_slice(&data[pos..]);
            break;
        }
        if pos + 4 > data.len() {
            out.extend_from_slice(&data[pos..]);
            break;
        }
        let seg_len = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize;
        if seg_len < 2 || pos + 2 + seg_len > data.len() {
            out.extend_from_slice(&data[pos..]);
            break;
        }
        let seg_data = &data[pos..pos + 2 + seg_len];
        // 跳过已有的 ICC_PROFILE 段（APP2 且 payload 以 12 字节 "ICC_PROFILE\0" 开头）。
        // seg_data = [FF E2 Lh Ll payload...]，payload[0..12] 即签名，故取 [4..16]。
        let is_existing_icc =
            marker == 0xE2 && seg_data.len() >= 16 && &seg_data[4..16] == b"ICC_PROFILE\0";
        if !is_existing_icc {
            out.extend_from_slice(seg_data);
        }
        pos += 2 + seg_len;
    }
    out
}

/// 构造单个 JPEG APP2 `ICC_PROFILE` 段（profile < ~65519 字节，单段足够）。
fn build_jpeg_icc_segment(icc: &[u8]) -> Vec<u8> {
    // payload = "ICC_PROFILE\0" + <seq=1> + <total=1> + icc
    let mut payload = Vec::with_capacity(12 + icc.len());
    payload.extend_from_slice(b"ICC_PROFILE\0");
    payload.push(1); // sequence number (1-based)
    payload.push(1); // total number of chunks
    payload.extend_from_slice(icc);
    let len = (payload.len() + 2) as u16; // 长度含本字段 2 字节
    let mut seg = Vec::with_capacity(4 + payload.len());
    seg.push(0xFF);
    seg.push(0xE2);
    seg.extend_from_slice(&len.to_be_bytes());
    seg.extend_from_slice(&payload);
    seg
}

// ──────────────────────────────────────────────
// 测试
// ──────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// 用 [`srgb_icc_profile`] 自产自销：解析自己写的 profile 应识别为 sRGB → 不转换。
    #[test]
    fn own_srgb_profile_is_recognized_as_identity() {
        let icc = srgb_icc_profile();
        assert!(
            IccTransform::from_icc(&icc).is_none(),
            "自产 sRGB profile 必须被识别为 sRGB（返回 None = 逐位不变）"
        );
    }

    #[test]
    fn srgb_profile_header_is_wellformed() {
        let icc = srgb_icc_profile();
        assert_eq!(
            be_u32(&icc, 0).unwrap() as usize,
            icc.len(),
            "header 里的 size 必须等于实际字节数"
        );
        assert_eq!(&icc[36..40], b"acsp", "缺少 acsp 签名");
        assert_eq!(&icc[16..20], b"RGB ");
        assert_eq!(&icc[20..24], b"XYZ ");
        assert!(
            icc.len() < 800,
            "profile 应保持小巧，实际 {} 字节",
            icc.len()
        );
        for sig in [
            b"desc", b"wtpt", b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC", b"cprt",
        ] {
            assert!(find_tag(&icc, sig).is_some(), "tag {:?} 找不到", sig);
        }
        assert_eq!(
            profile_description(&icc).as_deref(),
            Some("sRGB IEC61966-2.1")
        );
    }

    #[test]
    fn parametric_srgb_matches_reference_transfer_fn() {
        let trc = Trc::srgb();
        for i in 0..=255 {
            let x = i as f32 / 255.0;
            let want = if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            };
            assert!(
                (trc.eval(x) - want).abs() < 1e-5,
                "x={x} got={} want={want}",
                trc.eval(x)
            );
        }
    }

    #[test]
    fn bradford_roundtrip_is_identity() {
        let a = adaptation_matrix(D50, D65);
        let b = adaptation_matrix(D65, D50);
        let m = mat_mul(&a, &b);
        for i in 0..3 {
            for j in 0..3 {
                let want = if i == j { 1.0 } else { 0.0 };
                assert!(
                    (m[i][j] - want).abs() < 1e-4,
                    "D50→D65→D50 应回到单位阵，m[{i}][{j}]={}",
                    m[i][j]
                );
            }
        }
    }

    #[test]
    fn bradford_maps_white_to_white() {
        let a = adaptation_matrix(D50, D65);
        let w = mat_apply(&a, D50);
        for i in 0..3 {
            assert!(
                (w[i] - D65[i]).abs() < 1e-3,
                "D50 白点应映射到 D65 白点，第 {i} 项 {} vs {}",
                w[i],
                D65[i]
            );
        }
    }

    /// 构造一个 Display P3 profile（matrix/TRC），验证转换数值。
    fn p3_icc() -> Vec<u8> {
        build_matrix_trc_icc(
            [0.515_121_46, 0.241_195_68, -0.001_052_86],
            [0.291_976_93, 0.692_245_48, 0.041_885_38],
            [0.157_104_49, 0.066_574_10, 0.784_072_88],
            "Display P3",
        )
    }

    fn adobe_rgb_icc() -> Vec<u8> {
        build_icc_with_trc(
            [0.609_741_21, 0.311_111_45, 0.019_470_21],
            [0.205_276_49, 0.625_671_39, 0.060_867_31],
            [0.149_185_18, 0.063_217_16, 0.744_567_87],
            "Adobe RGB (1998)",
            gamma_curv_tag(563.0 / 256.0),
        )
    }

    fn build_matrix_trc_icc(r: [f32; 3], g: [f32; 3], b: [f32; 3], name: &str) -> Vec<u8> {
        build_icc_with_trc(r, g, b, name, para_srgb_tag())
    }

    fn gamma_curv_tag(gamma: f32) -> Vec<u8> {
        let mut d = Vec::with_capacity(14);
        d.extend_from_slice(b"curv");
        d.extend_from_slice(&[0u8; 4]);
        d.extend_from_slice(&1u32.to_be_bytes());
        d.extend_from_slice(&((gamma * 256.0).round() as u16).to_be_bytes());
        d
    }

    fn build_icc_with_trc(
        r: [f32; 3],
        g: [f32; 3],
        b: [f32; 3],
        name: &str,
        trc: Vec<u8>,
    ) -> Vec<u8> {
        let mut tags: Vec<(&[u8; 4], Vec<u8>)> = Vec::new();
        tags.push((b"desc", text_desc_tag(name)));
        // 故意写 D65（模仿 Apple/Adobe 真实 profile 的不合规写法），
        // 验证我们靠三原色求和推导白点、而不是照搬 wtpt。
        tags.push((b"wtpt", xyz_tag(D65)));
        tags.push((b"rXYZ", xyz_tag(r)));
        tags.push((b"gXYZ", xyz_tag(g)));
        tags.push((b"bXYZ", xyz_tag(b)));
        tags.push((b"rTRC", trc.clone()));
        tags.push((b"gTRC", trc.clone()));
        tags.push((b"bTRC", trc));

        let count = tags.len();
        let table_size = 4 + count * 12;
        let mut body = Vec::new();
        let mut entries: Vec<(&[u8; 4], u32, u32)> = Vec::new();
        let mut seen: Vec<(Vec<u8>, u32)> = Vec::new();
        for (sig, data) in &tags {
            if let Some((_, off)) = seen.iter().find(|(d, _)| d == data) {
                entries.push((sig, *off, data.len() as u32));
                continue;
            }
            let off = (128 + table_size + body.len()) as u32;
            entries.push((sig, off, data.len() as u32));
            seen.push((data.clone(), off));
            body.extend_from_slice(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
        }
        let total = 128 + table_size + body.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&(total as u32).to_be_bytes());
        out.extend_from_slice(b"none");
        out.extend_from_slice(&0x0230_0000u32.to_be_bytes());
        out.extend_from_slice(b"mntr");
        out.extend_from_slice(b"RGB ");
        out.extend_from_slice(b"XYZ ");
        out.extend_from_slice(&[0u8; 12]);
        out.extend_from_slice(b"acsp");
        out.extend_from_slice(&[0u8; 4]);
        out.extend_from_slice(&[0u8; 4]);
        out.extend_from_slice(&[0u8; 4]);
        out.extend_from_slice(&[0u8; 4]);
        out.extend_from_slice(&[0u8; 8]);
        out.extend_from_slice(&0u32.to_be_bytes());
        for v in D50 {
            out.extend_from_slice(&to_s15f16(v).to_be_bytes());
        }
        out.extend_from_slice(&[0u8; 4]);
        out.extend_from_slice(&[0u8; 16]);
        out.extend_from_slice(&[0u8; 28]);
        out.extend_from_slice(&(count as u32).to_be_bytes());
        for (sig, off, size) in &entries {
            out.extend_from_slice(*sig);
            out.extend_from_slice(&off.to_be_bytes());
            out.extend_from_slice(&size.to_be_bytes());
        }
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn p3_to_srgb_matches_colorsync() {
        let icc = p3_icc();
        let t = IccTransform::from_icc(&icc).expect("P3 必须被识别为需要转换");
        assert_eq!(t.source_name, "Display P3");

        let cases = [
            ([234u8, 51, 35], [255u8, 0, 0]),
            ([117, 251, 76], [0, 255, 0]),
            ([0, 0, 245], [0, 0, 255]),
            ([128, 128, 128], [128, 128, 128]),
        ];
        for (input, want) in cases {
            let got = t.apply_pixel(input[0], input[1], input[2]);
            for c in 0..3 {
                let diff = got[c] as i32 - want[c] as i32;
                assert!(
                    diff.abs() <= 4,
                    "P3{input:?} → 得到 {got:?}，期望约 {want:?}（通道 {c} 偏差 {diff}）"
                );
            }
        }
    }

    #[test]
    fn p3_grays_stay_neutral() {
        let t = IccTransform::from_icc(&p3_icc()).unwrap();
        for v in [0u8, 32, 64, 96, 128, 160, 192, 224, 255] {
            let got = t.apply_pixel(v, v, v);
            assert!(
                (got[0] as i32 - v as i32).abs() <= 1 && got[0] == got[1] && got[1] == got[2],
                "灰 {v} 转换后应仍是同值中性灰，实际 {got:?}"
            );
        }
    }

    #[test]
    fn garbage_icc_is_ignored_not_panic() {
        assert!(IccTransform::from_icc(&[]).is_none());
        assert!(IccTransform::from_icc(&[0u8; 64]).is_none());
        assert!(IccTransform::from_icc(&[0xFFu8; 512]).is_none());
        let mut bad = srgb_icc_profile();
        bad[128..132].copy_from_slice(&9999u32.to_be_bytes());
        assert!(IccTransform::from_icc(&bad).is_none());
        let icc = srgb_icc_profile();
        for cut in [1usize, 50, 130, 140, 200] {
            let _ = IccTransform::from_icc(&icc[..cut.min(icc.len())]);
        }
    }

    #[test]
    fn trc_table_interpolates() {
        let t = Trc::Table(vec![0.0, 0.5, 1.0]);
        assert!((t.eval(0.0) - 0.0).abs() < 1e-6);
        assert!((t.eval(0.5) - 0.5).abs() < 1e-6);
        assert!((t.eval(1.0) - 1.0).abs() < 1e-6);
        assert!((t.eval(0.25) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn apply_rgb8_buffer_matches_per_pixel() {
        let t = IccTransform::from_icc(&p3_icc()).unwrap();
        let mut buf = vec![234u8, 51, 35, 117, 251, 76, 10, 20, 30];
        let expect: Vec<u8> = buf
            .chunks(3)
            .flat_map(|p| t.apply_pixel(p[0], p[1], p[2]))
            .collect();
        t.apply_rgb8(&mut buf);
        assert_eq!(buf, expect);
    }

    #[test]
    fn adobe_rgb_to_srgb_matches_colorsync() {
        let t = IccTransform::from_icc(&adobe_rgb_icc()).expect("Adobe RGB 必须被识别为需要转换");
        assert_eq!(t.source_name, "Adobe RGB (1998)");
        let cases = [
            ([219u8, 0, 0], [255u8, 0, 0]),
            ([144, 255, 60], [0, 255, 0]),
            ([0, 0, 250], [0, 0, 255]),
            ([127, 127, 127], [128, 128, 128]),
        ];
        for (input, want) in cases {
            let got = t.apply_pixel(input[0], input[1], input[2]);
            for c in 0..3 {
                let diff = got[c] as i32 - want[c] as i32;
                assert!(
                    diff.abs() <= 4,
                    "AdobeRGB{input:?} → 得到 {got:?}，期望约 {want:?}（通道 {c} 偏差 {diff}）"
                );
            }
        }
    }

    #[test]
    fn wtpt_field_is_ignored_in_favor_of_primaries_sum() {
        let icc = p3_icc();
        let w = parse_xyz(find_tag(&icc, b"wtpt").unwrap()).unwrap();
        assert!(
            (w[2] - D65[2]).abs() < 1e-3,
            "fixture 应故意把 wtpt 写成 D65，实际 {w:?}"
        );
        let t = IccTransform::from_icc(&icc).unwrap();
        assert_eq!(t.apply_pixel(255, 255, 255), [255, 255, 255]);
    }

    #[test]
    fn real_system_profiles_parse_correctly() {
        let root = std::path::Path::new("/System/Library/ColorSync/Profiles");
        if !root.exists() {
            return; // 非 macOS，跳过
        }
        let srgb = root.join("sRGB Profile.icc");
        if let Ok(bytes) = std::fs::read(&srgb) {
            assert!(
                IccTransform::from_icc(&bytes).is_none(),
                "系统 sRGB profile 应被识别为 sRGB（逐位不变），却要求转换"
            );
        }
        let p3 = root.join("Display P3.icc");
        if let Ok(bytes) = std::fs::read(&p3) {
            let t = IccTransform::from_icc(&bytes).expect("系统 Display P3 应需要转换");
            let got = t.apply_pixel(234, 51, 35);
            assert!(
                (got[0] as i32 - 255).abs() <= 4 && got[1] <= 6 && got[2] <= 6,
                "系统 P3 profile 下纯红应转回约 (255,0,0)，实际 {got:?}"
            );
            assert_eq!(
                t.apply_pixel(255, 255, 255),
                [255, 255, 255],
                "白点必须守恒"
            );
            let gray = t.apply_pixel(128, 128, 128);
            assert!(
                gray[0] == gray[1] && gray[1] == gray[2],
                "中性灰不能转出色偏，实际 {gray:?}"
            );
        }
        let argb = root.join("AdobeRGB1998.icc");
        if let Ok(bytes) = std::fs::read(&argb) {
            let t = IccTransform::from_icc(&bytes).expect("系统 Adobe RGB 应需要转换");
            let got = t.apply_pixel(219, 0, 0);
            assert!(
                (got[0] as i32 - 255).abs() <= 4 && got[1] <= 6 && got[2] <= 6,
                "系统 AdobeRGB profile 下纯红应转回约 (255,0,0)，实际 {got:?}"
            );
            assert_eq!(
                t.apply_pixel(255, 255, 255),
                [255, 255, 255],
                "白点必须守恒"
            );
        }
    }

    #[test]
    fn apply_rgba8_preserves_alpha() {
        let t = IccTransform::from_icc(&p3_icc()).unwrap();
        let mut buf = vec![234u8, 51, 35, 77, 117, 251, 76, 200];
        t.apply_rgba8(&mut buf);
        assert_eq!(buf[3], 77, "alpha 必须原样保留");
        assert_eq!(buf[7], 200, "alpha 必须原样保留");
    }

    #[test]
    fn embed_jpeg_icc_replaces_existing_and_keeps_rest() {
        // 构造一个最小 JPEG：SOI + APP1(EXIF 占位) + SOS + 数据 + EOI
        let mut jpeg = vec![0xFF, 0xD8]; // SOI
                                         // APP1: FF E1 0006 4141 4141 (len=6 -> 4 bytes data "AAAA")
        jpeg.extend_from_slice(&[0xFF, 0xE1, 0x00, 0x06, 0x41, 0x41, 0x41, 0x41]);
        // 已有的 APP2 ICC_PROFILE 段（应被移除）
        let mut old_icc = vec![0xFF, 0xE2, 0x00, 0x10]; // len=16
        old_icc.extend_from_slice(b"ICC_PROFILE\0");
        old_icc.extend_from_slice(&[1, 1]);
        old_icc.extend_from_slice(&[0u8; 8]);
        jpeg.extend_from_slice(&old_icc);
        // SOS
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x01, 0x02]);
        jpeg.extend_from_slice(&[0xAB, 0xCD]);
        jpeg.extend_from_slice(&[0xFF, 0xD9]); // EOI

        let srgb = srgb_icc_profile();
        let out = embed_jpeg_srgb_profile(&jpeg, &srgb);

        // 1) 仍以 SOI 开头
        assert_eq!(&out[0..2], &[0xFF, 0xD8]);
        // 2) 旧的 ICC 段必须被移除：不应再出现「FF E2 + 旧长度 + ICC_PROFILE 签名」
        assert!(
            !out.windows(14).any(|w| w[0] == 0xFF
                && w[1] == 0xE2
                && w[2..4] == old_icc[2..4]
                && &w[4..16] == b"ICC_PROFILE\0"),
            "旧的 ICC 段必须被替换掉"
        );
        // 3) 新的 sRGB ICC 段应存在，且恰好一个（旧的已移除、新的已插入）
        assert_eq!(
            out.windows(12).filter(|w| *w == b"ICC_PROFILE\0").count(),
            1,
            "应恰好存在一个 sRGB ICC 段（旧的已替换）"
        );
        // 4) APP1 EXIF 仍保留（"AAAA" 数据段在）
        assert!(
            out.windows(4).any(|w| w == &[0x41, 0x41, 0x41, 0x41]),
            "EXIF 必须保留"
        );
        // 5) SOS 后的压缩数据保留
        assert!(
            out.windows(2).any(|w| w == &[0xAB, 0xCD]),
            "压缩数据必须保留"
        );
        // 6) 仍能解析出 sRGB profile
        assert!(IccTransform::from_icc(&srgb).is_none());
    }
}
