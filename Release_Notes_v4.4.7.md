# 星TAP 图片高速压缩 — Release Notes v4.4.7

**发布日期**：2026-08-21
**类型**：功能增强（感知优先画质档 GUI 化）+ 健壮性兜底（含 4.4.6 内部版全部内容）

> 说明：v4.4.6 是内部防御版（仅含老电脑打不开界面的兜底 + 兼容 bat），未对外发布；v4.4.7 在其之上叠加感知压缩 GUI 化，作为本次对外发布版。

---

## 头号新功能：感知优先（小而美）画质档正式进 GUI

**背景**：感知压缩内核（MssimTuned 感知量化表 + 显著性锐化 + 智能降噪）其实在 v4.2.0-exp 就写好了，此前只接在 CLI / AI-JSON 通路；GUI 也早已在「画质」下拉里埋了「小而美」选项，只是注释过期、用户不易发现。

**v4.4.7 做了什么**：

1. **标签显式化**：社交分享 / 自定义模式的「画质」下拉，原「小而美」改为 **「小而美 · 感知优先」**，并在自定义面板补一句说明——"同体积更耐看、同画质更小"。
2. **过期注释修正**：
   - `perceptual.rs` 文件头"GUI 恒为 None" → 改为"GUI 经 `quality_mode=="perceptual"` 由 `start_processing` 注入 `PerceptualOptions`"。
   - `lib.rs` `ProcessConfig.perceptual` 注释同步更新。
3. **行为不变、零回归**：感知管线与 CLI 共用同一套引擎（`process_normal` 消费 `config.perceptual`），GUI 选中即注入 `PerceptualOptions { denoise 25, Auto 焦点, Csf 量化表, quality_ceil 100 }`，与 CLI `--quality-mode perceptual` 完全等价。

**用户价值（回答"又小又清晰"的疑问）**：
- 固定画质档下，文件大小由图片内容决定（简单图 400KB、复杂图 900KB，画质相同）。
- 感知优先档换**感知量化重分配码率**——同等体积观感更清晰、同等画质体积更小，且命令行 `--json` 可输出 `ssim_vs_source` 量化佐证（通常 >0.98 即肉眼无损）。

---

## 继承并定版：老电脑 / 集显打不开界面的兜底（原 4.4.6）

**根因澄清**：少数老显卡（Intel HD 3000 集显、NVIDIA Quadro 1000M 等约 2011 年显卡）在 Win10 上走微软基础显示驱动，仅提供 OpenGL 1.1；而 egui 界面需要 OpenGL 3.0+。真正死因是**机器根本没有能用的现代 OpenGL**，不是"请求错了 GL API"。因此修复方向是"可诊断 + 能绕过"。

### 1. 启动失败弹窗 + 诊断日志（Windows）

- `main` 顶层挂 `std::panic::set_hook`，把 **panic** 也兜进《启动失败日志.txt》。
- 装只写文件的 `log` logger，捕获 eframe 内部 `log::warn!`——把**第一次真实死因 + 最终 ES 报错两条 error chain 都落盘**。
- GUI 启动失败时：`report_error()` 写盘 + Windows 弹 **MessageBoxW 人话提示**。
- 日志落在 **exe 同目录**《启动失败日志.txt》，尊重 `RUST_LOG=debug`。

### 2. 新增「拖图片到我-压缩.bat」——零界面也能压

- 走 CLI 路径，**完全不依赖 OpenGL**，老电脑立即可用。
- UTF-8 + BOM + `chcp 65001`，内容：把拖上来的文件 / 文件夹传给 exe 的 `--output-dir "%~dp0压缩结果"`。
- 功能与界面版完全一致，输出进同目录「压缩结果」文件夹。

### 3. 设计约束

- 不引入 GUI / GL / 大模型依赖，纯 std + `log`；MessageBoxW 走 raw extern，仅 `#[cfg(windows)]` 编译，Mac 构建不受影响。
- 不碰渲染逻辑，不引入 ANGLE / wgpu（HD3000 只有 DX10.1，wgpu DX12 后端跑不了，纯膨胀）。

---

## 界面健壮性：移除 emoji 字符

部分 Windows 系统对 emoji 变体选择器（如 `⚙️` / `ℹ️` 中的 `U+FE0F`）无字形 fallback，会显示为小方框。v4.4.7 将 GUI 文案中的所有 emoji 替换为跨平台稳的文本 / 基础符号（`★` / `✓` / `↓` / `▶` / `×` 等），确保 Mac / Windows 双端显示一致。

---

## 资产

- `图片高速压缩_Win_v4.4.7.zip`（含 .exe + 拖图片到我-压缩.bat + 四份说明文档）
- `图片高速压缩_Mac_v4.4.7.zip`（含 .app + 四份说明文档）
- `图片高速压缩_源码_v4.4.7.zip`（纯净源码）

下载：蓝奏云（国内推荐）｜ 🍎 Mac：https://wwbfk.lanzoub.com/ipFko43sfrmf ｜ 🪟 Win：https://wwbfk.lanzoub.com/iBByf43sfqhe ｜ GitHub Release（备用）v4.4.7

---

## 后续（未在本版）

- **P1 Mesa llvmpipe 兼容包**：若 `RUST_LOG=debug` 实测确认系统确实只有 GL 1.1，则单独分发软渲染包（约 40MB，不污染主包）。
- **P2 软渲染重试 + 静态 CRT**：`hardware_acceleration=Off` 重试 + `--gl-software` 自研 flag + `+crt-static` 加固。
