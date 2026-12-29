//! RustDesk 编码帧通道：内置抓屏 → ffmpeg(libvpx VP8) 编码 → 解析 IVF 帧 →
//! 装入 RustDesk `Message.video_frame.vp8s`（EncodedVideoFrames / EncodedVideoFrame）protobuf。
//! 主控端轮询取帧后用浏览器 WebCodecs `VideoDecoder` 解码到 canvas（Chrome/Edge 支持），
//! 不支持时界面自动退回 BMP 连看。

use super::capture::{capture_screen, RgbFrame};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct EncFrame {
    pub data: Vec<u8>,
    pub key: bool,
    pub pts: i64,
}

struct FrameEncoder {
    child: Child,
    stdin: Option<ChildStdin>,
    width: u32,
    height: u32,
}

impl FrameEncoder {
    fn spawn(width: u32, height: u32, queue: Arc<Mutex<VecDeque<EncFrame>>>) -> Result<Self, String> {
        // ffmpeg 查找顺序：FXQE_FFMPEG 指定路径 → 程序同目录（Windows 放 ffmpeg.exe 即可）→ PATH
        let ffmpeg = std::env::var("FXQE_FFMPEG").ok().filter(|s| !s.trim().is_empty())
            .or_else(|| {
                std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" })))
                    .filter(|p| p.is_file()).map(|p| p.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| "ffmpeg".to_string());
        let mut child = Command::new(&ffmpeg)
            .args([
                "-loglevel", "error", "-hide_banner",
                "-f", "rawvideo", "-pix_fmt", "rgb24",
                "-s", &format!("{width}x{height}"), "-r", "10", "-i", "-",
                "-c:v", "libvpx", "-b:v", "1800k", "-deadline", "realtime", "-cpu-used", "8",
                "-g", "12", "-f", "ivf", "pipe:1",
            ])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("编码帧通道需要 ffmpeg（含 libvpx）：{e}"))?;
        let stdin = child.stdin.take();
        let mut stdout = child.stdout.take().ok_or_else(|| "ffmpeg 没有 stdout".to_string())?;
        std::thread::Builder::new().name("fxqe-vp8-read".into()).stack_size(1024 * 1024).spawn(move || {
            let mut hdr = [0u8; 32];
            if stdout.read_exact(&mut hdr).is_err() { return; }
            loop {
                let mut fh = [0u8; 12];
                if stdout.read_exact(&mut fh).is_err() { break; }
                let sz = u32::from_le_bytes([fh[0], fh[1], fh[2], fh[3]]) as usize;
                if sz == 0 || sz > 16 * 1024 * 1024 { break; }
                let mut data = vec![0u8; sz];
                if stdout.read_exact(&mut data).is_err() { break; }
                let pts = i64::from_le_bytes([fh[4], fh[5], fh[6], fh[7], fh[8], fh[9], fh[10], fh[11]]);
                // VP8：帧首字节最低位 0 表示关键帧
                let key = data.first().map(|b| (b & 1) == 0).unwrap_or(false);
                if let Ok(mut q) = queue.lock() {
                    q.push_back(EncFrame { data, key, pts });
                    while q.len() > 24 { q.pop_front(); }
                }
            }
        }).ok();
        Ok(Self { child, stdin, width, height })
    }
    fn write(&mut self, rgb: &[u8]) -> std::io::Result<()> {
        if let Some(si) = self.stdin.as_mut() { si.write_all(rgb)?; si.flush()?; }
        Ok(())
    }
}
impl Drop for FrameEncoder {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Live {
    queue: Arc<Mutex<VecDeque<EncFrame>>>,
    stop: Arc<AtomicBool>,
    sent_key: AtomicBool,
    width: u32,
    height: u32,
}

static STREAMS: OnceLock<Mutex<HashMap<String, Arc<Live>>>> = OnceLock::new();
fn streams() -> &'static Mutex<HashMap<String, Arc<Live>>> { STREAMS.get_or_init(|| Mutex::new(HashMap::new())) }

fn even(n: u32) -> u32 { (n.max(2)) & !1 }

fn start(session: &str, max_side: u32) -> Result<Arc<Live>, String> {
    // 先同步抓一帧确定固定编码尺寸（长边不超过 max_side，偶数尺寸）
    let f0 = capture_screen()?;
    let f0 = fit_side(&f0, max_side);
    let width = even(f0.width);
    let height = even(f0.height);
    let queue = Arc::new(Mutex::new(VecDeque::new()));
    let enc = FrameEncoder::spawn(width, height, queue.clone())?;
    let enc = Arc::new(Mutex::new(enc));
    let stop = Arc::new(AtomicBool::new(false));
    let live = Arc::new(Live { queue: queue.clone(), stop: stop.clone(), sent_key: AtomicBool::new(false), width, height });
    let enc2 = enc.clone();
    std::thread::Builder::new().name("fxqe-vp8-cap".into()).stack_size(4 * 1024 * 1024).spawn(move || {
        let mut first = Some(f0);
        while !stop.load(Ordering::Relaxed) {
            let t0 = Instant::now();
            let frame = match first.take() {
                Some(f) => f,
                None => match capture_screen() { Ok(f) => fit_side(&f, max_side), Err(_) => { std::thread::sleep(Duration::from_millis(200)); continue; } },
            };
            let frame = frame.scale_to(width, height);
            if let Ok(mut e) = enc2.lock() {
                if e.write(&frame.rgb).is_err() { break; }
            }
            let elapsed = t0.elapsed();
            if elapsed < Duration::from_millis(120) { std::thread::sleep(Duration::from_millis(120) - elapsed); }
        }
        if let Ok(mut e) = enc2.lock() { e.stdin.take(); let _ = e.child.kill(); let _ = e.child.wait(); }
    }).map_err(|e| format!("启动抓屏线程失败：{e}"))?;
    Ok(live)
}

fn fit_side(f: &RgbFrame, max_side: u32) -> RgbFrame {
    let f = f.fit_max(max_side);
    RgbFrame { width: even(f.width), height: even(f.height), rgb: f.rgb }
}

/// 取某远控会话的编码帧：首次调用启动连续抓屏+VP8 编码线程；之后每次取走队列里累积的帧。
pub fn take_frames(session: &str, max_side: u32) -> Result<(u32, u32, Vec<EncFrame>), String> {
    let max_side = max_side.clamp(320, 1280);
    let (live, is_new) = {
        let mut m = streams().lock().map_err(|_| "编码流表锁失败".to_string())?;
        if let Some(l) = m.get(session) { (l.clone(), false) } else {
            let l = start(session, max_side)?;
            m.insert(session.to_string(), l.clone());
            (l, true)
        }
    };
    // 首次多等一会：Windows 版 ffmpeg 冷启动约 2~3 秒，避免主控端首轮拿到空帧
    let deadline = Instant::now() + Duration::from_millis(if is_new { 3000 } else { 700 });
    loop {
        let mut q = live.queue.lock().map_err(|_| "编码队列锁失败".to_string())?;
        if !q.is_empty() {
            let primed = live.sent_key.load(Ordering::Relaxed);
            if primed {
                // 已给过关键帧：后续 delta 帧直接连续取走
                let mut out = Vec::new();
                while let Some(f) = q.pop_front() { out.push(f); if out.len() >= 12 { break; } }
                if !out.is_empty() { return Ok((live.width, live.height, out)); }
            } else if let Some(pos) = q.iter().position(|f| f.key) {
                // WebCodecs 首次必须从关键帧开始：丢弃之前残留的 delta 帧
                for _ in 0..pos { q.pop_front(); }
                let mut out = Vec::new();
                while let Some(f) = q.pop_front() { out.push(f); if out.len() >= 12 { break; } }
                if out.first().map(|f| f.key).unwrap_or(false) {
                    live.sent_key.store(true, Ordering::Relaxed);
                    return Ok((live.width, live.height, out));
                }
            }
        }
        drop(q);
        if Instant::now() >= deadline { return Ok((live.width, live.height, Vec::new())); }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 停止某会话的连续抓屏线程（断开远控时调用）
pub fn stop(session: &str) {
    if let Some(m) = STREAMS.get() {
        if let Ok(mut m) = m.lock() {
            if let Some(l) = m.remove(session) { l.stop.store(true, Ordering::Relaxed); }
        }
    }
}

/// 主控端重新开始看流时要求重新等待关键帧（不清空采集进程）
pub fn request_key(session: &str) {
    if let Some(m) = STREAMS.get() {
        if let Ok(m) = m.lock() {
            if let Some(l) = m.get(session) { l.sent_key.store(false, Ordering::Relaxed); }
        }
    }
}
