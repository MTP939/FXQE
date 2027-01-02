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

// ---------------------------------------------------------------------------
// FFmpeg 工具定位与一键安装（不要求用户手动装/配 PATH）
// 查找顺序：环境变量 FXQE_FFMPEG_DIR → 程序同目录 ffmpeg/ → 数据目录 ffmpeg/ → 系统 PATH
// ---------------------------------------------------------------------------
fn ff_dirs() -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    if let Ok(d) = std::env::var("FXQE_FFMPEG_DIR") { if !d.trim().is_empty() { v.push(std::path::PathBuf::from(d)); } }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() { v.push(dir.join("ffmpeg")); v.push(dir.join("ffmpeg").join("bin")); }
    }
    if let Ok(h) = std::env::var("FXQE_HOME") { if !h.trim().is_empty() { v.push(std::path::PathBuf::from(h).join("ffmpeg")); } }
    if let Ok(up) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        if !up.trim().is_empty() { v.push(std::path::PathBuf::from(up).join(".fxqe").join("ffmpeg")); }
    }
    v
}

/// 找到内置/已下载的 ffmpeg 或 ffplay 绝对路径
pub fn tool_exe(name: &str) -> Option<std::path::PathBuf> {
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    for d in ff_dirs() {
        let p = d.join(&file);
        if p.is_file() { return Some(p); }
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let c = e.path().join(&file);
                if c.is_file() { return Some(c); }
            }
        }
    }
    None
}

fn on_path(name: &str) -> bool {
    if cfg!(windows) {
        Command::new("cmd").args(["/C", "where", name]).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
    } else {
        Command::new("sh").args(["-c", &format!("command -v {} >/dev/null 2>&1", name)]).status().map(|s| s.success()).unwrap_or(false)
    }
}

/// 命令首词是 ffmpeg/ffplay 时，优先替换成找到的绝对路径（引号包裹以兼容空格）
pub fn resolve_cmd(cmd: &str) -> String {
    let t = cmd.trim_start();
    for name in ["ffmpeg", "ffplay"] {
        if let Some(rest) = t.strip_prefix(name) {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                if let Some(p) = tool_exe(name) {
                    let ps = p.to_string_lossy().to_string();
                    let quoted = if cfg!(windows) { format!("\"{ps}\"") } else { format!("'{}'", ps.replace('\'', "'\\''")) };
                    return format!("{quoted}{rest}");
                }
            }
        }
    }
    cmd.to_string()
}

/// 工具状态（给 /api/call/ffmpeg 与界面显示）
pub fn tools_json() -> serde_json::Value {
    let f = tool_exe("ffmpeg"); let p = tool_exe("ffplay");
    let f_ok = f.is_some() || on_path("ffmpeg");
    let p_ok = p.is_some() || on_path("ffplay");
    serde_json::json!({
        "ffmpeg": f_ok, "ffplay": p_ok,
        "bundled": f.is_some() && p.is_some(),
        "ffmpeg_path": f.map(|x| x.to_string_lossy().to_string()).unwrap_or_default(),
        "ffplay_path": p.map(|x| x.to_string_lossy().to_string()).unwrap_or_default(),
        "platform": if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" },
    })
}

fn install_cell() -> &'static Mutex<(bool, String)> {
    static CELL: OnceLock<Mutex<(bool, String)>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new((false, String::new())))
}
pub fn install_state_json() -> serde_json::Value {
    let g = install_cell().lock().unwrap_or_else(|e| e.into_inner());
    serde_json::json!({"running": g.0, "message": g.1})
}
fn set_install(running: bool, msg: impl Into<String>) {
    let mut g = install_cell().lock().unwrap_or_else(|e| e.into_inner());
    g.0 = running; g.1 = msg.into();
}

/// 一键下载并安装 FFmpeg 到 <home>/ffmpeg（后台线程；下载源 BtbN/FFmpeg-Builds 官方 GitHub Release）
pub fn start_ffmpeg_install(home: &std::path::Path) -> Result<(), String> {
    {
        let g = install_cell().lock().unwrap_or_else(|e| e.into_inner());
        if g.0 { return Err("FFmpeg 正在安装中，请稍候".into()); }
    }
    let dir = home.join("ffmpeg");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败：{e}"))?;
    set_install(true, "准备下载 FFmpeg（约 80~160MB，取决于平台）…");
    let dir2 = dir.clone();
    std::thread::Builder::new().name("fxqe-ffmpeg-install".into()).spawn(move || {
        let r = install_ffmpeg_blocking(&dir2);
        match r {
            Ok(m) => set_install(false, format!("安装完成：{m}")),
            Err(e) => set_install(false, format!("安装失败：{e}")),
        }
    }).map_err(|e| format!("启动安装线程失败：{e}"))?;
    Ok(())
}

fn install_ffmpeg_blocking(dir: &std::path::Path) -> Result<String, String> {
    // 固定 n8.1 分支构建文件名，并下载同一 release 的 checksums.sha256 做完整性校验
    let (name, file) = if cfg!(windows) {
        ("ffmpeg-n8.1-latest-win64-gpl.zip", "ffmpeg-dl.zip")
    } else if cfg!(target_os = "macos") {
        return Err("macOS 请用 Homebrew 安装：brew install ffmpeg".into());
    } else if cfg!(target_arch = "aarch64") {
        ("ffmpeg-n8.1-latest-linuxarm64-gpl.tar.xz", "ffmpeg-dl.tar.xz")
    } else {
        ("ffmpeg-n8.1-latest-linux64-gpl.tar.xz", "ffmpeg-dl.tar.xz")
    };
    let base = "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest";
    let url = format!("{base}/{name}");
    let dl = dir.join(file);
    set_install(true, "正在下载 FFmpeg（自动回退国内镜像）…");
    // 直连 + 国内镜像自动回退；系统没有 curl 时用 wget/PowerShell/certutil 兜底
    let src = crate::appupdate::download_any(&url, &dl).map_err(|e| format!("下载失败（{e}）"))?;
    let _ = src;
    // 获取官方 checksums.sha256 并核对文件名对应 SHA-256；取不到/不匹配则拒绝安装
    let sums_path = dir.join("checksums.sha256");
    if crate::appupdate::download_any(&format!("{base}/checksums.sha256"), &sums_path).is_err() {
        let _ = std::fs::remove_file(&dl);
        return Err("下载 FFmpeg 校验清单失败，已中止安装".into());
    }
    let sums = std::fs::read_to_string(&sums_path).map_err(|e| format!("读取校验清单失败：{e}"))?;
    let expect = sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let sha = it.next()?;
        let fname = it.next()?.trim_start_matches('*');
        if fname == name { Some(sha.to_string()) } else { None }
    }).ok_or_else(|| "校验清单里没有对应 FFmpeg 文件，已中止安装".to_string())?;
    let got = crate::crypto::sha256_file(&dl).ok_or("计算 FFmpeg 文件 SHA-256 失败")?;
    if !got.eq_ignore_ascii_case(&expect) {
        let _ = std::fs::remove_file(&dl);
        return Err(format!("FFmpeg 下载 SHA-256 校验失败：期望 {expect}，实际 {got}"));
    }
    set_install(true, "下载完成，正在解压…");
    let ext = if cfg!(windows) { "zip" } else { "tar.xz" };
    let _ = ext;
    // Windows：先用内置纯 Rust 解包（Windows PE / 精简系统没有 tar 也能装），失败再退回系统 tar
    if cfg!(windows) {
        if crate::appupdate::unzip_all(&dl, dir).is_ok() {
            let _ = std::fs::remove_file(&dl);
            return finish_ffmpeg_install(dir);
        }
    }
    let st2 = if cfg!(windows) {
        Command::new("tar").args(["-xf", &dl.to_string_lossy(), "-C", &dir.to_string_lossy()]).status()
    } else {
        Command::new("tar").args(["-xJf", &dl.to_string_lossy(), "-C", &dir.to_string_lossy()]).status()
    }.map_err(|e| format!("无法运行 tar：{e}"))?;
    if !st2.success() { return Err("解压失败".into()); }
    let _ = std::fs::remove_file(&dl);
    finish_ffmpeg_install(dir)
}

/// 解压完成后：在目录里找 ffmpeg/ffplay，复制到根下，返回给用户看的结果
fn finish_ffmpeg_install(dir: &std::path::Path) -> Result<String, String> {
    let want = ["ffmpeg", "ffplay"];
    let mut found = 0;
    fn walk(dir: &std::path::Path, depth: usize, want: &[&str], out: &mut Vec<(String, std::path::PathBuf)>) {
        if depth > 4 { return; }
        let Ok(rd) = std::fs::read_dir(dir) else { return; };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { walk(&p, depth + 1, want, out); continue; }
            let fname = p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            for w in want {
                let base = if cfg!(windows) { format!("{w}.exe") } else { w.to_string() };
                if fname == base && p != dir.join(&base) { out.push((base.clone(), p.clone())); }
            }
        }
    }
    let mut hits = Vec::new();
    walk(dir, 0, &want, &mut hits);
    for (base, src) in hits {
        let dst = dir.join(&base);
        if std::fs::copy(&src, &dst).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755));
            }
            found += 1;
        }
    }
    if tool_exe("ffmpeg").is_none() || tool_exe("ffplay").is_none() {
        return Err(format!("解压后没有找到 ffmpeg/ffplay（已找到 {found} 个）"));
    }
    Ok(format!("已安装到 {}", dir.display()))
}

/// 检查一条外部命令的首个程序是否可用；找不到时返回中文提示
pub fn check_cmd(cmd: &str) -> Result<(), String> {
    let prog = cmd.trim_start().split_whitespace().next().unwrap_or("");
    if prog.is_empty() { return Err("命令为空".into()); }
    if (prog == "ffmpeg" || prog == "ffplay") && tool_exe(prog).is_some() { return Ok(()); }
    let ok = if cfg!(windows) {
        Command::new("cmd").args(["/C", "where", prog]).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
    } else {
        Command::new("sh").args(["-c", &format!("command -v {} >/dev/null 2>&1", prog)]).status().map(|s| s.success()).unwrap_or(false)
    };
    if ok { Ok(()) } else {
        let pkg = if prog.contains("ffplay") { "ffplay" } else if prog.contains("ffmpeg") { "ffmpeg" } else { prog };
        Err(format!("未找到 {pkg}（命令：{cmd}）。可在「设置 → 一键安装 FFmpeg」里自动下载安装；也可以先用不依赖 FFmpeg 的「内置看屏」。"))
    }
}

// ---------------------------------------------------------------------------
// 设备探测（摄像头 / 麦克风），结果缓存，避免每次通话都探测
// ---------------------------------------------------------------------------
fn cached(slot: &'static OnceLock<Option<String>>, probe: impl FnOnce() -> Option<String>) -> Option<String> {
    slot.get_or_init(probe).clone()
}

fn run_out(prog: &str, args: &[&str]) -> String {
    let resolved = tool_exe(prog).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| prog.to_string());
    match Command::new(&resolved).args(args).stdin(Stdio::null()).output() {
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
    let resolved = resolve_cmd(cmd);
    let cmd = resolved.as_str();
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
