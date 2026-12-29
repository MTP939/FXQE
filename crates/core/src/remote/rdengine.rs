//! RustDesk 引擎切换（第一阶段）：把远控执行层换成 RustDesk 1.5.5 官方开源内核。
//!
//! FXQE 负责账号/好友/聊天/权限与界面；远控固定使用随包内置的官方 RustDesk 引擎：
//! - Windows：便携包内置 `rustdesk/rustdesk.exe`（官方 1.5.5 单文件），打开时自动全屏
//! - Linux：下载官方 `rustdesk-1.5.5-x86_64.AppImage`（无 FUSE 时自动用 extract-and-run）
//! - Android：唤起已安装的官方 RustDesk APK（`com.carriez.flutter_hbb`）
//! 备用入口仍保留 FXQE 内置 RustDesk 协议引擎（/api/rc/inproc）。

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

pub const RD_VERSION: &str = "1.5.5";
pub const ANDROID_PACKAGE: &str = "com.carriez.flutter_hbb";

static CHILD: Mutex<Option<Child>> = Mutex::new(None);

pub fn download_url() -> String {
    if let Ok(u) = std::env::var("FXQE_RD_URL") {
        let u = u.trim();
        if !u.is_empty() {
            return u.to_string();
        }
    }
    if cfg!(windows) {
        "https://github.com/rustdesk/rustdesk/releases/download/1.5.5/rustdesk-1.5.5-x86_64.exe"
    } else if cfg!(target_os = "linux") {
        "https://github.com/rustdesk/rustdesk/releases/download/1.5.5/rustdesk-1.5.5-x86_64.AppImage"
    } else {
        "https://github.com/rustdesk/rustdesk/releases/download/1.5.5/rustdesk-1.5.5-x86_64.dmg"
    }.to_string()
}

pub fn android_apk_url() -> &'static str {
    "https://github.com/rustdesk/rustdesk/releases/download/1.5.5/rustdesk-1.5.5-universal-signed.apk"
}

pub fn install_file_name() -> &'static str {
    if cfg!(windows) {
        "rustdesk.exe"
    } else if cfg!(target_os = "linux") {
        "rustdesk.AppImage"
    } else {
        "rustdesk.dmg"
    }
}

fn candidate_names() -> Vec<&'static str> {
    if cfg!(windows) {
        vec!["rustdesk.exe", "rustdesk-1.5.5-x86_64.exe"]
    } else if cfg!(target_os = "linux") {
        vec!["rustdesk", "rustdesk.AppImage", "rustdesk-1.5.5-x86_64.AppImage"]
    } else {
        vec!["rustdesk"]
    }
}

fn is_executable_file(p: &Path) -> bool {
    p.is_file()
}

/// 查找可用的 RustDesk 引擎：环境变量 → 数据目录 rd-engine → FXQE 同目录 / rd-engine 子目录
pub fn find_engine(home: &Path) -> Option<PathBuf> {
    if let Ok(p) = std::env::var("FXQE_RUSTDESK") {
        let p = PathBuf::from(p.trim());
        if is_executable_file(&p) {
            return Some(p);
        }
    }
    let mut dirs = vec![home.join("rd-engine")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            dirs.push(d.to_path_buf());
            dirs.push(d.join("rd-engine"));
            dirs.push(d.join("rustdesk"));
        }
    }
    for d in dirs {
        for name in candidate_names() {
            let p = d.join(name);
            if is_executable_file(&p) {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(windows)]
fn process_running() -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq rustdesk.exe", "/NH"])
        .stdin(Stdio::null())
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("rustdesk.exe"),
        Err(_) => false,
    }
}

#[cfg(target_os = "linux")]
fn process_running() -> bool {
    let Ok(rd) = std::fs::read_dir("/proc") else { return false };
    for e in rd.flatten() {
        let name = e.file_name();
        let s = name.to_string_lossy();
        if !s.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = std::fs::read_to_string(e.path().join("comm")) {
            if comm.trim() == "rustdesk" {
                return true;
            }
        }
    }
    false
}

#[cfg(not(any(windows, target_os = "linux")))]
fn process_running() -> bool {
    false
}

pub fn running() -> bool {
    if let Ok(mut g) = CHILD.lock() {
        if let Some(ch) = g.as_mut() {
            match ch.try_wait() {
                Ok(None) => return true,
                _ => *g = None,
            }
        }
    }
    process_running()
}

pub fn info(home: &Path) -> serde_json::Value {
    let path = find_engine(home);
    serde_json::json!({
        "ok": true,
        "engine": "rustdesk",
        "version": RD_VERSION,
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "installed": path.is_some(),
        "path": path.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
        "running": running(),
        "default_engine": "rustdesk",
        "default_fullscreen": true,
        "bundled": path.as_ref().map(|p| p.parent().map(|d| d.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("rustdesk")).unwrap_or(false)).unwrap_or(false)).unwrap_or(false),
        "download_url": download_url(),
        "install_name": install_file_name(),
        "android_package": ANDROID_PACKAGE,
        "android_apk_url": android_apk_url(),
        "android_managed_here": cfg!(target_os = "android"),
    })
}

/// 下载官方 RustDesk 引擎到 `<home>/rd-engine/`；已存在则直接复用。
pub fn install(home: &Path) -> Result<PathBuf, String> {
    if cfg!(target_os = "android") {
        return Err(format!("Android 请安装官方 RustDesk APK：{}", android_apk_url()));
    }
    if cfg!(target_os = "macos") {
        return Err("macOS 请手动安装 RustDesk（或设置 FXQE_RUSTDESK 指向可执行文件）".into());
    }
    if let Some(p) = find_engine(home) {
        return Ok(p);
    }
    let dir = home.join("rd-engine");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建引擎目录失败：{e}"))?;
    let dest = dir.join(install_file_name());
    let tmp = dir.join(format!("{}.part", install_file_name()));
    let _ = std::fs::remove_file(&tmp);
    let url = download_url();
    let status = download_to(&url, &tmp)?;
    if !status {
        let _ = std::fs::remove_file(&tmp);
        return Err("下载 RustDesk 引擎失败（请检查网络，或手动把官方文件放到数据目录 rd-engine/）".into());
    }
    let size = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
    if size < 1_000_000 {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("下载的文件异常（仅 {size} 字节）"));
    }
    std::fs::rename(&tmp, &dest).map_err(|e| format!("保存引擎文件失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
    }
    Ok(dest)
}

fn download_to(url: &str, tmp: &Path) -> Result<bool, String> {
    let tmp_s = tmp.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        let st = Command::new("curl.exe")
            .args(["-fL", "--retry", "2", "--connect-timeout", "20", "--max-time", "600", "-o", &tmp_s, url])
            .stdin(Stdio::null())
            .status();
        if let Ok(s) = st {
            if s.success() {
                return Ok(true);
            }
        }
        let ps = format!(
            "$ProgressPreference='SilentlyContinue'; Invoke-WebRequest -Uri '{}' -OutFile '{}'",
            url, tmp_s.replace('\'', "''")
        );
        let st = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps])
            .stdin(Stdio::null())
            .status();
        match st {
            Ok(s) => Ok(s.success()),
            Err(e) => Err(format!("无法启动下载工具 curl/powershell：{e}")),
        }
    }
    #[cfg(not(windows))]
    {
        let st = Command::new("curl")
            .args(["-fL", "--retry", "2", "--connect-timeout", "20", "--max-time", "900", "-o", &tmp_s, url])
            .stdin(Stdio::null())
            .status();
        if let Ok(s) = st {
            if s.success() {
                return Ok(true);
            }
        }
        let st = Command::new("wget")
            .args(["-O", &tmp_s, url])
            .stdin(Stdio::null())
            .status();
        match st {
            Ok(s) => Ok(s.success()),
            Err(e) => Err(format!("无法启动下载工具 curl/wget：{e}")),
        }
    }
}

/// 启动 RustDesk 引擎（detached；Windows/Linux 独立进程，Android 返回提示由 UI 唤起 APK）。
/// 默认以全屏方式打开：Windows 启动后会把 RustDesk 主窗口切为无边框全屏。
pub fn start(home: &Path) -> Result<u32, String> {
    start_with_options(home, true)
}

pub fn start_with_options(home: &Path, fullscreen: bool) -> Result<u32, String> {
    if cfg!(target_os = "android") {
        return Err("Android 请用「启动 RustDesk」按钮唤起已安装的官方 APK".into());
    }
    if running() {
        #[cfg(windows)]
        if fullscreen {
            spawn_fullscreen_enforcer(0);
        }
        return Ok(0);
    }
    let path = find_engine(home).ok_or_else(|| "尚未安装 RustDesk 引擎，请先点「下载并安装引擎」".to_string())?;
    let log_dir = home.join("rd-engine");
    let _ = std::fs::create_dir_all(&log_dir);
    let log_path = log_dir.join("engine.log");
    let log = std::fs::OpenOptions::new().create(true).append(true).open(&log_path).ok();
    let mut cmd = Command::new(&path);
    cmd.stdin(Stdio::null());
    if let Some(f) = log.as_ref() {
        if let Ok(f2) = f.try_clone() {
            cmd.stdout(Stdio::from(f2));
        }
        if let Ok(f3) = f.try_clone() {
            cmd.stderr(Stdio::from(f3));
        }
    } else {
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
    }
    if cfg!(target_os = "linux") {
        // AppImage 很多机器没有 libfuse2，用 extract-and-run 兼容
        if path.to_string_lossy().to_ascii_lowercase().ends_with(".appimage") {
            cmd.env("APPIMAGE_EXTRACT_AND_RUN", "1");
        }
    }
    #[cfg(windows)]
    {
        // 强制默认全屏；不阻塞 FXQE 界面服务。
        if fullscreen {
            cmd.env("RUSTDESK_FULLSCREEN", "1");
        }
    }
    let child = cmd.spawn().map_err(|e| format!("启动 RustDesk 引擎失败：{e}"))?;
    let pid = child.id();
    if let Ok(mut g) = CHILD.lock() {
        *g = Some(child);
    }
    #[cfg(windows)]
    if fullscreen {
        spawn_fullscreen_enforcer(pid);
    }
    #[cfg(not(windows))]
    let _ = (fullscreen, pid);
    Ok(pid)
}

#[cfg(windows)]
fn spawn_fullscreen_enforcer(pid: u32) {
    std::thread::spawn(move || win_fullscreen::enforce_fullscreen(pid, 45_000));
}

/// 同步等待并完成全屏（供 `fxqe rustdesk` 这类立即退出的命令行使用；
/// GUI/服务进程用后台线程，不阻塞）。
pub fn wait_fullscreen(pid: u32, timeout_ms: u128) {
    #[cfg(windows)]
    win_fullscreen::enforce_fullscreen(pid, timeout_ms);
    #[cfg(not(windows))]
    let _ = (pid, timeout_ms);
}

#[cfg(windows)]
mod win_fullscreen {
    type HWND = isize;
    type BOOL = i32;

    const GWL_STYLE: i32 = -16;
    const WS_CAPTION: u32 = 0x00C0_0000;
    const WS_THICKFRAME: u32 = 0x0004_0000;
    const WS_SYSMENU: u32 = 0x0008_0000;
    const WS_MINIMIZEBOX: u32 = 0x0002_0000;
    const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
    const WS_POPUP: u32 = 0x8000_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const SWP_NOOWNERZORDER: u32 = 0x0200;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const SW_SHOW: i32 = 5;
    const SW_MAXIMIZE: i32 = 3;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RECT { left: i32, top: i32, right: i32, bottom: i32 }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MONITORINFO { cb_size: u32, rc_monitor: RECT, rc_work: RECT, dw_flags: u32 }
    impl Default for MONITORINFO {
        fn default() -> Self { Self { cb_size: std::mem::size_of::<MONITORINFO>() as u32, rc_monitor: RECT::default(), rc_work: RECT::default(), dw_flags: 0 } }
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowW(lpClassName: *const u16, lpWindowName: *const u16) -> HWND;
        fn IsWindow(hWnd: HWND) -> BOOL;
        fn GetWindowRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
        fn GetWindowLongPtrW(hWnd: HWND, nIndex: i32) -> isize;
        fn SetWindowLongPtrW(hWnd: HWND, nIndex: i32, dwNewLong: isize) -> isize;
        fn SetWindowPos(hWnd: HWND, hWndInsertAfter: HWND, X: i32, Y: i32, cx: i32, cy: i32, uFlags: u32) -> BOOL;
        fn MonitorFromWindow(hWnd: HWND, dwFlags: u32) -> isize;
        fn GetMonitorInfoW(hMonitor: isize, lpmi: *mut MONITORINFO) -> BOOL;
        fn ShowWindow(hWnd: HWND, nCmdShow: i32) -> BOOL;
        fn SetForegroundWindow(hWnd: HWND) -> BOOL;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn find_rustdesk_window() -> HWND {
        // Flutter Windows 桌面窗口类名固定；标题兜底匹配 RustDesk。
        let class = wide("FLUTTER_RUNNER_WIN32_WINDOW");
        let title = wide("RustDesk");
        unsafe {
            let mut h = FindWindowW(class.as_ptr(), std::ptr::null());
            if h == 0 || IsWindow(h) == 0 {
                h = FindWindowW(std::ptr::null(), title.as_ptr());
            }
            if h == 0 || IsWindow(h) == 0 { 0 } else { h }
        }
    }

    /// 轮询 RustDesk 主窗口并设为无边框全屏（覆盖显示器整个区域）。
    /// 用 FindWindowW 直接定位，不枚举全桌面，避免在 Wine/跨进程枚举时卡住。
    pub fn enforce_fullscreen(_pid: u32, timeout_ms: u128) {
        let start = std::time::Instant::now();
        let mut done: Option<HWND> = None;
        while start.elapsed().as_millis() < timeout_ms {
            let hwnd = find_rustdesk_window();
            if hwnd != 0 && done != Some(hwnd) {
                let mut r = RECT::default();
                unsafe { GetWindowRect(hwnd, &mut r) };
                if r.right - r.left >= 240 && r.bottom - r.top >= 160 {
                    let mut mi = MONITORINFO::default();
                    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
                    if unsafe { GetMonitorInfoW(mon, &mut mi as *mut MONITORINFO) } != 0 {
                        let t = mi.rc_monitor;
                        let tw = t.right - t.left;
                        let th = t.bottom - t.top;
                        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
                        let new_style = (style & !(WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX))
                            | WS_POPUP | WS_VISIBLE;
                        unsafe {
                            ShowWindow(hwnd, SW_SHOW);
                            SetWindowLongPtrW(hwnd, GWL_STYLE, new_style as isize);
                            SetWindowPos(hwnd, -1, t.left, t.top, tw, th, SWP_FRAMECHANGED | SWP_SHOWWINDOW | SWP_NOOWNERZORDER);
                            ShowWindow(hwnd, SW_MAXIMIZE);
                            ShowWindow(hwnd, SW_SHOW);
                            SetForegroundWindow(hwnd);
                        }
                        done = Some(hwnd);
                        break;
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
}

/// 停止由 FXQE 拉起的 RustDesk 引擎
pub fn stop() -> Result<bool, String> {
    let mut killed = false;
    if let Ok(mut g) = CHILD.lock() {
        if let Some(mut ch) = g.take() {
            let _ = ch.kill();
            let _ = ch.wait();
            killed = true;
        }
    }
    if !killed && process_running() {
        #[cfg(windows)]
        {
            let _ = Command::new("taskkill").args(["/IM", "rustdesk.exe", "/F"]).stdin(Stdio::null()).status();
            killed = true;
        }
        #[cfg(target_os = "linux")]
        {
            if let Ok(rd) = std::fs::read_dir("/proc") {
                for e in rd.flatten() {
                    let name = e.file_name();
                    let s = name.to_string_lossy();
                    if !s.chars().all(|c| c.is_ascii_digit()) {
                        continue;
                    }
                    if let Ok(comm) = std::fs::read_to_string(e.path().join("comm")) {
                        if comm.trim() == "rustdesk" {
                            let _ = Command::new("kill").arg(s.as_ref()).status();
                            killed = true;
                        }
                    }
                }
            }
        }
    }
    Ok(killed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_urls_are_pinned_to_version() {
        assert!(download_url().contains("releases/download/1.5.5/"));
        assert!(download_url().starts_with("https://github.com/rustdesk/rustdesk/"));
        assert!(android_apk_url().contains("rustdesk-1.5.5-universal-signed.apk"));
    }

    #[test]
    fn install_name_non_empty() {
        assert!(install_file_name().contains("rustdesk"));
    }
}