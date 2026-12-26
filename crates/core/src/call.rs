//! 语音/视频/看屏/摄像头通话。
//!
//! 媒体流走 FXQE 自己已加密的 link 会话（call_open / call_chunk / call_end 帧），不额外开端口。
//! 采集与播放使用外部 FFmpeg（ffmpeg 采集 → mpegts over stdin → ffplay 全屏播放），
//! 没有 FFmpeg 时给出明确原因，并可在界面改用「内置看屏」（不依赖 FFmpeg）。
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};

/// 一次通话的状态（界面上显示「通话中 00:12 / 挂断」）
#[derive(Clone, Default)]
pub struct CallStatus {
    pub active: bool,
    pub media: String,
    pub role: String, // dial / recv
    pub peer: String,
    pub peer_addr: String,
    pub started: i64,
    pub pid: u32,
    pub last_error: String,
    pub bytes: u64,
    pub frames: u64,
}

fn status_cell() -> &'static Mutex<CallStatus> {
    static CELL: OnceLock<Mutex<CallStatus>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(CallStatus::default()))
}

pub fn set_status(active: bool, media: &str, role: &str, peer: &str, err: &str) {
    let mut g = status_cell().lock().unwrap_or_else(|e| e.into_inner());
    if active {
        g.active = true;
        g.media = media.to_string();
        g.role = role.to_string();
        g.peer = peer.to_string();
        g.started = crate::now();
        g.pid = 0;
        g.bytes = 0;
        g.frames = 0;
        g.last_error.clear();
    } else {
        g.active = false;
        g.pid = 0;
        g.peer_addr.clear();
        if !err.is_empty() { g.last_error = err.to_string(); }
    }
}

/// 接收方记录对端地址（挂断时要回通知）
pub fn set_peer_addr(addr: &str) {
    let mut g = status_cell().lock().unwrap_or_else(|e| e.into_inner());
    g.peer_addr = addr.to_string();
}

pub fn set_pid(pid: u32) {
    let mut g = status_cell().lock().unwrap_or_else(|e| e.into_inner());
    g.pid = pid;
}

fn add_bytes(n: u64) {
    let mut g = status_cell().lock().unwrap_or_else(|e| e.into_inner());
    g.bytes += n;
    g.frames += 1;
}

pub fn status_json() -> serde_json::Value {
    let g = status_cell().lock().unwrap_or_else(|e| e.into_inner());
    serde_json::json!({
        "ok": true, "active": g.active, "media": g.media, "role": g.role, "peer": g.peer,
        "peer_addr": g.peer_addr, "started": g.started, "pid": g.pid,
        "bytes": g.bytes, "frames": g.frames,
        "elapsed": if g.active && g.started > 0 { (crate::now() - g.started).max(0) } else { 0 },
        "last_error": g.last_error,
        "fullscreen": matches!(g.media.as_str(), "video" | "screen" | "camera"),
        "media_label": match g.media.as_str() { "video" => "视频通话", "screen" => "看屏", "camera" => "摄像头", "audio" => "语音通话", _ => "" },
    })
}

/// 检查一条外部命令的首个程序是否可用；找不到时返回中文提示
pub fn check_cmd(cmd: &str) -> Result<(), String> {
    let prog = cmd.split_whitespace().next().unwrap_or("");
    if prog.is_empty() { return Err("命令为空".into()); }
    let ok = if cfg!(windows) {
        Command::new("cmd").args(["/C", "where", prog]).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
    } else {
        Command::new("sh").args(["-c", &format!("command -v {} >/dev/null 2>&1", prog)]).status().map(|s| s.success()).unwrap_or(false)
    };
    if ok { Ok(()) } else {
        let pkg = if prog.contains("ffplay") { "ffplay" } else if prog.contains("ffmpeg") { "ffmpeg" } else { prog };
        Err(format!("未找到 {pkg}（命令：{cmd}）。请安装 FFmpeg（含 ffmpeg 与 ffplay）并加入 PATH，或在「设置 → 外部程序」里填写自己的采集/播放命令；也可以先用不依赖 FFmpeg 的「内置看屏」。"))
    }
}

// ---------------------------------------------------------------------------
// 设备探测（摄像头 / 麦克风），结果缓存，避免每次通话都探测
// ---------------------------------------------------------------------------
fn cached(slot: &'static OnceLock<Option<String>>, probe: impl FnOnce() -> Option<String>) -> Option<String> {
    slot.get_or_init(probe).clone()
}

fn run_out(prog: &str, args: &[&str]) -> String {
    match Command::new(prog).args(args).stdin(Stdio::null()).output() {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).to_string();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            s
        }
        Err(_) => String::new(),
    }
}

/// 摄像头设备名：Windows 从 dshow 设备列表里挑一个视频设备；Linux 用 /dev/video*；macOS 用 0
pub fn camera_device() -> Option<String> {
    static CAM: OnceLock<Option<String>> = OnceLock::new();
    cached(&CAM, || {
        if let Ok(v) = std::env::var("FXQE_CAMERA") {
            if !v.trim().is_empty() { return Some(v.trim().to_string()); }
        }
        if cfg!(windows) {
            let out = run_out("ffmpeg", &["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]);
            let mut best: Option<String> = None;
            for line in out.lines() {
                let Some(idx) = line.find("(video)") else { continue };
                let head = &line[..idx];
                // 形如： [dshow @ ...] "Integrated Camera" (video)
                if let (Some(a), Some(b)) = (head.find('"'), head.rfind('"')) {
                    if b > a + 1 {
                        let name = head[a + 1..b].to_string();
                        let lower = name.to_lowercase();
                        if lower.contains("camera") || lower.contains("webcam") || lower.contains("摄像") || lower.contains("usb") {
                            return Some(name);
                        }
                        if best.is_none() { best = Some(name); }
                    }
                }
            }
            best
        } else if cfg!(target_os = "macos") {
            Some("0".to_string())
        } else {
            for i in 0..4 {
                let p = format!("/dev/video{i}");
                if std::path::Path::new(&p).exists() { return Some(p); }
            }
            None
        }
    })
}

/// 麦克风设备名：Windows dshow 音频设备；Linux pulse/alsa；macOS :0
pub fn mic_device() -> Option<String> {
    static MIC: OnceLock<Option<String>> = OnceLock::new();
    cached(&MIC, || {
        if let Ok(v) = std::env::var("FXQE_MIC") {
            if !v.trim().is_empty() { return Some(v.trim().to_string()); }
        }
        if cfg!(windows) {
            let out = run_out("ffmpeg", &["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]);
            let mut best: Option<String> = None;
            for line in out.lines() {
                let Some(idx) = line.find("(audio)") else { continue };
                let head = &line[..idx];
                if let (Some(a), Some(b)) = (head.find('"'), head.rfind('"')) {
                    if b > a + 1 {
                        let name = head[a + 1..b].to_string();
                        let lower = name.to_lowercase();
                        if lower.contains("micro") || lower.contains("mic") || lower.contains("麦克") {
                            return Some(name);
                        }
                        if best.is_none() { best = Some(name); }
                    }
                }
            }
            best
        } else if cfg!(target_os = "macos") {
            Some("0".to_string())
        } else {
            // 有 PulseAudio/PipeWire 服务就用 pulse，否则退回 ALSA 默认
            let s = Command::new("sh").args(["-c", "command -v pactl >/dev/null 2>&1 && pactl info >/dev/null 2>&1"]).status().map(|x| x.success()).unwrap_or(false);
            Some(if s { "pulse:default".into() } else { "alsa:default".into() })
        }
    })
}

/// 视频编码参数：优先 libx264 超低延迟；没有 libx264 时退回 mpeg2video（更耗 CPU，但一定有）
fn video_codec_args() -> &'static str {
    static X264: OnceLock<bool> = OnceLock::new();
    let has = *X264.get_or_init(|| {
        let out = run_out("ffmpeg", &["-hide_banner", "-encoders"]);
        out.contains("libx264")
    });
    if has {
        "-c:v libx264 -preset ultrafast -tune zerolatency -profile:v baseline -pix_fmt yuv420p -b:v 1200k -maxrate 1500k -bufsize 600k -g 15 -x264-params keyint=15:min-keyint=15:scenecut=0:repeat-headers=1"
    } else {
        "-c:v mpeg2video -q:v 6 -g 15 -bf 0"
    }
}

fn audio_codec_args() -> &'static str {
    "-c:a aac -b:a 64k -ar 44100 -ac 1"
}

/// mpegts 输出参数：低延迟、去掉缓冲
fn mux_args() -> &'static str {
    "-muxdelay 0 -muxpreload 0 -flush_packets 1 -f mpegts -"
}

pub struct CaptureSpec {
    pub cmd: String,
    /// 说明这路流里有什么（用于界面提示）
    pub note: String,
}

/// 生成采集命令。media: audio / video / screen / camera
pub fn capture_spec(media: &str) -> CaptureSpec {
    let cam = camera_device();
    let mic = mic_device();
    let wins = cfg!(windows);
    match media {
        "camera" => {
            if let Some(dev) = &cam {
                let input = if wins {
                    format!("-f dshow -rtbufsize 64M -framerate 30 -video_size 1280x720 -i video=\"{dev}\"")
                } else if cfg!(target_os = "macos") {
                    format!("-f avfoundation -framerate 30 -i \"{dev}:none\"")
                } else {
                    format!("-f v4l2 -framerate 30 -video_size 1280x720 -i {dev}")
                };
                let mic_in = match (&mic, wins) {
                    (Some(m), true) => format!(" -f dshow -i audio=\"{m}\""),
                    (Some(m), false) if m.starts_with("pulse:") => format!(" -f pulse -i {}", m.trim_start_matches("pulse:")),
                    (Some(m), false) if m.starts_with("alsa:") => format!(" -f alsa -i {}", m.trim_start_matches("alsa:")),
                    _ => String::new(),
                };
                let aargs = if mic_in.is_empty() { String::new() } else { format!(" {}", audio_codec_args()) };
                CaptureSpec {
                    cmd: format!("ffmpeg -loglevel error {input}{mic_in} -vf scale=1280:-2 -r 30 {}{aargs} {}{}", video_codec_args(), if mic_in.is_empty() { "-an " } else { "" }, mux_args()),
                    note: format!("摄像头 {dev}{}", if mic_in.is_empty() { "" } else { " + 麦克风" }),
                }
            } else {
                // 没有摄像头：退回桌面采集，别让用户只看到失败
                CaptureSpec { cmd: screen_cmd(), note: "未发现摄像头，已改用桌面画面".into() }
            }
        }
        "video" => {
            // 视频通话：优先摄像头 + 麦克风；没有摄像头就退到桌面
            if cam.is_some() {
                let mut s = capture_spec("camera");
                s.note = format!("视频通话（{}）", s.note);
                s
            } else {
                CaptureSpec { cmd: screen_cmd(), note: "未发现摄像头，视频通话已改用桌面 + 麦克风".into() }
            }
        }
        "screen" => CaptureSpec { cmd: screen_cmd(), note: "桌面画面".into() },
        _ => {
            // 语音：只用麦克风
            let input = match (&mic, wins) {
                (Some(m), true) => format!("-f dshow -i audio=\"{m}\""),
                (Some(m), false) if m.starts_with("pulse:") => format!("-f pulse -i {}", m.trim_start_matches("pulse:")),
                (Some(m), false) if m.starts_with("alsa:") => format!("-f alsa -i {}", m.trim_start_matches("alsa:")),
                (_, true) => "-f dshow -i audio=\"virtual-audio-capturer\"".to_string(),
                _ => "-f pulse -i default".to_string(),
            };
            CaptureSpec {
                cmd: format!("ffmpeg -loglevel error {input} {} {}{}", audio_codec_args(), "-vn ", mux_args()),
                note: match &mic {
                    Some(m) => format!("麦克风 {m}"),
                    None => "默认麦克风".into(),
                },
            }
        }
    }
}

fn screen_cmd() -> String {
    if cfg!(windows) {
        format!("ffmpeg -loglevel error -f gdigrab -framerate 20 -i desktop -vf scale=1280:-2 -r 20 {} {}{}", video_codec_args(), "-an ", mux_args())
    } else if cfg!(target_os = "macos") {
        format!("ffmpeg -loglevel error -f avfoundation -framerate 20 -i 1:none -vf scale=1280:-2 -r 20 {} {}{}", video_codec_args(), "-an ", mux_args())
    } else {
        format!("ffmpeg -loglevel error -f x11grab -framerate 20 -video_size 1280x720 -i ${{DISPLAY:-:0}}+0,0 -vf scale=1280:-2 -r 20 {} {}{}", video_codec_args(), "-an ", mux_args())
    }
}

/// 兼容旧接口：只取命令
pub fn default_capture(media: &str) -> String {
    capture_spec(media).cmd
}

/// 对方（接收方）用来播放的命令。
/// 关键点：stdin 是管道不能做 seek，必须显式指定 `-f mpegts`，并关掉探测缓存，否则会一直黑屏。
pub fn default_player(media: &str) -> String {
    if let Ok(c) = std::env::var("FXQE_CALL_PLAYER") {
        if !c.trim().is_empty() { return c; }
    }
    if matches!(media, "video" | "screen" | "camera") {
        "ffplay -loglevel error -fs -left 0 -top 0 -autoexit -window_title FXQE -fflags nobuffer -flags low_delay -probesize 32 -analyzeduration 0 -f mpegts -i -".to_string()
    } else {
        // 音频：不弹视频窗；若本机没有声卡（如无音频设备的容器），ffplay 会立刻报错退出，界面会显示真实原因
        "ffplay -loglevel error -nodisp -volume 100 -autoexit -fflags nobuffer -probesize 32 -analyzeduration 0 -f mpegts -i -".to_string()
    }
}

pub struct Proc {
    pub child: Child,
    pub err: Option<std::sync::mpsc::Receiver<String>>,
}

/// 起外部命令；stderr 用线程收着，出错时能告诉用户真实原因
pub fn spawn_proc(cmd: &str, pipe_stdin: bool, pipe_stdout: bool) -> Option<Proc> {
    let mut c = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", cmd]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", cmd]);
        c
    };
    if pipe_stdin { c.stdin(Stdio::piped()); } else { c.stdin(Stdio::null()); }
    if pipe_stdout { c.stdout(Stdio::piped()); } else { c.stdout(Stdio::null()); }
    c.stderr(Stdio::piped());
    let mut child = c.spawn().ok()?;
    let err = child.stderr.take().map(|mut e| {
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            loop {
                match e.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        if buf.len() < 4096 { buf.extend_from_slice(&tmp[..n]); }
                    }
                    Err(_) => break,
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&buf).trim().to_string());
        });
        rx
    });
    Some(Proc { child, err })
}

/// 兼容旧接口
pub fn spawn_shell(cmd: &str, pipe_stdin: bool, pipe_stdout: bool) -> Option<Child> {
    spawn_proc(cmd, pipe_stdin, pipe_stdout).map(|p| p.child)
}

pub fn kill_tree(pid: u32) {
    if pid == 0 { return; }
    if cfg!(windows) {
        let _ = Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    } else {
        let _ = Command::new("sh").args(["-c", &format!("pkill -TERM -P {pid} 2>/dev/null; kill -TERM {pid} 2>/dev/null")]).status();
    }
}

/// 挂断：杀掉本机采集/播放进程；接收方还要通知对端停止
pub fn hangup(id: &crate::identity::Identity) -> Result<String, String> {
    let (pid, role, addr, active) = {
        let g = status_cell().lock().unwrap_or_else(|e| e.into_inner());
        (g.pid, g.role.clone(), g.peer_addr.clone(), g.active)
    };
    if !active && pid == 0 { return Ok("当前没有通话".into()); }
    kill_tree(pid);
    set_status(false, "", &role, "", "");
    if role == "recv" && !addr.is_empty() {
        if let Ok(mut sess) = crate::link::dial(&addr, id) {
            let _ = sess.send_value(&crate::proto::frame("call_end", serde_json::json!({"by": "peer"})));
            let _ = sess.recv_value(2);
        }
    }
    Ok("已挂断".into())
}

/// 发起通话（同步阻塞，调用方放在独立线程里）：
/// 加密 link 会话承载外部采集程序的输出；支持 audio / video / screen / camera。
pub fn run_call(
    to: &str,
    id: &crate::identity::Identity,
    media: &str,
    input_cmd: Option<&str>,
) -> Result<String, String> {
    let spec = match input_cmd {
        Some(c) if !c.trim().is_empty() => CaptureSpec { cmd: c.trim().to_string(), note: "自定义采集命令".into() },
        _ => capture_spec(media),
    };
    let input = spec.cmd.clone();
    check_cmd(&input)?;
    set_status(false, media, "dial", to, "");
    let mut sess = crate::link::dial(to, id).map_err(|e| { let m = format!("连接对方失败：{e}"); set_status(false, media, "dial", to, &m); m })?;
    set_peer_addr(to);
    let _ = sess.send_value(&crate::proto::frame("call_open", serde_json::json!({"media": media, "note": spec.note})));
    match sess.recv_value(30) {
        Ok(r) if r.get("p").and_then(|p| p.get("ok")).and_then(|x| x.as_bool()).unwrap_or(false) => {}
        Ok(r) => {
            let err = r.get("p").and_then(|p| p.get("error")).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let m = if err.is_empty() { format!("对方拒绝/无法接听：{}", r.get("p").cloned().unwrap_or_default()) } else { format!("对方无法接听：{err}") };
            set_status(false, media, "dial", to, &m);
            return Err(m);
        }
        Err(e) => { let m = format!("对方没有应答（{e}）"); set_status(false, media, "dial", to, &m); return Err(m); }
    }
    let Some(mut proc) = spawn_proc(&input, false, true) else {
        let m = format!("采集程序启动失败：{input}");
        set_status(false, media, "dial", to, &m);
        return Err(m);
    };
    let pid = proc.child.id();
    set_pid(pid);
    set_status(true, media, "dial", to, "");
    set_pid(pid);

    // 采集线程 → 通道：首包 8 秒超时，超时就把采集程序的报错原样带出来
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    if let Some(mut out) = proc.child.stdout.take() {
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 4000];
            loop {
                match out.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() { break; }
                    }
                    Err(_) => break,
                }
            }
        });
    }
    let mut first = true;
    loop {
        let wait = if first { std::time::Duration::from_secs(8) } else { std::time::Duration::from_secs(20) };
        match rx.recv_timeout(wait) {
            Ok(data) => {
                first = false;
                if sess.send_value(&crate::proto::frame("call_chunk", serde_json::json!({"d": hex::encode(&data)}))).is_err() { break; }
                add_bytes(data.len() as u64);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) if first => {
                // 采集程序一启动就退出（没设备/参数错/被占用）：把真实报错带回去
                let why = proc.err.as_ref().and_then(|r| r.recv_timeout(std::time::Duration::from_millis(1500)).ok()).unwrap_or_default();
                let _ = proc.child.wait();
                let m = if why.is_empty() {
                    "采集程序立即退出且没有任何输出：请检查麦克风/摄像头是否可用，或在「设置 → 外部程序」里改写采集命令".to_string()
                } else {
                    format!("采集失败：{}", why.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" / "))
                };
                let _ = sess.send_value(&crate::proto::frame("call_end", serde_json::json!({"by": "error", "error": m})));
                let _ = sess.recv_value(2);
                set_status(false, media, "dial", to, &m);
                return Err(m);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if first {
                    let why = proc.err.as_ref().and_then(|r| r.recv_timeout(std::time::Duration::from_millis(600)).ok()).unwrap_or_default();
                    let _ = proc.child.kill();
                    let m = if why.is_empty() {
                        "采集没有产生任何数据：请检查摄像头/麦克风是否被其它程序占用，或在「设置 → 外部程序」里改写采集命令".to_string()
                    } else {
                        format!("采集失败：{why}")
                    };
                    let _ = sess.send_value(&crate::proto::frame("call_end", serde_json::json!({"by": "error", "error": m})));
                    let _ = sess.recv_value(2);
                    set_status(false, media, "dial", to, &m);
                    return Err(m);
                }
                // 通话中长时间没数据：认为采集端已结束
                break;
            }
            Err(_) => break,
        }
    }
    let _ = sess.send_value(&crate::proto::frame("call_end", serde_json::json!({})));
    let _ = sess.recv_value(3);
    kill_tree(proc.child.id());
    let _ = proc.child.wait();
    set_status(false, media, "dial", to, "");
    Ok(format!("通话结束（{media}）"))
}

/// 用系统默认外部程序打开本地文件（桌面端：xdg-open / open / start）
pub fn open_external(path: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    let r = std::process::Command::new("cmd").args(["/C", "start", "", &path.to_string_lossy()]).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(path).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}
