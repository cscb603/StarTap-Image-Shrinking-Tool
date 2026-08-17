# 星TAP 图片高速压缩 — Release Notes v4.4.6

**发布日期**：2026-08-16
**类型**：健壮性 / 兼容性修复（防御式兜底），无功能删减、无破坏性变更

---

## ✨ 新增：老电脑 / 集显打不开界面的兜底（P0）

**背景**：少数老显卡（Intel HD 3000 集显、NVIDIA Quadro 1000M 等约 2011 年显卡）在 Win10 上走微软基础显示驱动，仅提供 OpenGL 1.1；而 egui 界面需要 OpenGL 3.0+。旧版本在此类机器上表现为"双击没反应、进程静默退出"——错误被吞掉，用户既看不到原因也无法自救。

**根因澄清**：这不是"请求错了 GL API"。eframe 本来就先请求桌面 OpenGL、ES 只是降级；真正死因是这台机器**根本没有能用的现代 OpenGL**。因此修复方向是"可诊断 + 能绕过"，而非改 GL 请求（改了也救不了缺驱动的机器）。

### 1. 启动失败弹窗 + 诊断日志（Windows）

- `main` 顶层挂 `std::panic::set_hook`，把 **panic** 也兜进《启动失败日志.txt》（有些失败是 panic 而非 Return Err，光接 Err 会漏）。
- 装一个只写文件的 `log` logger，捕获 eframe 内部 `log::warn!`——eframe 0.31.1 会先 warn 桌面 GL 创建失败、再降级 ES 失败，从而把**第一次真实死因 + 最终 ES 报错两条 error chain 都落盘**，而不是只看到那句误导性的 ES 报错。
- GUI 启动失败时：`report_error()` 写盘 + Windows 弹 **MessageBoxW 人话提示**（"常见原因是老显卡 / 驱动缺少现代 OpenGL 支持，请用拖图片到我-压缩.bat"）。
- 日志文件固定落在 **exe 同目录**，文件名《启动失败日志.txt》，老电脑用户一眼能找到；并尊重 `RUST_LOG=debug` 以放宽日志级别辅助深度排查。

### 2. 新增「拖图片到我-压缩.bat」——零界面也能压

- 走 CLI 路径，**完全不依赖 OpenGL**，老电脑立即可用。
- 内容（UTF-8 + BOM + `chcp 65001`，兼容中文 Windows 命令行）：把拖上来的文件 / 文件夹传给 exe 的 `--output-dir "%~dp0压缩结果"`。
- 功能与界面版完全一致（同一套压缩内核），输出进同目录「压缩结果」文件夹。

### 3. 设计约束（交叉编译、手边无老显卡，必须防御式）

- 不引入任何 GUI / GL / 大模型相关依赖，纯 std + `log`。
- MessageBoxW 走 raw extern（不新增 crate），且仅 `#[cfg(windows)]` 编译，Mac 构建不受影响。
- 改动最小、向后兼容：不碰渲染逻辑，不引入 ANGLE / wgpu 等额外大依赖（HD3000 只有 DX10.1，wgpu 的 DX12 后端也跑不了，纯膨胀）。

---

## ✅ 不变（相对 v4.4.5）

- 色彩管理（广色域自动转 sRGB）、三用途 / 三画质 / 平台预设 / 高级面板 / 拖入即处理 / 输出目录去重 / 配置持久化 / EXIF 策略全部保留。
- GUI / CLI / AI-JSON 三套接口全部保留，行为一致。
- 默认启动档仍为「社交分享 + 画质优先」（Q96 + 4:4:4 + CAS）。

---

## 📦 资产

- `图片高速压缩_Win_v4.4.6.zip`（含 .exe + 拖图片到我-压缩.bat + 四份说明文档）
- `图片高速压缩_Mac_v4.4.6.zip`（含 .app + 四份说明文档）
- `图片高速压缩_源码_v4.4.6.zip`（纯净源码）

下载：蓝奏云（国内推荐）Mac · Win ｜ GitHub Release（备用）v4.4.6

---

## 🔜 后续（未在本版，待 RUST_LOG 实测确认）

- **P1 Mesa llvmpipe 兼容包**：若 `RUST_LOG=debug` 实测确认是"系统确实只有 GL 1.1"，则单独分发软渲染包（exe 同目录放 `opengl32.dll` + `libgallium_wgl.dll`，设 `GALLIUM_DRIVER=llvmpipe`），约 40MB，不污染主包。
- **P2 软渲染重试 + 静态 CRT**：`hardware_acceleration=Off` 重试 + `--gl-software` 自研 flag（eframe 没有，需 re-spawn 自己，env 对已加载 dll 无效）+ `+crt-static` 顺手加固。
