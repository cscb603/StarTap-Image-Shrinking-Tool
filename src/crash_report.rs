//! 启动崩溃兜底：把"双击没反应"变成"可诊断"。
//!
//! 背景：release 是 `windows_subsystem = "windows"`，GUI 启动失败时
//! `main` 返回的 `Err` 无处可去 = 进程干净退出、双击没反应。
//! 本模块在 `main` 最早期 `install()`：
//!   1. 挂 `std::panic::set_hook`，把 **panic** 也写进《启动失败日志.txt》
//!      （有些失败是 panic 不是 Return Err，光接 Err 会漏）。
//!   2. 装一个只写文件的 `log` logger，捕获 eframe 内部 `log::warn!`。
//!      eframe 0.31.1 `glow_integration.rs:1019` 会先 `warn!` 桌面 GL 创建失败，
//!      再降级 ES 失败 —— 这样就能把"第一次真实死因"和最终 ES 报错都落盘，
//!      而不是只看到那句误导性的 ES 报错。
//!   3. `run_gui` 返回 `Err` 时，`report_error()` 写盘 + Windows 弹 MessageBoxW 人话提示。
//!
//! 设计约束（交叉编译、手边无老显卡，必须防御式）：
//!   - 不引入任何 GUI/GL 相关依赖，纯 std + `log`。
//!   - MessageBoxW 走 raw extern（不新增 crate），且仅 `#[cfg(windows)]` 编译。
//!   - 日志文件永远落在 exe 同目录，老电脑用户一眼能找到。

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static CRASH_FILE: OnceLock<Mutex<Option<File>>> = OnceLock::new();

struct CrashLogger;

impl log::Log for CrashLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        // 抓 warn/error/info —— eframe 第一次 GL 失败是 log::warn!
        // RUST_LOG=debug 时放宽到 trace，尊重用户的诊断请求。
        metadata.level() <= current_max_level()
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        if let Some(guard) = CRASH_FILE.get() {
            if let Ok(mut g) = guard.lock() {
                if let Some(f) = g.as_mut() {
                    let _ = writeln!(
                        f,
                        "[{}] {}: {}",
                        record.level(),
                        record.target(),
                        record.args()
                    );
                    let _ = f.flush();
                }
            }
        }
    }

    fn flush(&self) {}
}

static CRASH_LOGGER: CrashLogger = CrashLogger;

fn current_max_level() -> log::LevelFilter {
    // 默认 Warn（足够抓到 eframe 第一次 GL 失败）；若用户设了 RUST_LOG 则尊重之。
    match std::env::var("RUST_LOG")
        .ok()
        .as_deref()
        .map(|v| v.trim().to_ascii_lowercase())
    {
        Some(s) if s.contains("trace") => log::LevelFilter::Trace,
        Some(s) if s.contains("debug") => log::LevelFilter::Debug,
        Some(s) if s.contains("info") => log::LevelFilter::Info,
        Some(s) if s.contains("warn") => log::LevelFilter::Warn,
        Some(s) if s.contains("error") => log::LevelFilter::Error,
        _ => log::LevelFilter::Warn,
    }
}

fn crash_log_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("启动失败日志.txt");
        }
    }
    PathBuf::from("启动失败日志.txt")
}

fn append_line(line: &str) {
    if let Some(guard) = CRASH_FILE.get() {
        if let Ok(mut g) = guard.lock() {
            if let Some(f) = g.as_mut() {
                let _ = writeln!(f, "{}", line);
                let _ = f.flush();
            }
        }
    }
}

fn timestamp_now() -> String {
    // 不依赖 chrono：用 SystemTime 算一个可读字符串
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // 简单格式：UTC 秒数也够诊断用了；更友好可后续加 chrono
    format!("epoch={}", secs)
}

/// 在 `main` 最早期调用：开日志文件 + 装 panic hook + 装写文件的 log logger。
pub fn install() {
    let path = crash_log_path();
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok();
    let _ = CRASH_FILE.set(Mutex::new(file));

    append_line(&format!(
        "=== 启动于 {} | exe={:?} ===",
        timestamp_now(),
        std::env::current_exe().ok()
    ));

    // panic hook：连 panic 也落盘（有些失败是 panic 不是 Return Err）
    std::panic::set_hook(Box::new(|info| {
        let payload = match info.payload().downcast_ref::<&str>() {
            Some(s) => (*s).to_string(),
            None => match info.payload().downcast_ref::<String>() {
                Some(s) => s.clone(),
                None => "<unknown panic payload>".to_string(),
            },
        };
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let msg = format!("PANIC at {}: {}", loc, payload);
        append_line(&msg);
        #[cfg(windows)]
        show_message_box(
            "程序崩溃",
            &format!(
                "程序遇到未预期错误并已停止。\n\n{}\n\n详细原因已保存到同目录《启动失败日志.txt》",
                payload
            ),
        );
    }));

    // 装只写文件的 logger（捕获 eframe 内部 warn/error，含第一次 GL 失败）
    let _ = log::set_logger(&CRASH_LOGGER);
    log::set_max_level(current_max_level());
}

/// GUI 启动失败时调用：写最终错误 + Windows 弹人话提示（非 Windows 仅写盘）。
pub fn report_error(err: &dyn std::fmt::Display) {
    let msg = format!("启动失败（GUI error）: {}", err);
    append_line(&msg);

    #[cfg(windows)]
    show_message_box(
        "图片高速压缩 启动失败",
        "无法打开图形界面。\n\n常见原因：老电脑的显卡 / 驱动缺少现代 OpenGL 支持（如 Intel HD 3000 集显在 Win10 上只有基础显示驱动）。\n\n解决办法：用同目录里的「拖图片到我-压缩.bat」，把图片 / 文件夹拖上去即可走无界面压缩，功能完全一样。\n\n详细原因已保存到：《启动失败日志.txt》",
    );
}

#[cfg(windows)]
fn show_message_box(title: &str, text: &str) {
    use std::os::windows::ffi::OsStrExt;
    let to_wide = |s: &str| -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0u16))
            .collect()
    };
    let title_w = to_wide(title);
    let text_w = to_wide(text);
    unsafe {
        extern "system" {
            fn MessageBoxW(
                hWnd: *mut std::ffi::c_void,
                lpText: *const u16,
                lpCaption: *const u16,
                uType: u32,
            ) -> i32;
        }
        // MB_OK = 0, MB_ICONERROR = 0x10
        let _ = MessageBoxW(
            std::ptr::null_mut(),
            text_w.as_ptr(),
            title_w.as_ptr(),
            0x10,
        );
    }
}
