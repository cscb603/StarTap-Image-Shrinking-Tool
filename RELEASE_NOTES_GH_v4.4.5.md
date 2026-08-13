## v4.4.5 新增：ICC→sRGB 广色域色彩管理

### 色彩管理（核心新增）

- **自动识别源图色彩空间**：Display P3 / Adobe RGB 等广色域照片，在用于社交分享 / 网页前自动忠实转换为 sRGB，避免色彩过饱和、偏移。
- **算法**：Bradford 白点自适应 + 源主原色求和推导白点（与「初色」colorspace 引擎同源）；sRGB 源图逐字节不变（恒等，零质量损失）。
- **输出嵌入手写 sRGB ICC 配置文件**：确保浏览器 / 微信 / 小红书按 sRGB 解读，色彩准确。
- **策略**：`ColorSpace::{KeepOriginal, ConvertToSRGB}`；社交平台预设强制 sRGB。
- **修复两处历史 ICC 嵌入 bug**：PNG / WebP 源转 JPEG 现在也会正确嵌入 sRGB 色标；非 JPEG 的广色域源在「保留原色域」模式下能真正保留原 ICC。

### 三接口通用（未丢失任何功能）

- **GUI**：色彩自动转标准 sRGB（P3 / Adobe RGB 广色域自动校正），「高清存档」模式内可勾选「保留原色域」。
- **CLI**：`--color-space keep|s-rgb`。
- **AI / JSON**：`--json-in` 的 `color_space` 字段（`keep` / `srgb`），与 CLI 同序应用。
- 三者统一走 `AppConfig → process_normal`，行为完全一致。

### 性能优化（商业级稳定优化）

- `compute_adaptive_cas_strength` 原连调三次 `to_rgba8()`，合并为**单次解码单次遍历**，省约 2/3 解码开销。
- 新增进程级 `srgb_icc_profile_cached()`（`OnceLock` 缓存手写 sRGB profile），避免每张图重建色标。

### 质量与验证

- **28 项单元测试全过**：含 P3→sRGB / Adobe RGB→sRGB 与 ColorSync 对齐、自带 sRGB ICC 被识别为恒等、灰度保持中性、`wtpt` 字段被主原色求和覆盖等。
- **端到端真机验证**：Display P3 原色正确转 sRGB（红 254,0,0 / 绿 4,255,0 / 蓝 0,0,254）并嵌入 sRGB ICC；keep 模式逐位保留原 P3 ICC，零回归。

### 下载

- 🍎 **Mac 版（蓝奏云，主分发）**：https://wwbfk.lanzoub.com/ikDVd423gn3c
- 🪟 **Win 版（蓝奏云，主分发）**：https://wwbfk.lanzoub.com/iZ0Nd423go7c
- 本页 Release 资产（备用）：`StarTap-ImageCompressor_Mac_v4.4.5.zip`（macOS 二进制）+ `StarTap-ImageCompressor_Win_v4.4.5.zip`（Windows 二进制）。
- 源码即本仓库 `v4.4.5` tag。

### 说明

- v4.4.4 及更早版本不含色彩管理；建议升级到 v4.4.5 以获得准确的广色域色彩还原。
- 国内分发以蓝奏云为主，本页 Release 为备用通道。
