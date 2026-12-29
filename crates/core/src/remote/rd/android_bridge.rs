//! Android 被控端桥：Java 侧 MediaProjection 抓屏帧、无障碍输入队列、系统剪贴板请求。
//!
//! 设计目标：不依赖额外的 JNI 回调线程；Java 前台服务轮询 `poll_action()` 取命令，
//! Rust 侧把帧放进共享缓冲，抓屏/截图/VP8 编码直接读取最新帧。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::capture::RgbFrame;

struct ScreenFrame {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    stride: u32,
}

struct ClipState {
    next_id: u32,
    wait_id: u32,
    done: bool,
    ok: bool,
    text: String,
}

fn frame_slot() -> &'static Mutex<Option<ScreenFrame>> {
    static SLOT: OnceLock<Mutex<Option<ScreenFrame>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}
fn queue() -> &'static Mutex<VecDeque<String>> {
    static Q: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(VecDeque::new()))
}
fn clip_slot() -> &'static (Mutex<ClipState>, Condvar) {
    static C: OnceLock<(Mutex<ClipState>, Condvar)> = OnceLock::new();
    C.get_or_init(|| (Mutex::new(ClipState { next_id: 1, wait_id: 0, done: false, ok: false, text: String::new() }), Condvar::new()))
}

static CAPTURE_ACTIVE: AtomicBool = AtomicBool::new(false);
static ACCESS_READY: AtomicBool = AtomicBool::new(false);
static FRAME_SEQ: AtomicU32 = AtomicU32::new(0);

/// Java 侧拿到新的 RGBA 帧（像素顺序 R,G,B,A，stride 为字节行跨度）
pub fn set_screen_rgba(rgba: Vec<u8>, width: u32, height: u32, stride: u32) -> Result<(), String> {
    if width == 0 || height == 0 { return Err("空屏幕尺寸".into()); }
    let stride = stride.max(width * 4);
    let need = stride as usize * height as usize;
    if rgba.len() < need { return Err(format!("帧数据不足：{} < {need}", rgba.len())); }
    if need > 64 * 1024 * 1024 { return Err("帧过大".into()); }
    if let Ok(mut g) = frame_slot().lock() {
        *g = Some(ScreenFrame { rgba, width, height, stride });
        FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

/// 把最新 RGBA 帧转成 RgbFrame（总供 capture_screen 使用）
pub fn latest_rgb_frame() -> Result<RgbFrame, String> {
    let g = frame_slot().lock().map_err(|_| "屏幕帧锁异常".to_string())?;
    let Some(f) = g.as_ref() else {
        return Err("Android 被控端尚未授权录屏：请在被控端弹窗点「开启安卓被控」并允许屏幕捕获".into());
    };
    let (w, h, stride) = (f.width, f.height, f.stride);
    let mut rgb = vec![0u8; w as usize * h as usize * 3];
    let r = w as usize * 4;
    for y in 0..h as usize {
        let row = y * stride as usize;
        if row + r > f.rgba.len() { break; }
        let dst = y * w as usize * 3;
        for x in 0..w as usize {
            let si = row + x * 4;
            let di = dst + x * 3;
            rgb[di] = f.rgba[si];
            rgb[di + 1] = f.rgba[si + 1];
            rgb[di + 2] = f.rgba[si + 2];
        }
    }
    Ok(RgbFrame { width: w, height: h, rgb })
}

pub fn set_host_state(capture: bool, accessibility: bool) {
    CAPTURE_ACTIVE.store(capture, Ordering::SeqCst);
    ACCESS_READY.store(accessibility, Ordering::SeqCst);
}

pub fn capture_active() -> bool { CAPTURE_ACTIVE.load(Ordering::SeqCst) }
pub fn accessibility_ready() -> bool { ACCESS_READY.load(Ordering::SeqCst) }
pub fn frame_seq() -> u32 { FRAME_SEQ.load(Ordering::Relaxed) }

/// 给 Java 轮询的下一条命令（JSON 字符串）；输入动作和剪贴板请求共用一条队列
pub fn poll_action() -> Option<String> {
    queue().lock().ok().and_then(|mut q| q.pop_front())
}

/// 入队一次输入动作（原始动作 JSON）；未开启录屏授权时明确报错
pub fn push_input(action: &serde_json::Value) -> Result<(), String> {
    if !capture_active() {
        return Err("Android 被控端未开启：请先在被控端弹窗点「开启安卓被控」允许录屏".into());
    }
    let cmd = serde_json::json!({"type": "input", "action": action});
    queue().lock().map_err(|_| "输入队列锁异常".to_string())?.push_back(cmd.to_string());
    Ok(())
}

fn clip_cmd(cmd: serde_json::Value) -> Result<String, String> {
    if !capture_active() {
        return Err("Android 被控端未开启：请先在被控端弹窗点「开启安卓被控」允许录屏".into());
    }
    let id = {
        let (m, _) = clip_slot();
        let mut s = m.lock().map_err(|_| "剪贴板锁异常".to_string())?;
        let id = s.next_id;
        s.next_id = s.next_id.wrapping_add(1).max(1);
        s.wait_id = id; s.done = false; s.ok = false; s.text.clear();
        id
    };
    let mut cmd = cmd;
    cmd["id"] = serde_json::json!(id);
    queue().lock().map_err(|_| "命令队列锁异常".to_string())?.push_back(cmd.to_string());
    let (m, cv) = clip_slot();
    let mut s = m.lock().map_err(|_| "剪贴板锁异常".to_string())?;
    let deadline = Instant::now() + Duration::from_millis(1500);
    while !(s.done && s.wait_id == id) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() { return Err("Android 剪贴板响应超时（被控端服务未运行或弹窗已关闭）".into()); }
        let (g, _) = cv.wait_timeout(s, left).map_err(|_| "剪贴板等待异常".to_string())?;
        s = g;
    }
    if s.ok { Ok(s.text.clone()) } else { Err(if s.text.is_empty() { "Android 剪贴板操作失败".into() } else { s.text.clone() }) }
}

pub fn clipboard_get() -> Result<String, String> { clip_cmd(serde_json::json!({"type": "clip_get"})) }
pub fn clipboard_set(text: &str) -> Result<(), String> { clip_cmd(serde_json::json!({"type": "clip_set", "text": text})).map(|_| ()) }

/// Java 处理完带 id 的命令后回传结果（text 已由 Java 做 Base64(UTF-8)）
pub fn deliver_result(id: u32, ok: bool, text: String) {
    let (m, cv) = clip_slot();
    if let Ok(mut s) = m.lock() {
        if s.wait_id == id {
            s.done = true; s.ok = ok; s.text = text;
            cv.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    static TEST_LOCK: Mutex<()> = Mutex::new(());
    #[test]
    fn rgba_frame_converts_to_rgb() {
        // 2x1：第一像素红，第二像素蓝；stride 比实际宽多 4 字节填充
        let rgba = vec![255, 0, 0, 255, 0, 0, 255, 255, 9, 9, 9, 9];
        set_screen_rgba(rgba, 2, 1, 12).unwrap();
        let f = latest_rgb_frame().unwrap();
        assert_eq!((f.width, f.height), (2, 1));
        assert_eq!(f.rgb, vec![255, 0, 0, 0, 0, 255]);
    }
    #[test]
    fn clipboard_command_roundtrip_via_queue() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_host_state(true, true);
        // 清空队列残留
        while poll_action().is_some() {}
        let h = std::thread::spawn(|| clipboard_get());
        let mut id = 0;
        for _ in 0..200 {
            if let Some(cmd) = poll_action() {
                let v: serde_json::Value = serde_json::from_str(&cmd).unwrap();
                if v["type"] == "clip_get" { id = v["id"].as_u64().unwrap() as u32; break; }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(id > 0, "应收到 clip_get 命令");
        deliver_result(id, true, "安卓剪贴板😀".into());
        assert_eq!(h.join().unwrap().unwrap(), "安卓剪贴板😀");

        let h2 = std::thread::spawn(|| clipboard_set("写入测试"));
        let mut id2 = 0;
        for _ in 0..200 {
            if let Some(cmd) = poll_action() {
                let v: serde_json::Value = serde_json::from_str(&cmd).unwrap();
                if v["type"] == "clip_set" { assert_eq!(v["text"], "写入测试"); id2 = v["id"].as_u64().unwrap() as u32; break; }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(id2 > 0, "应收到 clip_set 命令");
        deliver_result(id2, true, String::new());
        assert!(h2.join().unwrap().is_ok());
        set_host_state(false, false);
    }

    #[test]
    fn input_and_clipboard_require_capture_active() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_host_state(false, false);
        assert!(push_input(&serde_json::json!({"action":"click"})).is_err());
        assert!(clipboard_get().is_err());
        set_host_state(true, true);
        assert!(capture_active() && accessibility_ready());
        push_input(&serde_json::json!({"action":"key","key":"Enter"})).unwrap();
        let got = poll_action().unwrap();
        assert!(got.contains("\"type\":\"input\""));
        set_host_state(false, false);
    }
}
