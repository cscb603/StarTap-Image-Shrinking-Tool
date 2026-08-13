# Rust 环境稳妥升级计划 v2（贴合本机实测，稳字当头）

> 针对你贴的「彻底稳妥升级全流程」做了逐条实测校正。核心改动：**一次只动一个变量、先备份、高风险项（eframe/egui 大版本、rust-lld）拆出去或缓一缓**。全程可一键回滚。

## 0. 现状快照（2026-08-13 实测，非猜测）
| 项目 | 实测值 |
|------|--------|
| rustc / cargo | 1.96.0 |
| rustup | 1.28.2（可升 1.29.0）|
| 已装工具链 | stable-msvc(默认) + stable-gnu + nightly-msvc（**共 3 条**）|
| 已装 targets | msvc + gnu |
| 最新稳定版 | **1.97.1**（2026-07-14）|
| 最新 nightly | 1.99.0-nightly |
| sccache | ✅ 已装 `C:\Users\Administrator\.cargo\bin\sccache.exe` |
| cargo-cache / outdated / bloat / watch | ❌ 均未装 |
| 全局 `.cargo/config.toml` | ❌ 无（release profile 内联在 Cargo.toml）|
| rust-lld | ✅ 在 `rustlib/x86_64-pc-windows-msvc/bin/`（`linker="rust-lld"` 可用，但非必须）|
| H: 盘可用 | 276G（充足）|
| release profile | `lto=true, codegen-units=1, strip, panic=abort` → 全量构建 24 分钟 |

## 1. 你原计划的 3 处偏差（按实测纠正）
1. **`cargo cache` 没装** → 第一步 `cargo cache --autoclean` 直接报错。要么先 `cargo install cargo-cache`，要么（推荐）跳过它：`cargo clean` 已经够，全局缓存清空还会逼你在不稳的网络下重下全部依赖源码。
2. **别删 `rust-src`** → 它已装且无害，删了省不了多少空间还徒增变量。你机器上真正的冗余是**多余工具链**（stable-gnu + nightly-msvc），这才是该清的。
3. **`lto=true` 时 sccache 完全失效** → sccache 只缓存 per-crate 对象，fat LTO 是全程序链接期优化、缓存不进去。所以「**thin LTO + sccache**」才是黄金组合——你方向踩对了，但没点破这个因果关系（这也是 24 分钟的真正破法）。

## 2. 核心原则
- **一次只动一个变量**：每个阶段结束跑 `cargo build --release --features "gui,cli"` + `cargo test --lib --features "gui,cli"`（28 项）验证后再进下一阶段。
- **先备份**：`_work_444_src` 不是 git 仓库，用文件复制做快照。
- **不碰**：eframe/egui 0.31→0.36（高风险大版本，单列阶段 6，本阶段不做）；image / mozjpeg-rs / img-parts 已是最新，无需动。

## 3. 分阶段计划

### 阶段 0：备份（5 分钟，必做）
```bat
cd /d H:\py代码3\_work_444_src
copy Cargo.lock Cargo.lock.bak_20260813
copy Cargo.toml Cargo.toml.bak_20260813
```

### 阶段 1：rustup 本体 + 稳定版编译器（低风险）
```bash
rustup self update                  # 1.28.2 → 1.29.0
rustup update stable                # 1.96.0 → 1.97.1（msvc+gnu 一起升）
rustup default stable
rustc --version                     # 验证 1.97.1
cargo test --lib --features "gui,cli"
```
回滚：`rustup default 1.96.0`（旧链先别急着卸，见阶段 2）。

### 阶段 2：清理多余工具链（可选，省空间 + 减歧义）
先确认 nightly/gnu 是否真在用（本项目 Windows 走 MSVC，通常都不需要）：
```bash
rustup toolchain list
# 确认无需 nightly 特性后：
rustup toolchain uninstall nightly-x86_64-pc-windows-msvc
# 确认无需 GNU 交叉编译后：
rustup toolchain uninstall stable-x86_64-pc-windows-gnu
# 留一条 1.96.0 做回滚保险（若已被 update 顶掉则重装）：
rustup toolchain install 1.96.0
rustup show                         # 确认只剩 stable-msvc + 1.96.0 回滚链
```
> ⚠️ 若你后面还要用 nightly 特性或 GNU 交叉编译，就跳过对应卸载，别为了"干净"删掉还在用的东西。

### 阶段 3：依赖补丁升级（零风险，可一次性）
```bash
cargo update                        # 只升补丁/小版本，不动大版本（caret 约束）
cargo test --lib --features "gui,cli"
```
预期：fast_image_resize 6.0→6.1.0、rayon 1.11→1.12.0、clap/serde/anyhow 补丁。**不动** eframe/egui/image/mozjpeg-rs/img-parts。

### 阶段 4：构建提速配置（可选但有性价比，本机主菜）
新建 `H:\py代码3\_work_444_src\.cargo\config.toml`：
```toml
[build]
rustc-wrapper = "sccache"     # sccache 已装，直接复用

[profile.release]
lto = "thin"                  # 关键：fat LTO → thin LTO，解锁 sccache 缓存
codegen-units = 1
opt-level = 3
strip = true
panic = "abort"
```
- 同时把 Cargo.toml 里 `lto = true` 改为 `lto = "thin"`（或仅靠 config.toml 覆盖，二选一即可）。
- **为什么**：thin LTO 让 sccache 能缓存 per-crate 对象，二次构建从 24 分钟降到几分钟；性能/体积只损约 1–2%。
- **最终发包才切回 fat LTO**：临时 `cargo build --release --config 'profile.release.lto="fat"'`，或加一个 `[profile.final]`（`inherits="release"` + `lto=true`）。
- **暂不加 `linker="rust-lld"`**：它虽在 rustlib/bin 可用，但本机瓶颈是 codegen 不是链接，收益小、还引入 PDB/调试兼容性变量。等 thin LTO 稳定后再试，失败注释一行即回滚。
- 验证：计时对比「首建」和「二次构建」，二次应显著变快；再跑 `cargo test --lib`。

### 阶段 5：装配套工具（可选）
```bash
cargo install cargo-bloat cargo-watch cargo-outdated
```
- cargo-bloat：查 15MB exe 体积构成；cargo-outdated：列大/小版本升级清单；cargo-watch：GUI 迭代热重载。
- **cargo-cache 可不装**（理由见 §1-1）。

### 阶段 6（单独排期，本阶段不做）：eframe/egui 0.31 → 0.36
- 高风险：跨 5 个 minor、API 有破坏性变更、GUI 是主产品。
- 正确做法：**独立任务**，逐版本读 egui CHANGELOG（0.32→0.36），每升一个 minor 改 `gui.rs` 并手测一次。
- 建议：0.31 目前稳定够用、无必须新特性 → **缓一缓，别和底层升级混在一起**。

## 4. 回滚矩阵（一条命令退回）
| 出错点 | 回滚 |
|--------|------|
| 工具链 | `rustup default 1.96.0` |
| 依赖 | `copy Cargo.lock.bak_20260813 Cargo.lock` + `copy Cargo.toml.bak_20260813 Cargo.toml` + `cargo update` |
| 提速配置 | 删 `.cargo\config.toml`，或把 `lto` 改回 `"fat"` |
| sccache | 注释 `rustc-wrapper = "sccache"` 一行 |

## 5. 完成校验清单
- [ ] rustc / cargo 均为 1.97.1
- [ ] `cargo build --release --features "gui,cli"` 成功
- [ ] `cargo test --lib --features "gui,cli"` 28 项全过
- [ ] `python e2e_color_test.py` 全过
- [ ] 二次构建耗时显著下降（thin LTO + sccache 生效）
- [ ] GUI 手测：拖图压缩、色彩管理下拉、CLI / AI 模式均正常

## 6. 一句总结
**先升 rustup+编译器（低风险）→ 清多余工具链 → `cargo update` 补丁 → thin LTO + sccache 提速 → 配套工具。eframe/egui 大版本和 rust-lld 缓一缓。** 全程一次一动、每步回归、备份在案。
