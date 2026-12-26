//! 系统剪贴板读写（远控「剪贴板」能力）。
//!
//! - Windows：直接调用 user32/kernel32（无需额外依赖，Wine 下也可用）
//! - Linux：优先 xclip → xsel → wl-paste / wl-copy
//! - macOS：pbcopy / pbpaste
//! - 文本统一限制 64KB，过滤 NUL，避免把控制字符塞进对端剪贴板。

pub const MAX_CLIP_BYTES: usize = 64 * 1024;

/// 去掉 NUL 并校验长度（写入前使用；超长直接报错）
pub fn sanitize_text(s: &str) -> Result<String, String> {
    let t: String = s.chars().filter(|c| *c != '\0').collect();
    if t.len() > MAX_CLIP_BYTES {
        return Err(format!("剪贴板文本过长（上限 {} KB）", MAX_CLIP_BYTES / 1024));
    }
    Ok(t)
}

/// 读取后清理：去 NUL，超长按 UTF-8 边界截断
pub fn clean_read_text(s: &str) -> String {
    let t: String = s.chars().filter(|c| *c != '\0').collect();
    if t.len() <= MAX_CLIP_BYTES {
        return t;
    }
    let mut end = MAX_CLIP_BYTES;
    while end > 0 && !t.is_char_boundary(end) {
        end -= 1;
    }
    t[..end].to_string()
}

pub fn get_text() -> Result<String, String> {
    Ok(clean_read_text(&platform::get()?))
}

pub fn set_text(text: &str) -> Result<(), String> {
    let t = sanitize_text(text)?;
    platform::set(&t)
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::thread::sleep;
    use std::time::Duration;

    type Handle = *mut c_void;
    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;

    extern "system" {
        fn OpenClipboard(hwnd: Handle) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn GetClipboardData(format: u32) -> Handle;
        fn SetClipboardData(format: u32, mem: Handle) -> Handle;
        fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
        fn GlobalFree(mem: Handle) -> Handle;
        fn GlobalLock(mem: Handle) -> *mut c_void;
        fn GlobalUnlock(mem: Handle) -> i32;
        fn GlobalSize(mem: Handle) -> usize;
    }

    fn open_clipboard() -> Result<(), String> {
        for _ in 0..8 {
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Ok(());
            }
            sleep(Duration::from_millis(20));
        }
        Err("打开 Windows 剪贴板失败（可能被其他程序占用）".into())
    }

    pub fn get() -> Result<String, String> {
        open_clipboard()?;
        unsafe {
            let h = GetClipboardData(CF_UNICODETEXT);
            if h.is_null() {
                CloseClipboard();
                return Ok(String::new());
            }
            let p = GlobalLock(h) as *const u16;
            if p.is_null() {
                CloseClipboard();
                return Err("读取 Windows 剪贴板内存失败".into());
            }
            let units = (GlobalSize(h) / 2).min(MAX_LIMIT_UNITS);
            let mut v = Vec::new();
            for i in 0..units {
                let c = *p.add(i);
                if c == 0 { break; }
                v.push(c);
            }
            GlobalUnlock(h);
            CloseClipboard();
            Ok(String::from_utf16_lossy(&v))
        }
    }

    const MAX_LIMIT_UNITS: usize = (super::MAX_CLIP_BYTES + 8) / 2;

    pub fn set(text: &str) -> Result<(), String> {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * 2;
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if h.is_null() {
                return Err("分配 Windows 剪贴板内存失败".into());
            }
            let p = GlobalLock(h) as *mut u16;
            if p.is_null() {
                GlobalFree(h);
                return Err("锁定 Windows 剪贴板内存失败".into());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            GlobalUnlock(h);
            if let Err(e) = open_clipboard() {
                GlobalFree(h);
                return Err(e);
            }
            EmptyClipboard();
            let r = SetClipboardData(CF_UNICODETEXT, h);
            CloseClipboard();
            if r.is_null() {
                GlobalFree(h);
                return Err("写入 Windows 剪贴板失败".into());
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::io::Write;
    use std::process::{Command, Stdio};

    pub fn get() -> Result<String, String> {
        let out = Command::new("pbpaste")
            .output()
            .map_err(|e| format!("启动 pbpaste 失败：{e}"))?;
        if !out.status.success() {
            return Err("pbpaste 退出失败".into());
        }
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    }

    pub fn set(text: &str) -> Result<(), String> {
        let mut c = Command::new("pbcopy")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("启动 pbcopy 失败：{e}"))?;
        if let Some(mut si) = c.stdin.take() {
            si.write_all(text.as_bytes()).map_err(|e| format!("写入 pbcopy 失败：{e}"))?;
        }
        let st = c.wait().map_err(|e| format!("等待 pbcopy 失败：{e}"))?;
        if st.success() { Ok(()) } else { Err("pbcopy 退出失败".into()) }
    }
}

#[cfg(target_os = "android")]
mod platform {
    pub fn get() -> Result<String, String> { crate::rd::android_bridge::clipboard_get() }
    pub fn set(text: &str) -> Result<(), String> { crate::rd::android_bridge::clipboard_set(text) }
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
mod platform {
    use std::io::Write;
    use std::process::{Command, Stdio};

    /// Some(None) = 命令不存在；Some(Err) = 命令存在但失败；Some(Ok(out)) = 成功
    fn run(cmd: &str, args: &[&str], input: Option<&str>) -> Option<Result<Vec<u8>, String>> {
        let mut c = Command::new(cmd);
        c.args(args);
        // 写入类命令（xclip/xsel/wl-copy）会 fork 后台进程持有选区，stdout/stderr 必须置空，
        // 否则管道被子进程继承，wait_with_output 会一直等到超时。
        if input.is_some() {
            c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        } else {
            c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        }
        let mut child = match c.spawn() {
            Ok(ch) => ch,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => return Some(Err(format!("启动 {cmd} 失败：{e}"))),
        };
        if let Some(text) = input {
            if let Some(mut si) = child.stdin.take() {
                let _ = si.write_all(text.as_bytes());
            }
        }
        match child.wait_with_output() {
            Ok(out) if out.status.success() => Some(Ok(out.stdout)),
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                Some(Err(if err.is_empty() { format!("{cmd} 退出失败") } else { format!("{cmd}: {err}") }))
            }
            Err(e) => Some(Err(format!("等待 {cmd} 失败：{e}"))),
        }
    }

    const GET_CMDS: &[(&str, &[&str])] = &[
        ("wl-paste", &["--no-newline"]),
        ("xclip", &["-selection", "clipboard", "-o"]),
        ("xsel", &["--clipboard", "--output"]),
    ];
    const SET_CMDS: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard", "-i"]),
        ("xsel", &["--clipboard", "--input"]),
    ];

    fn try_all(cmds: &[(&str, &[&str])], input: Option<&str>, what: &str) -> Result<Vec<u8>, String> {
        let mut last_err: Option<String> = None;
        for (cmd, args) in cmds {
            match run(cmd, args, input) {
                Some(Ok(out)) => return Ok(out),
                Some(Err(e)) => last_err = Some(e),
                None => {}
            }
        }
        Err(last_err.unwrap_or_else(|| format!("未找到 {what} 命令（可安装 xclip/xsel 或 wl-clipboard）")))
    }

    pub fn get() -> Result<String, String> {
        let out = try_all(GET_CMDS, None, "xclip/xsel/wl-paste")?;
        Ok(String::from_utf8_lossy(&out).to_string())
    }

    pub fn set(text: &str) -> Result<(), String> {
        try_all(SET_CMDS, Some(text), "xclip/xsel/wl-copy").map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_nul_and_limits() {
        assert_eq!(sanitize_text("a\0b").unwrap(), "ab");
        let big = "x".repeat(MAX_CLIP_BYTES + 1);
        assert!(sanitize_text(&big).is_err(), "超长写入必须拒绝");
        let ok = "x".repeat(MAX_CLIP_BYTES);
        assert!(sanitize_text(&ok).is_ok());
    }

    #[test]
    fn clean_read_truncates_on_char_boundary() {
        let big = "中".repeat(MAX_CLIP_BYTES / 3 + 10);
        let out = clean_read_text(&big);
        assert!(out.len() <= MAX_CLIP_BYTES);
        assert!(out.len() % 3 == 0, "不能把 UTF-8 字符截成半个");
        assert_eq!(clean_read_text("x\0y"), "xy");
    }
}