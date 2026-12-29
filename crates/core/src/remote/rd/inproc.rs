//! FXQE 内置 RustDesk 协议引擎（进程内，不启动外部 GUI）。
//!
//! 远控界面、视频帧通道（Message.video_frame.vp8s）、键鼠注入（MouseEvent/KeyEvent）、
//! 剪贴板（Message.clipboard）、6 位短码信令全部跑在 FXQE 自身进程与加密链路上；
//! 外部官方 RustDesk 可执行文件仅作为可选的官方客户端兼容入口，不再是默认路径。

use serde_json::{json, Value};

pub const ENGINE: &str = "fxqe-rd-inproc";
pub const PROTO_VERSION: &str = "rustdesk-1.5.5-subset";
pub const MODE_INTERNAL: &str = "internal";
pub const MODE_EXTERNAL: &str = "external";
/// 固定默认远程：FXQE 应用内内置远控（不启动外部 RustDesk 窗口，联机前在应用内操作，联机后整屏）。
pub const MODE_DEFAULT: &str = MODE_INTERNAL;

pub fn normalize_mode(mode: &str) -> &'static str {
    match mode.trim().to_ascii_lowercase().as_str() {
        MODE_EXTERNAL | "official" | "rustdesk" => MODE_EXTERNAL,
        _ => MODE_INTERNAL,
    }
}

pub fn info(mode: &str) -> Value {
    let desktop_capture = cfg!(any(windows, target_os = "linux"));
    let host_capture = desktop_capture || crate::rd::android_bridge::capture_active();
    let host_input = cfg!(any(windows, target_os = "linux", target_os = "macos")) || crate::rd::android_bridge::accessibility_ready();
    let host_capture_ready = if cfg!(target_os = "android") { crate::rd::android_bridge::capture_active() } else { host_capture };
    let host_input_ready = if cfg!(target_os = "android") { crate::rd::android_bridge::accessibility_ready() } else { host_input };
    json!({
        "ok": true,
        "engine": ENGINE,
        "name": "FXQE 内置 RustDesk 协议引擎",
        "version": PROTO_VERSION,
        "gui": "internal",
        "external_gui_required": false,
        "running": true,
        "mode": normalize_mode(mode),
        "platform": std::env::consts::OS,
        "host_capture": host_capture,
        "host_input": host_input,
        "host_capture_ready": host_capture_ready,
        "host_input_ready": host_input_ready,
        "android_capture_active": crate::rd::android_bridge::capture_active(),
        "android_accessibility_ready": crate::rd::android_bridge::accessibility_ready(),
        "android_frame_seq": crate::rd::android_bridge::frame_seq(),
        "capabilities": [
            "internal_gui", "short_code", "e2e_link", "vp8_video", "bmp_fallback",
            "mouse_keyboard", "clipboard_text", "view_control_temp_permissions"
        ],
        "note": "默认远控：GUI 全部在 FXQE 应用内（联机前面板 + 联机后整屏），不启动外部 RustDesk 窗口，关闭一次即可退出。"
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inproc_engine_is_internal_and_running() {
        let v = info("");
        assert_eq!(v["engine"], ENGINE);
        assert_eq!(v["running"], true);
        assert_eq!(v["external_gui_required"], false);
        assert_eq!(v["mode"], MODE_INTERNAL);
        assert_eq!(info("external")["mode"], MODE_EXTERNAL);
        assert_eq!(normalize_mode("builtin"), MODE_INTERNAL);
        assert_eq!(normalize_mode("unknown"), MODE_INTERNAL);
        assert_eq!(normalize_mode("external"), MODE_EXTERNAL);
    }
}
