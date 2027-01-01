//! Windows 原生内窗口 GUI（纯 Win32 API，不依赖浏览器 / WebView2 / 任何第三方 GUI 库）。
//!
//! 设计参考 FOC 的界面结构：左边是「好友 / 群聊 / 节点」三个视图的列表，
//! 右边是聊天区 + 输入框；顶部一排操作按钮（加好友、加群、同步、复制我的 ID）。
//! 所有数据都走本机 127.0.0.1 上的界面服务 HTTP 接口，逻辑与网页版完全一致。
//!
//! 只在 `cfg(windows)` 下编译。用到的 Win32 函数全部手写声明，避免引入额外 crate。
#![cfg(windows)]
#![allow(non_snake_case, dead_code)]

use std::cell::RefCell;
use std::ffi::c_void;

type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type HMENU = *mut c_void;
type HCURSOR = *mut c_void;
type HBRUSH = *mut c_void;
type HFONT = *mut c_void;
type HGDIOBJ = *mut c_void;
type HGLOBAL = *mut c_void;
type HBITMAP = *mut c_void;
type HICON = *mut c_void;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;

#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}
#[repr(C)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    wParam: WPARAM,
    lParam: LPARAM,
    time: u32,
    pt: POINT,
    private: u32,
}
#[repr(C)]
struct PAINTSTRUCT {
    hdc: *mut c_void,
    fErase: i32,
    rcPaint: RECT,
    fRestore: i32,
    fIncUpdate: i32,
    rgbReserved: [u8; 32],
}

#[repr(C)]
struct ICONINFO {
    fIcon: i32,
    xHotspot: u32,
    yHotspot: u32,
    hbmMask: HBITMAP,
    hbmColor: HBITMAP,
}
#[derive(Clone)]
struct ChatMsg {
    sender: String,
    name: String,
    text: String,
    ts: i64,
    mine: bool,
    enc: bool,
}

#[derive(Clone, Default)]
struct ChatPreview {
    last: String,
    last_ts: i64,
    unread: i64,
}

#[repr(C)]
struct WNDCLASSEXW {
    cbSize: u32,
    style: u32,
    lpfnWndProc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HINSTANCE,
    hIcon: *mut c_void,
    hCursor: HCURSOR,
    hbrBackground: HBRUSH,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
    hIconSm: *mut c_void,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: HMENU,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
    fn UpdateWindow(hwnd: HWND) -> i32;
    fn GetMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const MSG) -> i32;
    fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    fn PostQuitMessage(code: i32);
    fn PostMessageW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> i32;
    fn PeekMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32, remove: u32) -> i32;
    fn SendMessageW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    fn LoadIconW(inst: HINSTANCE, name: *const u16) -> HICON;
    fn MoveWindow(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, repaint: i32) -> i32;
    fn SetTimer(hwnd: HWND, id: usize, ms: u32, proc: Option<unsafe extern "system" fn(HWND, u32, usize, u32)>) -> usize;
    fn KillTimer(hwnd: HWND, id: usize) -> i32;
    fn SetWindowTextW(hwnd: HWND, text: *const u16) -> i32;
    fn GetWindowTextW(hwnd: HWND, buf: *mut u16, max: i32) -> i32;
    fn GetWindowTextLengthW(hwnd: HWND) -> i32;
    fn GetClientRect(hwnd: HWND, rc: *mut RECT) -> i32;
    fn SetWindowLongPtrW(hwnd: HWND, index: i32, val: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
    fn CallWindowProcW(prev: isize, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    fn LoadCursorW(instance: HINSTANCE, name: *const u16) -> HCURSOR;
    fn EnableWindow(hwnd: HWND, enable: i32) -> i32;
    fn IsWindowVisible(hwnd: HWND) -> i32;
    fn SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn GetLastError() -> u32;
    fn SetForegroundWindow(hwnd: HWND) -> i32;
    fn SetFocus(hwnd: HWND) -> HWND;
    fn GetSystemMetrics(idx: i32) -> i32;
    fn SetWindowRgn(hwnd: HWND, rgn: *mut c_void, redraw: i32) -> i32;
    fn MessageBoxW(hwnd: HWND, text: *const u16, caption: *const u16, flags: u32) -> i32;
    fn DestroyWindow(hwnd: HWND) -> i32;
    fn OpenClipboard(hwnd: HWND) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(fmt: u32, mem: HGLOBAL) -> HGLOBAL;
    fn CloseClipboard() -> i32;
}
#[repr(C)]
struct BitmapInfoHeader {
    biSize: u32, biWidth: i32, biHeight: i32, biPlanes: u16, biBitCount: u16,
    biCompression: u32, biSizeImage: u32, biXPelsPerMeter: i32, biYPelsPerMeter: i32,
    biClrUsed: u32, biClrImportant: u32,
}
#[link(name = "gdi32")]
extern "system" {
    fn CreateDIBSection(hdc: *mut c_void, pbmi: *const BitmapInfoHeader, usage: u32, bits: *mut *mut c_void, section: *mut c_void, offset: u32) -> *mut c_void;
    fn CreateFontW(
        h: i32,
        w: i32,
        esc: i32,
        orient: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike: u32,
        charset: u32,
        out_prec: u32,
        clip_prec: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> HFONT;
    fn DeleteObject(o: HGDIOBJ) -> i32;
    fn LoadImageW(inst: HINSTANCE, name: *const u16, typ: u32, cx: i32, cy: i32, flags: u32) -> *mut c_void;
    fn GetStockObject(idx: i32) -> HGDIOBJ;
}
unsafe fn GetStockFont() -> HGDIOBJ {
    GetStockObject(17)
}
#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> HBRUSH;
    fn CreatePen(style: i32, width: i32, color: u32) -> HGDIOBJ;
    fn SelectObject(hdc: *mut c_void, obj: HGDIOBJ) -> HGDIOBJ;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn SetBkColor(hdc: *mut c_void, color: u32) -> u32;
    fn RoundRect(hdc: *mut c_void, l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> i32;
    fn FillRect(hdc: *mut c_void, rc: *const RECT, br: HBRUSH) -> i32;
    fn Ellipse(hdc: *mut c_void, l: i32, t: i32, r: i32, b: i32) -> i32;
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn CreateCompatibleBitmap(hdc: *mut c_void, w: i32, h: i32) -> *mut c_void;
    fn BitBlt(dst: *mut c_void, x: i32, y: i32, w: i32, h: i32, src: *mut c_void, sx: i32, sy: i32, rop: u32) -> i32;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn MoveToEx(hdc: *mut c_void, x: i32, y: i32, p: *mut POINT) -> i32;
    fn LineTo(hdc: *mut c_void, x: i32, y: i32) -> i32;
    fn SaveDC(hdc: *mut c_void) -> i32;
    fn RestoreDC(hdc: *mut c_void, saved: i32) -> i32;
    fn IntersectClipRect(hdc: *mut c_void, l: i32, t: i32, r: i32, b: i32) -> i32;
    fn StretchDIBits(hdc: *mut c_void, xdest: i32, ydest: i32, wdest: i32, hdest: i32, xsrc: i32, ysrc: i32, wsrc: i32, hsrc: i32, bits: *const c_void, bmi: *const c_void, usage: u32, rop: u32) -> i32;
    fn CreateBitmap(w: i32, h: i32, planes: u32, bpp: u32, bits: *const c_void) -> HBITMAP;
    fn CreateIconIndirect(info: *const ICONINFO) -> HICON;
    fn DestroyIcon(icon: HICON) -> i32;
    fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> *mut c_void;
    fn SelectClipRgn(hdc: *mut c_void, rgn: *mut c_void) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn DrawTextW(hdc: *mut c_void, text: *const u16, len: i32, rc: *mut RECT, fmt: u32) -> i32;
    fn BeginPaint(hwnd: HWND, ps: *mut PAINTSTRUCT) -> *mut c_void;
    fn EndPaint(hwnd: HWND, ps: *const PAINTSTRUCT) -> i32;
    fn InvalidateRect(hwnd: HWND, rc: *const RECT, erase: i32) -> i32;
    fn GetDC(hwnd: HWND) -> *mut c_void;
    fn ReleaseDC(hwnd: HWND, hdc: *mut c_void) -> i32;
    fn CreatePopupMenu() -> HMENU;
    fn AppendMenuW(menu: HMENU, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(menu: HMENU, flags: u32, x: i32, y: i32, reserved: i32, hwnd: HWND, rect: *const RECT) -> i32;
    fn DestroyMenu(menu: HMENU) -> i32;
    fn GetCursorPos(pt: *mut POINT) -> i32;
    fn ScreenToClient(hwnd: HWND, pt: *mut POINT) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    fn GlobalAlloc(flags: u32, bytes: usize) -> HGLOBAL;
    fn GlobalLock(hmem: HGLOBAL) -> *mut c_void;
    fn GlobalUnlock(hmem: HGLOBAL) -> i32;
    fn Sleep(ms: u32);
    fn GetConsoleWindow() -> HWND;
    fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
}

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_POPUP: u32 = 0x8000_0000;

const ES_MULTILINE: u32 = 0x0004;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_AUTOHSCROLL: u32 = 0x0080;
const ES_READONLY: u32 = 0x0800;
const ES_PASSWORD: u32 = 0x0020;

const LBS_NOTIFY: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;

const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_CLOSE: u32 = 0x0010;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CHAR: u32 = 0x0102;
const WM_COMMAND: u32 = 0x0111;
const WM_TIMER: u32 = 0x0113;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_SETFONT: u32 = 0x0030;

const LB_ADDSTRING: u32 = 0x0180;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETCURSEL: u32 = 0x0188;
const EM_SETSEL: u32 = 0x00B1;
const EM_SCROLLCARET: u32 = 0x00B7;

const GWLP_WNDPROC: i32 = -4;
const GWLP_USERDATA: i32 = -21;
const CF_UNICODETEXT: u32 = 13;

const ID_LIST: usize = 101;
const ID_CHAT: usize = 102;
const ID_INPUT: usize = 103;
const ID_SEND: usize = 104;
const ID_TAB_F: usize = 201;
const ID_TAB_G: usize = 202;
const ID_TAB_N: usize = 203;
const ID_ADD_F: usize = 204;
const ID_ADD_G: usize = 205;
const ID_SYNC: usize = 206;
const ID_COPY: usize = 207;
const ID_RDV: usize = 208;
const ID_NEWG: usize = 209;
const ID_HELP: usize = 210;
const ID_ADDN: usize = 211;
const ID_PROBN: usize = 212;
const ID_QR: usize = 213;
const ID_MEDIA: usize = 214;
const ID_CALL_A: usize = 215;
const ID_CALL_V: usize = 216;
const ID_SCREEN: usize = 217;
const ID_OPENFILE: usize = 218;
const ID_CALLSET: usize = 219;
const ID_GADMIN: usize = 220;
const ID_KICK: usize = 221;
const ID_TRANSFER: usize = 222;
const ID_REMOTE: usize = 223;
const ID_SHARE: usize = 224;
const ID_FILES: usize = 225;
const ID_INVITEG: usize = 226;
const ID_TAB_D: usize = 227;
const ID_GROUPQR: usize = 228;
const ID_MEMBERS: usize = 229;
const ID_NICK: usize = 230;
const ID_INVITE: usize = 231;
const ID_SENDFILE: usize = 232;
const ID_P_LABEL: usize = 301;
const ID_P_EDIT: usize = 302;
const ID_P_OK: usize = 303;
const ID_P_CANCEL: usize = 304;

const TIMER_ID: usize = 1;
const ID_MENU_ADD: usize = 250;
const ID_MENU_MORE: usize = 251;
const ID_PUBLIC: usize = 252;
const ID_WEBUI: usize = 253;
const ID_LAN: usize = 233;
const ID_LAN_RENAME: usize = 234;
const ID_LAN_TOGGLE: usize = 235;
const ID_LAN_REFRESH: usize = 236;
const ID_AVATAR: usize = 238;
const ID_GRULES: usize = 239;
const ID_AVATAR_CLEAR: usize = 240;
const ID_GAME_START: usize = 241;
const ID_GAME_SCAN: usize = 242;
const ID_GAME_REG: usize = 243;
const ID_GAME_PARAMS: usize = 244;
const ID_GAME_STOP: usize = 245;
const ID_CAMERA: usize = 246;
const ID_NSEARCH: usize = 270;
const ID_NCAL: usize = 271;
const ID_NMINI: usize = 272;
const ID_NMTX: usize = 273;
const ID_NTHREAD: usize = 274;
const ID_APPUPD: usize = 275;
const ID_AUTOSTART: usize = 276;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WM_SETICON: u32 = 0x0080;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const DT_LEFT: u32 = 0x0000;
const DT_CENTER: u32 = 0x0001;
const DT_RIGHT: u32 = 0x0002;
const DT_VCENTER: u32 = 0x0004;
const DT_WORDBREAK: u32 = 0x0010;
const DT_SINGLELINE: u32 = 0x0020;
const DT_CALCRECT: u32 = 0x0400;
const DT_END_ELLIPSIS: u32 = 0x8000;
const PS_SOLID: i32 = 0;
const TRANSPARENT: i32 = 1;
const SRCCOPY: u32 = 0x00CC0020;

fn rgb(r: u8, g: u8, b: u8) -> u32 { (r as u32) | ((g as u32) << 8) | ((b as u32) << 16) }
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ar = (a & 255) as f32; let ag = ((a >> 8) & 255) as f32; let ab = ((a >> 16) & 255) as f32;
    let br = (b & 255) as f32; let bg = ((b >> 8) & 255) as f32; let bb = ((b >> 16) & 255) as f32;
    rgb(((ar + (br - ar) * t) as u8), ((ag + (bg - ag) * t) as u8), ((ab + (bb - ab) * t) as u8))
}
fn hash_color(s: &str) -> u32 {
    let mut h: u32 = 2166136261;
    for b in s.bytes() { h = (h ^ b as u32).wrapping_mul(16777619); }
    let pal = [rgb(76,132,255), rgb(0,180,160), rgb(255,146,60), rgb(140,110,245), rgb(236,87,133), rgb(46,170,220), rgb(103,170,60)];
    pal[(h as usize) % pal.len()]
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn atom(id: usize) -> *const u16 {
    id as *const u16
}

// ---------------------------------------------------------------------------
// 本机 HTTP 客户端（访问 127.0.0.1 上的界面服务）
// ---------------------------------------------------------------------------
fn http(port: u16, method: &str, path: &str, body: Option<&str>) -> Option<serde_json::Value> {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(25)));
    let b = body.unwrap_or("");
    let tok = fxqe_core::ui_server::api_token();
    let mut extra = format!("X-FXQE-Token: {tok}\r\n");
    if method != "GET" { extra.push_str("X-FXQE-Confirm: 1\r\n"); }
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{b}",
        b.len()
    );
    s.write_all(req.as_bytes()).ok()?;
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let txt = String::from_utf8_lossy(&buf);
    let i = txt.find("\r\n\r\n")?;
    serde_json::from_str(&txt[i + 4..]).ok()
}

fn http_raw(port: u16, path: &str, body: &[u8]) -> Option<serde_json::Value> {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(120)));
    let tok = fxqe_core::ui_server::api_token();
    let head = format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/octet-stream\r\nX-FXQE-Token: {tok}\r\nX-FXQE-Confirm: 1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    s.write_all(head.as_bytes()).ok()?;
    s.write_all(body).ok()?;
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let txt = String::from_utf8_lossy(&buf);
    let i = txt.find("\r\n\r\n")?;
    serde_json::from_str(&txt[i + 4..]).ok()
}

fn url_enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~') { out.push(*b as char); }
        else { out.push_str(&format!("%{:02X}", b)); }
    }
    out
}

fn jget<'a>(v: &'a serde_json::Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

/// 原始 GET（返回响应体字节，用于拉取头像 BMP）
fn http_bytes(port: u16, path: &str) -> Option<Vec<u8>> {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).ok()?;
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let i = buf.windows(4).position(|x| x == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&buf[..i]);
    if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.0 200") { return None; }
    Some(buf[i + 4..].to_vec())
}

/// 解析未压缩 BMP 头：返回 (宽, 高[可负], 位深, 像素偏移)
fn bmp_info(b: &[u8]) -> Option<(i32, i32, u16, usize)> {
    if b.len() < 54 || &b[0..2] != b"BM" { return None; }
    let off = u32::from_le_bytes([b[10], b[11], b[12], b[13]]) as usize;
    let w = i32::from_le_bytes([b[18], b[19], b[20], b[21]]);
    let h = i32::from_le_bytes([b[22], b[23], b[24], b[25]]);
    let bpp = u16::from_le_bytes([b[28], b[29]]);
    let comp = u32::from_le_bytes([b[30], b[31], b[32], b[33]]);
    if comp != 0 || off < 54 || off >= b.len() || w <= 0 || h == 0 || w > 512 || h.abs() > 512 || (bpp != 24 && bpp != 32) {
        return None;
    }
    let row = ((w as usize * bpp as usize + 31) / 32) * 4;
    if off.checked_add(row * h.unsigned_abs() as usize)? > b.len() { return None; }
    Some((w, h, bpp, off))
}

/// 把 BMP 画到指定矩形内并裁成圆角（失败返回 false）
unsafe fn draw_bmp_round(hdc: *mut c_void, l: i32, t: i32, r: i32, b: i32, bytes: &[u8], radius: i32) -> bool {
    let Some((bw, bh, bpp, off)) = bmp_info(bytes) else { return false; };
    let bmi = BitmapInfoHeader {
        biSize: 40, biWidth: bw, biHeight: bh, biPlanes: 1, biBitCount: bpp,
        biCompression: 0, biSizeImage: 0, biXPelsPerMeter: 0, biYPelsPerMeter: 0,
        biClrUsed: 0, biClrImportant: 0,
    };
    let saved = SaveDC(hdc);
    let rgn = CreateRoundRectRgn(l, t, r + 1, b + 1, radius + radius, radius + radius);
    SelectClipRgn(hdc, rgn);
    StretchDIBits(
        hdc, l, t, r - l, b - t, 0, 0, bw, bh,
        bytes.as_ptr().add(off) as *const c_void,
        &bmi as *const BitmapInfoHeader as *const c_void,
        0, 0x00CC_0020, // DIB_RGB_COLORS, SRCCOPY
    );
    SelectClipRgn(hdc, std::ptr::null_mut());
    RestoreDC(hdc, saved);
    DeleteObject(rgn as HGDIOBJ);
    true
}

/// 设置窗口/任务栏图标（头像 BMP 写入临时文件后 LoadImage，避免额外解码依赖）
unsafe fn apply_window_icon(hwnd: HWND, bytes: &[u8]) -> bool {
    let Some((bw, bh, _, _)) = bmp_info(bytes) else { return false; };
    let path = std::env::temp_dir().join(format!("fxqe_icon_{}.bmp", std::process::id()));
    if std::fs::write(&path, bytes).is_err() { return false; }
    let wp = w(&path.to_string_lossy());
    let hbmp = LoadImageW(std::ptr::null_mut(), wp.as_ptr(), 0, 0, 0, 0x0010 /* LR_LOADFROMFILE */);
    let _ = std::fs::remove_file(&path);
    if hbmp.is_null() { return false; }
    let ww = bw.max(16); let hh = bh.max(16);
    let mask = CreateBitmap(ww, hh, 1, 1, std::ptr::null());
    if mask.is_null() { DeleteObject(hbmp as HGDIOBJ); return false; }
    let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask as HBITMAP, hbmColor: hbmp as HBITMAP };
    let hicon = CreateIconIndirect(&info);
    DeleteObject(mask as HGDIOBJ);
    DeleteObject(hbmp as HGDIOBJ);
    if hicon.is_null() { return false; }
    SendMessageW(hwnd, WM_SETICON, 0, hicon as isize);
    SendMessageW(hwnd, WM_SETICON, 1, hicon as isize);
    true
}

// ---------------------------------------------------------------------------
// 状态
// ---------------------------------------------------------------------------
#[derive(Clone)]
struct Item {
    conv: String,
    kind: u8, // 1 好友 2 群
    title: String,
    addr: String,
}

#[derive(Clone)]
struct Near {
    peer_id: String,
    name: String,
    addr: String,
    online: bool,
}

#[derive(Clone)]
struct Friend {
    peer_id: String,
    name: String,
    addr: String,
    online: bool,
    last_seen: i64,
    verified: bool,
    avatar_hash: String,
}

struct State {
    port: u16,
    peer_id: String,
    hwnd: HWND,
    list: HWND,
    chat: HWND,
    input: HWND,
    hint: HWND,
    p_label: HWND,
    p_edit: HWND,
    p_ok: HWND,
    p_cancel: HWND,
    prompt_kind: u8,
    font: HFONT,
    tab: u8, // 0 好友 1 群聊 2 节点
    items: Vec<Item>,
    sig: String,
    friends: Vec<Friend>,
    conv: String,
    conv_name: String,
    conv_kind: u8,
    last_chat: String,
    node_probe: std::collections::HashMap<String, String>,
    near: Vec<Near>,
    msgs: Vec<ChatMsg>,
    chats: std::collections::HashMap<String, ChatPreview>,
    hits: Vec<(RECT, usize)>,
    rows: Vec<(RECT, usize)>,
    chat_scroll: i32,
    chat_max_scroll: i32,
    list_scroll: usize,
    font_bold: HFONT,
    font_small: HFONT,
    font_title: HFONT,
    lan_open: bool,
    lan: Option<serde_json::Value>,
    game: Option<serde_json::Value>,
    lan_hits: Vec<(RECT, usize)>,
    my_avatar: Vec<u8>,
    my_avatar_hash: String,
    friend_avatars: std::collections::HashMap<String, (String, Vec<u8>)>,
}

impl State {
    /// 取某个会话 ID 的显示名
    fn name_of(&self, sender: &str) -> String {
        if sender == self.peer_id {
            return "我".into();
        }
        self.friends
            .iter()
            .find(|f| f.peer_id == sender)
            .map(|f| f.name.clone())
            .unwrap_or_else(|| sender.chars().take(8).collect())
    }
}

fn hhmm(ts: i64) -> String {
    let t = ts + 8 * 3600; // 北京时间
    let d = t.rem_euclid(86400);
    format!("{:02}:{:02}", d / 3600, (d % 3600) / 60)
}

// ---------------------------------------------------------------------------
// 窗口过程
// ---------------------------------------------------------------------------
#[inline]
unsafe fn sref<'a>(st: *mut State) -> &'a mut State {
    &mut *st
}

unsafe fn state_of(hwnd: HWND) -> *mut State {
    GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            // WM_CREATE 的 lParam 是 CREATESTRUCTW*，它的第一个字段才是 CreateWindowExW 传进来的 lpParam
            let st = *(lp as *const *mut State);
            MAIN_STATE.with(|c| *c.borrow_mut() = st);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, st as isize);
            sref(st).hwnd = hwnd;
            let hinst = GetModuleHandleW(std::ptr::null());
            let font = CreateFontW(
                -15, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0,
                w("Microsoft YaHei UI").as_ptr(),
            );
            sref(st).font = font;
            sref(st).font_bold = CreateFontW(-16, 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, w("Microsoft YaHei UI").as_ptr());
            sref(st).font_small = CreateFontW(-13, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w("Microsoft YaHei UI").as_ptr());
            sref(st).font_title = CreateFontW(-20, 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, w("Microsoft YaHei UI").as_ptr());

            // 所有原生按钮/列表/只读聊天框都只创建不显示：界面由 QQ 风格自绘层负责，点击时再发对应命令，
            // 各业务处理函数保持原样，功能不丢。
            let mut mk = |class: &str, text: &str, style: u32, ex: u32, id: usize| -> HWND {
                let h = CreateWindowExW(
                    ex,
                    w(class).as_ptr(),
                    w(text).as_ptr(),
                    WS_CHILD | style,
                    0, 0, 10, 10,
                    hwnd,
                    id as HMENU,
                    hinst,
                    std::ptr::null_mut(),
                );
                SendMessageW(h, WM_SETFONT, font as WPARAM, 1);
                h
            };

            mk("BUTTON", "• 好友", 0, 0, ID_TAB_F);
            mk("BUTTON", "群聊", 0, 0, ID_TAB_G);
            mk("BUTTON", "附近", 0, 0, ID_TAB_D);
            mk("BUTTON", "节点", 0, 0, ID_TAB_N);
            mk("BUTTON", "加好友", 0, 0, ID_ADD_F);
            mk("BUTTON", "加群", 0, 0, ID_ADD_G);
            mk("BUTTON", "建群", 0, 0, ID_NEWG);
            mk("BUTTON", "同步", 0, 0, ID_SYNC);
            mk("BUTTON", "复制我的ID", 0, 0, ID_COPY);
            mk("BUTTON", "我的二维码", 0, 0, ID_QR);
            mk("BUTTON", "改昵称", 0, 0, ID_NICK);
            mk("BUTTON", "汇聚设置", 0, 0, ID_RDV);
            mk("BUTTON", "帮助", 0, 0, ID_HELP);
            mk("BUTTON", "加节点", 0, 0, ID_ADDN);
            mk("BUTTON", "测节点", 0, 0, ID_PROBN);
            mk("BUTTON", "发图片/视频/表情", 0, 0, ID_MEDIA);
            mk("BUTTON", "发文件", 0, 0, ID_SENDFILE);
            mk("BUTTON", "语音通话", 0, 0, ID_CALL_A);
            mk("BUTTON", "视频通话", 0, 0, ID_CALL_V);
            mk("BUTTON", "看对方屏幕", 0, 0, ID_SCREEN);
            mk("BUTTON", "打开收到的文件", 0, 0, ID_OPENFILE);
            mk("BUTTON", "通话/外部程序设置", 0, 0, ID_CALLSET);
            mk("BUTTON", "群管理", 0, 0, ID_GADMIN);
            mk("BUTTON", "群成员", 0, 0, ID_MEMBERS);
            mk("BUTTON", "群二维码", 0, 0, ID_GROUPQR);
            mk("BUTTON", "拉友进群", 0, 0, ID_INVITEG);
            mk("BUTTON", "踢成员", 0, 0, ID_KICK);
            mk("BUTTON", "转群主", 0, 0, ID_TRANSFER);
            mk("BUTTON", "远控", 0, 0, ID_REMOTE);
            mk("BUTTON", "文件夹共享", 0, 0, ID_SHARE);
            mk("BUTTON", "文件库", 0, 0, ID_FILES);
            mk("BUTTON", "一次性邀请", 0, 0, ID_INVITE);
            sref(st).hint = mk("STATIC", "", 0, 0, 0);

            sref(st).list = mk("LISTBOX", "", WS_VSCROLL | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | WS_BORDER | 0x0001 /* WS_TABSTOP */, 0x0200 /* WS_EX_CLIENTEDGE */, ID_LIST);
            sref(st).chat = mk("EDIT", "", ES_MULTILINE | ES_READONLY | WS_VSCROLL | ES_AUTOVSCROLL, 0x0200, ID_CHAT);
            sref(st).input = mk("EDIT", "", ES_AUTOHSCROLL, 0, ID_INPUT);
            mk("BUTTON", "发送", 0, 0, ID_SEND);
            ShowWindow(sref(st).input, 5);

            // 输入框子类化：回车即发送
            let old = SetWindowLongPtrW(sref(st).input, GWLP_WNDPROC, input_subclass as usize as isize);
            OLD_INPUT_PROC.with(|c| *c.borrow_mut() = old);

            // 窗口内「输入面板」（加好友 / 加群）：不弹独立窗口，避免弹窗不显示把主窗禁死
            let mk_hidden = |class: &str, text: &str, style: u32, ex: u32, id: usize| -> HWND {
                let h = CreateWindowExW(
                    ex,
                    w(class).as_ptr(),
                    w(text).as_ptr(),
                    WS_CHILD | style,
                    0, 0, 10, 10,
                    hwnd,
                    id as HMENU,
                    hinst,
                    std::ptr::null_mut(),
                );
                SendMessageW(h, WM_SETFONT, font as WPARAM, 1);
                h
            };
            sref(st).p_label = mk_hidden("STATIC", "", 0, 0, ID_P_LABEL);
            sref(st).p_edit = mk_hidden("EDIT", "", ES_AUTOHSCROLL, 0x0200, ID_P_EDIT);
            sref(st).p_ok = mk_hidden("BUTTON", "确定", 0, 0, ID_P_OK);
            sref(st).p_cancel = mk_hidden("BUTTON", "取消", 0, 0, ID_P_CANCEL);
            let oldp = SetWindowLongPtrW(sref(st).p_edit, GWLP_WNDPROC, prompt_edit_proc as usize as isize);
            OLD_PEDIT_PROC.with(|c| *c.borrow_mut() = oldp);

            layout_controls(st);
            SetTimer(hwnd, TIMER_ID, 2000, None);
            refresh(st);
            0
        }
        WM_SIZE => {
            let st = state_of(hwnd);
            if !st.is_null() {
                layout_controls(st);
            }
            0
        }
        WM_TIMER => {
            if wp == TIMER_ID {
                let st = state_of(hwnd);
                if !st.is_null() {
                    refresh(st);
                }
            }
            0
        }
        WM_COMMAND => {
            let st = state_of(hwnd);
            if st.is_null() {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            let id = wp & 0xFFFF;
            let code = (wp >> 16) & 0xFFFF;
            if id == ID_MENU_ADD {
                show_qq_menu(st, 0);
                return 0;
            }
            if id == ID_MENU_MORE {
                show_qq_menu(st, 1);
                return 0;
            }
            match id {
                ID_LIST if code == 1 /* LBN_SELCHANGE */ => {
                    let idx = SendMessageW(sref(st).list, LB_GETCURSEL, 0, 0);
                    if idx >= 0 && (idx as usize) < sref(st).items.len() {
                        let it = sref(st).items[idx as usize].clone();
                        if it.kind == 3 {
                            toggle_node(st, &it.conv, &it.title);
                            return 0;
                        }
                        if it.kind == 4 {
                            if it.conv.is_empty() { return 0; }
                            show_prompt(st, 1, "附近节点 → 加好友：已填好「对方ID 空格 地址」，直接回车确定（可再补名字）");
                            SetWindowTextW(sref(st).p_edit, w(&format!("{} {}", it.conv, it.addr)).as_ptr());
                            return 0;
                        }
                        if it.conv.is_empty() { return 0; }
                        sref(st).lan_open = false;
                        sref(st).conv = it.conv.clone();
                        sref(st).conv_name = it.title.clone();
                        sref(st).conv_kind = it.kind;
                        sref(st).last_chat.clear();
                        let title = format!("FXQE — {}", clean_title(&it.title));
                        SetWindowTextW(hwnd, w(&title).as_ptr());
                        sref(st).chat_scroll = 0;
                        load_messages(st);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
                ID_TAB_F => switch_tab(st, 0),
                ID_TAB_G => switch_tab(st, 1),
                ID_TAB_D => switch_tab(st, 3),
                ID_TAB_N => switch_tab(st, 2),
                ID_LAN => {
                    sref(st).lan_open = true;
                    SetWindowTextW(hwnd, w("FXQE — 虚拟局域网").as_ptr());
                    if let Some(v) = http(sref(st).port, "GET", "/api/lan", None) { sref(st).lan = Some(v); }
                    if let Some(v) = http(sref(st).port, "GET", "/api/game", None) { sref(st).game = Some(v); }
                    layout_qq(st);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                ID_LAN_REFRESH => {
                    if let Some(v) = http(sref(st).port, "GET", "/api/lan", None) { sref(st).lan = Some(v); }
                    if let Some(v) = http(sref(st).port, "GET", "/api/game", None) { sref(st).game = Some(v); }
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                ID_GAME_START => {
                    if !sref(st).conv.is_empty() && sref(st).conv_kind == 0 {
                        let peer = sref(st).conv.clone();
                        let body = serde_json::json!({"peer": peer}).to_string();
                        match http(sref(st).port, "POST", "/api/game/start", Some(&body)) {
                            Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                                if let Some(g) = http(sref(st).port, "GET", "/api/game", None) { sref(st).game = Some(g); }
                                InvalidateRect(hwnd, std::ptr::null(), 0);
                                msgbox(st, &format!("已进入联机模式。{}", jget(&v, "note")));
                            }
                            Some(v) => msgbox(st, &format!("启动联机失败：{}", jget(&v, "error"))),
                            None => msgbox(st, "启动联机失败：连不上本机界面服务"),
                        }
                    } else {
                        show_prompt(st, 21, "一起玩游戏：输入要一起联机的好友 ID（或先点左侧选中好友，再点这个按钮）");
                    }
                }
                ID_GAME_STOP => {
                    match http(sref(st).port, "POST", "/api/game/stop", Some("{}")) {
                        Some(_) => {
                            if let Some(g) = http(sref(st).port, "GET", "/api/game", None) { sref(st).game = Some(g); }
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                            msgbox(st, "已退出联机模式");
                        }
                        None => msgbox(st, "连不上本机界面服务"),
                    }
                }
                ID_GAME_SCAN => {
                    if let Some(v) = http(sref(st).port, "POST", "/api/game/scan", Some("{}")) {
                        if let Some(g) = http(sref(st).port, "GET", "/api/game", None) { sref(st).game = Some(g); }
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                        let list = v.get("servers").and_then(|x| x.as_array()).cloned().unwrap_or_default();
                        let cand = v.get("candidates").and_then(|x| x.as_u64()).unwrap_or(0);
                        if list.is_empty() {
                            msgbox(st, &format!("扫描了 {cand} 个虚拟网候选地址，暂时没发现好友开服。\n确认已和好友点过「一起玩游戏」、双方虚拟局域网已开启（首次开启需重启 FXQE），对方开服后再扫一次。"));
                        } else {
                            let mut m = format!("扫描了 {cand} 个候选地址，发现 {} 个开服：\n", list.len());
                            for it in list.iter().take(12) {
                                m.push_str(&format!("\n· {}  {}  {}:{}/{}  （{}，{}）", jget(it, "game"), jget(it, "peer_name"), jget(it, "ip"), it.get("port").and_then(|x| x.as_u64()).unwrap_or(0), jget(it, "proto"), jget(it, "source"), jget(it, "name")));
                            }
                            msgbox(st, &m);
                        }
                    } else { msgbox(st, "扫描失败：连不上本机界面服务"); }
                }
                ID_GAME_REG => show_prompt(st, 22, "登记我开服（好友扫描可见）：填「端口 协议 游戏名」，例如：25565 tcp Minecraft（协议留空默认 tcp）"),
                ID_GAME_PARAMS => show_prompt(st, 23, "虚拟网参数（空格分隔，可只填要改的）：p2p=on udp=on tcp=on ipv6=on protocol=tcp mtu=1380 upnp=off latency=off broadcast=on p2p_only=off。默认不启用 UPnP、不转发端口；保存后重启生效"),
                ID_LAN_RENAME => {
                    let cur = sref(st).lan.as_ref().map(|v| jget(v, "name").to_string()).unwrap_or_default();
                    show_prompt(st, 18, "给本机虚拟局域网改名：输入新名称（最多 32 字），回车确定；好友那边的名称会自动更新");
                    SetWindowTextW(sref(st).p_edit, w(&cur).as_ptr());
                    SendMessageW(sref(st).p_edit, EM_SETSEL, 0, -1);
                }
                ID_LAN_TOGGLE => {
                    let cur = sref(st).lan.as_ref().and_then(|v| v.get("enabled").and_then(|x| x.as_bool()))
                        .or_else(|| http(sref(st).port, "GET", "/api/lan", None).and_then(|v| v.get("enabled").and_then(|x| x.as_bool())))
                        .unwrap_or(false);
                    let body = format!("{{\"enabled\":{}}}", if cur { "false" } else { "true" });
                    match http(sref(st).port, "POST", "/api/lan/enable", Some(&body)) {
                        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                            let now_on = v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(!cur);
                            if let Some(v2) = http(sref(st).port, "GET", "/api/lan", None) { sref(st).lan = Some(v2); }
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                            msgbox(st, &format!("虚拟局域网已{}。重启 FXQE 后生效（Windows 首次需管理员权限创建虚拟网卡）。", if now_on { "开启" } else { "关闭" }));
                        }
                        Some(v) => msgbox(st, &format!("保存失败：{}", jget(&v, "error"))),
                        None => msgbox(st, "保存失败：连不上本机界面服务"),
                    }
                }
                ID_APPUPD => check_app_update(st),
                ID_AUTOSTART => toggle_autostart(st),
                ID_ADD_F => show_prompt(st, 1, "加好友：填「对方ID 空格 地址ip:端口」，只填地址 ip:端口，或整段粘贴对方二维码 fxqe://add/..."),
                ID_ADD_G => show_prompt(st, 2, "加群：粘贴群二维码 fxqe://group/... ，或「群ID 空格 群主地址ip:端口」"),
                ID_P_OK => submit_prompt(st),
                ID_P_CANCEL => hide_prompt(st),
                ID_SYNC => do_sync(st),
                ID_COPY => copy_id(st),
                ID_NEWG => show_prompt(st, 4, "创建群聊：输入群名称，回车确定"),
                ID_HELP => show_help(st),
                ID_WEBUI => {
                    let url = format!("http://127.0.0.1:{}/", sref(st).port);
                    let r = ShellExecuteW(sref(st).hwnd, w("open").as_ptr(), w(&url).as_ptr(), std::ptr::null(), std::ptr::null(), 5);
                    if (r as isize) <= 32 {
                        msgbox(st, &format!("未找到默认浏览器。请在浏览器地址栏打开完整功能面板：\n{url}"));
                    }
                }
                ID_PUBLIC => {
                    let cur = http(sref(st).port, "GET", "/api/settings", None);
                    let on = cur.as_ref().and_then(|v| v.get("public_mesh")).and_then(|x| x.as_bool()).unwrap_or(false);
                    let addr = cur.as_ref().map(|v| jget(v, "public_addr").to_string()).unwrap_or_default();
                    show_prompt(st, 17, &format!("虚拟局域网当前：{}，虚拟地址 {}。输入 on 开启 / off 关闭，回车确定（开启后请重启 FXQE 生效；Windows 首次需管理员权限创建虚拟网卡）", if on { "开" } else { "关" }, if addr.is_empty() { "未知" } else { &addr }));
                    SetWindowTextW(sref(st).p_edit, w(if on { "off" } else { "on" }).as_ptr());
                }
                ID_ADDN => show_prompt(st, 5, "加节点：填「tcp://主机:端口 [名称]」（不写协议默认 tcp，不写端口默认 11010；可用 tcp/udp/ws/wss/quic）"),
                ID_PROBN => probe_nodes(st),
                ID_QR => show_my_qr(st),
                ID_RDV => {
                    let cur = http(sref(st).port, "GET", "/api/settings", None)
                        .map(|v| jget(&v, "rendezvous_server").to_string())
                        .unwrap_or_default();
                    show_prompt(st, 3, "汇聚服务器地址（host:port）：填好后仅凭对方网络 ID 就能加好友；留空提交 = 关闭");
                    SetWindowTextW(sref(st).p_edit, w(&cur).as_ptr());
                }
                ID_SEND => do_send(st),
                ID_MEDIA => {
                    if sref(st).conv.is_empty() {
                        msgbox(st, "先在左边选一个好友或群");
                    } else {
                        show_prompt(st, 6, "发图片/视频/表情：填本地图片或视频的完整路径（群聊会分发给在线成员）；或直接输入 emoji 当表情包发送");
                    }
                }
                ID_CALL_A => call_media(st, "audio"),
                ID_CALL_V => call_media(st, "video"),
                ID_SCREEN => call_media(st, "screen"),
                ID_CAMERA => call_media(st, "camera"),
                ID_OPENFILE => show_prompt(st, 7, "用系统默认外部程序打开收到的图片/视频：填原文件名（例如 a.png 或 clip.mp4）"),
                ID_GADMIN => show_prompt(st, 9, "群管理（当前群）：name=新群名;notice=公告;mode=A或B;words=敏感词1,敏感词2;admins=成员ID前缀1,前缀2（只写要改的项；群规则请用「群规则（任意语言 / 自定义）」）"),
                ID_GRULES => open_group_rules_prompt(st),
                ID_KICK => show_prompt(st, 10, "移出群成员：填成员网络 ID 或前几位"),
                ID_TRANSFER => show_prompt(st, 11, "转让群主：填成员网络 ID 或前几位（仅群主可操作）"),
                ID_REMOTE => { show_rd_menu(st); }
                ID_NSEARCH => show_prompt(st, 25, "🔍 全局搜索：输入关键词，回车搜索全部好友/群会话消息"),
                ID_NCAL => ncal_open(st),
                ID_NMINI => nmini_list(st),
                ID_NMTX => nmtx_open(st),
                ID_NTHREAD => nth_open(st),
                ID_RDM_CODE | ID_RDM_JOIN | ID_RDM_VIEW | ID_RDM_END => rd_menu_action(st, id),
                ID_SHARE => show_prompt(st, 13, "文件夹共享：share <本机文件夹> [ro|rw] [允许好友ID前缀,..] ｜ shares ｜ del <共享ID> ｜ list <好友> ｜ ls <好友> <共享ID> [路径] ｜ get <好友> <共享ID> <远程路径> ｜ put <好友> <共享ID> <远程目录> <本地文件> ｜ mkdir/rm/mv ｜ mount <好友> <共享ID>（挂载到本地盘符）｜ mounts ｜ sync <挂载ID> ｜ unmount <挂载ID>"),
                ID_FILES => open_files_window(st),
                ID_MEMBERS => members_cmd(st),
                ID_GROUPQR => group_qr_cmd(st),
                ID_AVATAR => pick_avatar_file(st),
                ID_AVATAR_CLEAR => {
                    match http(sref(st).port, "POST", "/api/avatar/clear", Some("{}")) {
                        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                            sref(st).my_avatar.clear();
                            sref(st).my_avatar_hash.clear();
                            let h = LoadIconW(std::ptr::null_mut(), 32512 as *const u16);
                            if !h.is_null() { SendMessageW(sref(st).hwnd, WM_SETICON, 0, h as isize); SendMessageW(sref(st).hwnd, WM_SETICON, 1, h as isize); }
                            refresh(st);
                            msgbox(st, "已清除头像，恢复默认「FX」图标。");
                        }
                        Some(v) => msgbox(st, &format!("清除失败：{}", jget(&v, "error"))),
                        None => msgbox(st, "清除失败：连不上本机界面服务"),
                    }
                }
                ID_NICK => {
                    let cur = http(sref(st).port, "GET", "/api/me", None).map(|v| jget(&v, "name").to_string()).unwrap_or_default();
                    show_prompt(st, 16, "修改我的昵称：别人看到的名字（最多 24 字），回车保存");
                    SetWindowTextW(sref(st).p_edit, w(&cur).as_ptr());
                }
                ID_SENDFILE => send_file_dialog(st),
                ID_INVITE => {
                    match http(sref(st).port, "POST", "/api/invite/create", Some("{}")) {
                        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                            let qr = jget(&v, "qr").to_string();
                            copy_text_clip(st, &qr);
                            show_qr_any(st, &qr, "FXQE — 一次性邀请码（1 小时、用一次失效，已复制）", &qr);
                        }
                        Some(v) => msgbox(st, &format!("生成邀请失败：{}", jget(&v, "error"))),
                        None => msgbox(st, "生成邀请失败：连不上本机界面服务"),
                    }
                }
                ID_INVITEG => {
                    let (kind, conv, friends) = { let r = sref(st); (r.conv_kind, r.conv.clone(), r.friends.clone()) };
                    if conv.is_empty() || kind != 2 { msgbox(st, "先在左边选一个群聊"); return 0; }
                    let members = http(sref(st).port, "GET", &format!("/api/groups/members?group={}", url_enc(&conv)), None)
                        .and_then(|v| v.get("members").and_then(|x| x.as_array()).cloned()).unwrap_or_default();
                    let ids: Vec<String> = members.iter().filter_map(|m| m.get("peer_id").and_then(|x| x.as_str()).map(|x| x.to_string())).collect();
                    let cands: Vec<_> = friends.iter().filter(|f| !ids.contains(&f.peer_id)).collect();
                    if cands.is_empty() { msgbox(st, "没有可拉进群的好友（所有好友都已在群里，或还没有加好友）。"); return 0; }
                    let mut list = String::from("可拉进群的好友（填 ID 前几位或完整 ID，多个用逗号分隔）：\n");
                    for f in &cands {
                        list.push_str(&format!("· {}  {}  {}\n", f.name, f.peer_id.chars().take(8).collect::<String>(), if f.online { "在线" } else { "离线" }));
                    }
                    msgbox(st, &list);
                    show_prompt(st, 14, "拉好友进群：填上面列出的好友 ID 前缀或完整 ID（多个用逗号分隔），回车确定");
                }
                ID_CALLSET => {
                    let s0 = http(sref(st).port, "GET", "/api/settings", None);
                    let getv = |k: &str| s0.as_ref().map(|v| jget(v, k).to_string()).unwrap_or_default();
                    let cur = format!("player={};capture={};screen={}", getv("call_player"), getv("call_capture"), getv("screen_capture"));
                    show_prompt(st, 8, "外部程序设置（key=value; 多项用分号隔开；留空项=用默认 ffmpeg/ffplay）。player=接收播放命令，capture=音视频采集命令，screen=看屏采集命令");
                    SetWindowTextW(sref(st).p_edit, w(&cur).as_ptr());
                }
                _ => {}
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_qq(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            let st = state_of(hwnd);
            if !st.is_null() {
                let x = (lp & 0xFFFF) as i32;
                let y = ((lp >> 16) & 0xFFFF) as i32;
                qq_click(st, x, y);
            }
            0
        }
        WM_MOUSEWHEEL => {
            let st = state_of(hwnd);
            if !st.is_null() {
                let delta = (((wp >> 16) & 0xFFFF) as i16) as i32;
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                ScreenToClient(hwnd, &mut pt);
                let s0 = &mut *st;
                if pt.x > 68 && pt.x < 340 {
                    let step = (delta / 120) * 3;
                    if step < 0 { s0.list_scroll = s0.list_scroll.saturating_add((-step) as usize); }
                    else { s0.list_scroll = s0.list_scroll.saturating_sub(step as usize); }
                    layout_qq(st);
                } else {
                    s0.chat_scroll = (s0.chat_scroll + (delta / 120) * 64).clamp(0, s0.chat_max_scroll.max(0));
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wp as *mut c_void;
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, rgb(36, 42, 56));
            GetStockObject(0) as LRESULT
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

thread_local! {
    static OLD_INPUT_PROC: RefCell<isize> = const { RefCell::new(0) };
}

thread_local! {
    static OLD_PEDIT_PROC: RefCell<isize> = const { RefCell::new(0) };
    static MAIN_STATE: RefCell<*mut State> = const { RefCell::new(std::ptr::null_mut()) };
}

/// 面板输入框子类：回车 = 点「确定」
unsafe extern "system" fn prompt_edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN && wp == 0x0D {
        let parent = GetParent(hwnd);
        if !parent.is_null() {
            PostMessageW(parent, WM_COMMAND, ID_P_OK, 0);
        }
        return 0;
    }
    if msg == WM_CHAR && wp == 0x0D {
        return 0;
    }
    let old = OLD_PEDIT_PROC.with(|c| *c.borrow());
    CallWindowProcW(old, hwnd, msg, wp, lp)
}

/// 输入框子类过程：Enter 键 → 给主窗口发一条「点了发送按钮」的消息
unsafe extern "system" fn input_subclass(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN && wp == 0x0D {
        let parent = GetParent(hwnd);
        if !parent.is_null() {
            PostMessageW(parent, WM_COMMAND, (0u16 as usize) << 16 | ID_SEND, 0);
        }
        return 0;
    }
    if msg == WM_CHAR && wp == 0x0D {
        return 0; // 不要「叮」一声
    }
    let old = OLD_INPUT_PROC.with(|c| *c.borrow());
    CallWindowProcW(old, hwnd, msg, wp, lp)
}

const SB_W: i32 = 68;
const LIST_W: i32 = 272;
const CHAT_X: i32 = 340;
const HEAD_H: i32 = 64;
const LIST_TOP: i32 = 76;
const ROW_H: i32 = 66;

fn prompt_card_rect(cw: i32, ch: i32) -> RECT {
    let chat_w = (cw - CHAT_X).max(200);
    let pw = (chat_w - 80).clamp(320, 520).min((cw - 40).max(240));
    let px = CHAT_X + (chat_w - pw) / 2;
    let py = (HEAD_H + 70).min((ch - 250).max(20));
    RECT { left: px, top: py, right: px + pw, bottom: py + 204 }
}

unsafe fn layout_qq(st: *mut State) {
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    GetClientRect(sref(st).hwnd, &mut rc);
    let cw = rc.right.max(720);
    let ch = rc.bottom.max(520);
    let composer_top = ch - 136;
    let mut hits: Vec<(RECT, usize)> = Vec::new();
    let mut add = |l: i32, t: i32, r: i32, b: i32, id: usize| {
        hits.push((RECT { left: l, top: t, right: r, bottom: b }, id));
    };
    // 左侧导航
    let nav = [ID_TAB_F, ID_TAB_G, ID_TAB_D, ID_TAB_N, ID_FILES, ID_REMOTE, ID_LAN];
    for (i, id) in nav.iter().enumerate() {
        let y = 84 + i as i32 * 64;
        if y + 56 < ch - 80 { add(8, y, SB_W - 8, y + 56, *id); }
    }
    add(8, ch - 62, SB_W - 8, ch - 22, ID_HELP);
    // 列表头「＋」
    add(CHAT_X - 44, 16, CHAT_X - 14, 46, ID_MENU_ADD);
    // 聊天区右上角操作（虚拟网页面隐藏聊天头部/工具条命中区，避免误触）
    if !sref(st).lan_open {
        let mut ax = cw - 16;
        for (id, ww) in [(ID_MENU_MORE, 62i32), (ID_FILES, 62), (ID_QR, 72), (ID_SYNC, 62)] {
            ax -= ww;
            add(ax, 16, ax + ww - 6, 48, id);
            ax -= 4;
        }
        // 输入区工具条
        let mut bx = CHAT_X + 16;
        for (id, ww) in [(ID_MEDIA, 90i32), (ID_SENDFILE, 56), (ID_CALL_A, 56), (ID_CALL_V, 56), (ID_SCREEN, 56), (ID_REMOTE, 56), (ID_OPENFILE, 84)] {
            add(bx, composer_top + 8, bx + ww - 6, composer_top + 36, id);
            bx += ww;
        }
        // 发送按钮
        add(cw - 98, ch - 54, cw - 18, ch - 14, ID_SEND);
    }
    sref(st).hits = hits;
    // 虚拟网页面按钮
    let mut lan_hits: Vec<(RECT, usize)> = Vec::new();
    if sref(st).lan_open {
        let mut lx = CHAT_X + 24;
        for (id, ww) in [(ID_LAN_RENAME, 78i32), (ID_LAN_TOGGLE, 118), (ID_LAN_REFRESH, 78)] {
            lan_hits.push((RECT { left: lx, top: 238, right: lx + ww, bottom: 270 }, id));
            lx += ww + 10;
        }
        let mut gx = CHAT_X + 24;
        for (id, ww) in [(ID_GAME_START, 104i32), (ID_GAME_SCAN, 88), (ID_GAME_REG, 88), (ID_GAME_PARAMS, 96), (ID_GAME_STOP, 88)] {
            lan_hits.push((RECT { left: gx, top: 278, right: gx + ww, bottom: 310 }, id));
            gx += ww + 8;
        }
    }
    sref(st).lan_hits = lan_hits;

    // 会话行
    let avail = (ch - LIST_TOP - 8).max(ROW_H);
    let max_rows = (avail / ROW_H).max(1) as usize;
    let n = sref(st).items.len();
    let max_scroll = n.saturating_sub(max_rows);
    if sref(st).list_scroll > max_scroll { sref(st).list_scroll = max_scroll; }
    let mut rows: Vec<(RECT, usize)> = Vec::new();
    for i in 0..max_rows {
        let idx = sref(st).list_scroll + i;
        if idx >= n { break; }
        let y = LIST_TOP + i as i32 * ROW_H;
        rows.push((RECT { left: SB_W, top: y, right: SB_W + LIST_W, bottom: y + ROW_H }, idx));
    }
    sref(st).rows = rows;

    // 原生输入框：摆在右下输入区
    let ix = CHAT_X + 16;
    let iy = composer_top + 42;
    let iw = (cw - 108 - ix).max(120);
    let ih = (ch - 14 - iy).max(30);
    if !sref(st).input.is_null() {
        if sref(st).lan_open {
            MoveWindow(sref(st).input, -4000, 0, 10, 10, 1);
        } else {
            MoveWindow(sref(st).input, ix + 10, iy + 6, iw - 20, ih - 12, 1);
        }
    }
    // 面板（加好友 / 改昵称等）：居中卡片
    if sref(st).prompt_kind != 0 {
        let pr = prompt_card_rect(cw, ch);
        let pw = pr.right - pr.left;
        MoveWindow(sref(st).p_label, pr.left + 20, pr.top + 28, pw - 40, 58, 1);
        MoveWindow(sref(st).p_edit, pr.left + 20, pr.top + 98, pw - 40, 30, 1);
        MoveWindow(sref(st).p_ok, pr.left + pw - 180, pr.top + 150, 76, 32, 1);
        MoveWindow(sref(st).p_cancel, pr.left + pw - 94, pr.top + 150, 76, 32, 1);
    }
}

unsafe fn layout_controls(st: *mut State) {
    layout_qq(st);
}

unsafe fn fill_rect(hdc: *mut c_void, l: i32, t: i32, r: i32, b: i32, color: u32) {
    if r <= l || b <= t { return; }
    let br = CreateSolidBrush(color);
    let rc = RECT { left: l, top: t, right: r, bottom: b };
    FillRect(hdc, &rc, br);
    DeleteObject(br as HGDIOBJ);
}

unsafe fn round_box(hdc: *mut c_void, l: i32, t: i32, r: i32, b: i32, rad: i32, fill: u32, border: u32) {
    if r <= l || b <= t { return; }
    let br = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, border);
    let old_pen = SelectObject(hdc, pen);
    let old_br = SelectObject(hdc, br);
    RoundRect(hdc, l, t, r, b, rad, rad);
    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
    DeleteObject(pen);
    DeleteObject(br as HGDIOBJ);
}

unsafe fn fill_circle(hdc: *mut c_void, l: i32, t: i32, r: i32, b: i32, fill: u32) {
    let br = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, fill);
    let old_pen = SelectObject(hdc, pen);
    let old_br = SelectObject(hdc, br);
    Ellipse(hdc, l, t, r, b);
    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
    DeleteObject(pen);
    DeleteObject(br as HGDIOBJ);
}

unsafe fn draw_text(hdc: *mut c_void, text: &str, rc: RECT, fmt: u32, color: u32, font: HFONT) -> i32 {
    let mut r = rc;
    let old_font = SelectObject(hdc, font as HGDIOBJ);
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT);
    let wt = w(text);
    let h = DrawTextW(hdc, wt.as_ptr(), -1, &mut r, fmt);
    SelectObject(hdc, old_font);
    h
}

/// QQ 风格圆角头像：有 BMP 就画图，否则用色块 + 首字兜底
unsafe fn draw_avatar(hdc: *mut c_void, l: i32, t: i32, r: i32, b: i32, bytes: Option<&[u8]>, bg: u32, txt: &str, font: HFONT, circle: bool) {
    if let Some(bs) = bytes {
        let rad = if circle { (r - l) / 2 } else { 10 };
        if !bs.is_empty() && draw_bmp_round(hdc, l, t, r, b, bs, rad) { return; }
    }
    if circle { fill_circle(hdc, l, t, r, b, bg); }
    else { round_box(hdc, l, t, r, b, 10, bg, bg); }
    let rc = RECT { left: l, top: t, right: r, bottom: b };
    draw_text(hdc, txt, rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE, 0x00FF_FFFF, font);
}

fn clean_title(t: &str) -> String {
    t.trim_start_matches(|c: char| c == '●' || c == '○' || c == '✓' || c == '✗' || c.is_whitespace()).to_string()
}

fn clean_preview(t: &str) -> String {
    let one: String = t.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    let mut out: String = one.chars().take(30).collect();
    if one.chars().count() > 30 { out.push('…'); }
    out
}

fn hit_rect(st: &State, id: usize) -> Option<RECT> {
    st.hits.iter().find(|(_, i)| *i == id).map(|(r, _)| RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
}

fn hit_label(id: usize) -> &'static str {
    match id {
        ID_TAB_F => "消息", ID_TAB_G => "群聊", ID_TAB_D => "附近", ID_TAB_N => "节点",
        ID_FILES => "文件", ID_REMOTE => "远控", ID_HELP => "帮助", ID_LAN => "虚拟网",
        ID_LAN_RENAME => "改名", ID_LAN_TOGGLE => "开关", ID_LAN_REFRESH => "刷新",
        ID_GAME_START => "一起玩游戏", ID_GAME_SCAN => "扫描开服", ID_GAME_REG => "登记开服", ID_GAME_PARAMS => "虚拟网参数", ID_GAME_STOP => "退出联机",
        ID_SYNC => "同步", ID_QR => "二维码", ID_MENU_MORE => "更多", ID_MENU_ADD => "＋",
        ID_MEDIA => "图片/表情", ID_SENDFILE => "文件", ID_CALL_A => "语音", ID_CALL_V => "视频",
        ID_SCREEN => "看屏", ID_OPENFILE => "打开文件",
        _ => "",
    }
}

unsafe fn paint_qq(hwnd: HWND) {
    let st = state_of(hwnd);
    if st.is_null() { return; }
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    GetClientRect(hwnd, &mut rc);
    let cw = rc.right.max(1);
    let ch = rc.bottom.max(1);
    let mdc = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, cw, ch);
    let old_bmp = SelectObject(mdc, bmp);

    let s = &mut *st;
    let freg = s.font;
    let fbold = s.font_bold;
    let fsmall = s.font_small;
    let ftitle = s.font_title;
    let composer_top = ch - 136;
    let chat_w = cw - CHAT_X;
    let my_av_owned = s.my_avatar.clone();
    let my_av: Option<&[u8]> = if my_av_owned.is_empty() { None } else { Some(my_av_owned.as_slice()) };

    // 底色
    fill_rect(mdc, 0, 0, cw, ch, rgb(244, 247, 252));

    // ---------------- 左侧蓝条 ----------------
    fill_rect(mdc, 0, 0, SB_W, ch, rgb(37, 99, 235));
    fill_rect(mdc, 0, 0, SB_W, 64, rgb(29, 78, 216));
    if !draw_bmp_round(mdc, 14, 10, 54, 50, &my_av_owned, 12) {
        round_box(mdc, 16, 12, 52, 48, 12, rgb(255, 255, 255), rgb(255, 255, 255));
        draw_text(mdc, "FX", RECT { left: 16, top: 12, right: 52, bottom: 48 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(37, 99, 235), fbold);
    }
    let tab = s.tab;
    for i in 0..7 {
        let id = [ID_TAB_F, ID_TAB_G, ID_TAB_D, ID_TAB_N, ID_FILES, ID_REMOTE, ID_LAN][i];
        let y = 84 + i as i32 * 64;
        if y + 56 >= ch - 80 { continue; }
        let lan_open = s.lan_open;
        let active = (id == ID_TAB_F && tab == 0 && !lan_open)
            || (id == ID_TAB_G && tab == 1 && !lan_open)
            || (id == ID_TAB_D && tab == 3 && !lan_open)
            || (id == ID_TAB_N && tab == 2 && !lan_open)
            || (id == ID_LAN && lan_open);
        if active {
            round_box(mdc, 8, y, SB_W - 8, y + 56, 14, rgb(255, 255, 255), rgb(255, 255, 255));
        }
        draw_text(mdc, hit_label(id), RECT { left: 8, top: y, right: SB_W - 8, bottom: y + 56 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            if active { rgb(37, 99, 235) } else { rgb(214, 228, 255) }, freg);
    }
    draw_text(mdc, "帮助", RECT { left: 8, top: ch - 62, right: SB_W - 8, bottom: ch - 22 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(214, 228, 255), fsmall);

    // ---------------- 会话列表 ----------------
    fill_rect(mdc, SB_W, 0, CHAT_X, ch, rgb(244, 247, 252));
    let list_title = match tab { 0 => "消息", 1 => "群聊", 3 => "附近", _ => "节点" };
    draw_text(mdc, list_title, RECT { left: SB_W + 18, top: 10, right: CHAT_X - 50, bottom: 40 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE, rgb(20, 27, 41), ftitle);
    let short_id: String = s.peer_id.chars().take(10).collect();
    draw_text(mdc, &format!("我的 ID  {}…", short_id), RECT { left: SB_W + 18, top: 38, right: CHAT_X - 50, bottom: 58 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE, rgb(138, 146, 162), fsmall);
    if let Some(r) = hit_rect(s, ID_MENU_ADD) {
        fill_circle(mdc, r.left + 2, r.top + 2, r.right - 2, r.bottom - 2, rgb(37, 99, 235));
        draw_text(mdc, "＋", r, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(255, 255, 255), fbold);
    }
    fill_rect(mdc, SB_W, 62, CHAT_X, 63, rgb(228, 233, 242));

    if s.items.is_empty() {
        draw_text(mdc, "暂无会话\n点右上角 ＋ 加好友或群", RECT { left: SB_W + 20, top: 100, right: CHAT_X - 20, bottom: 180 }, DT_CENTER | DT_WORDBREAK, rgb(140, 148, 164), fsmall);
    }
    let rows: Vec<(RECT, usize)> = s.rows.iter().map(|(r, i)| (RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }, *i)).collect();
    for (r, idx) in rows {
        let it = s.items[idx].clone();
        let selected = !s.conv.is_empty() && it.conv == s.conv;
        if selected {
            fill_rect(mdc, r.left, r.top, r.right, r.bottom, rgb(222, 232, 255));
            fill_rect(mdc, r.left, r.top, r.left + 3, r.bottom, rgb(37, 99, 235));
        }
        let av_color = hash_color(if it.conv.is_empty() { &it.title } else { &it.conv });
        let ax = r.left + 14; let ay = r.top + 13;
        let fav = if it.kind == 1 { s.friend_avatars.get(&it.conv).map(|(_, b)| b.clone()) } else { None };
        let nm = clean_title(&it.title);
        let initial = nm.chars().next().map(|c| c.to_string()).unwrap_or_else(|| "?".into());
        draw_avatar(mdc, ax, ay, ax + 40, ay + 40, fav.as_deref(), av_color, &initial, fbold, false);
        let preview = s.chats.get(&it.conv).cloned().unwrap_or_default();
        let sub = if !preview.last.is_empty() { clean_preview(&preview.last) }
            else if it.kind == 2 { "群聊".into() } else if !it.addr.is_empty() { it.addr.clone() } else { "点击右侧按钮操作".into() };
        let time_s = if preview.last_ts > 0 { hhmm(preview.last_ts) } else { String::new() };
        let title_right = r.right - if time_s.is_empty() { 12 } else { 56 };
        draw_text(mdc, &nm, RECT { left: ax + 52, top: r.top + 9, right: title_right, bottom: r.top + 31 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS, rgb(26, 32, 46), if selected { fbold } else { freg });
        if !time_s.is_empty() {
            draw_text(mdc, &time_s, RECT { left: r.right - 54, top: r.top + 10, right: r.right - 10, bottom: r.top + 28 }, DT_RIGHT | DT_VCENTER | DT_SINGLELINE, rgb(148, 156, 172), fsmall);
        }
        draw_text(mdc, &sub, RECT { left: ax + 52, top: r.top + 33, right: r.right - 30, bottom: r.top + 55 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS, rgb(130, 138, 154), fsmall);
        // 在线状态点 / 群标记
        if it.kind == 1 {
            let online = s.friends.iter().find(|f| f.peer_id == it.conv).map(|f| f.online).unwrap_or(false);
            fill_circle(mdc, ax + 30, ay + 30, ax + 40, ay + 40, rgb(244, 247, 252));
            fill_circle(mdc, ax + 32, ay + 32, ax + 38, ay + 38, if online { rgb(52, 199, 89) } else { rgb(176, 182, 194) });
        }
        if preview.unread > 0 {
            let u = preview.unread.min(99);
            let label = if u >= 99 { "99+".to_string() } else { u.to_string() };
            fill_circle(mdc, r.right - 34, r.top + 34, r.right - 12, r.top + 56, rgb(250, 81, 81));
            draw_text(mdc, &label, RECT { left: r.right - 34, top: r.top + 34, right: r.right - 12, bottom: r.top + 56 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(255, 255, 255), fsmall);
        }
        fill_rect(mdc, ax + 52, r.bottom - 1, r.right - 12, r.bottom, rgb(236, 239, 246));
    }

    // ---------------- 聊天区背景 ----------------
    fill_rect(mdc, CHAT_X, HEAD_H, cw, composer_top, rgb(244, 246, 250));

    // 消息列表（带裁剪，避免溢出到标题栏/输入区）
    let saved = SaveDC(mdc);
    IntersectClipRect(mdc, CHAT_X, HEAD_H, cw, composer_top);
    if s.conv.is_empty() {
        draw_text(mdc, "FXQE", RECT { left: CHAT_X, top: HEAD_H + 180, right: cw, bottom: HEAD_H + 240 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(210, 216, 228), ftitle);
        draw_text(mdc, "从左侧选择一个会话开始聊天\n加好友 / 加群：点左上角「＋」", RECT { left: CHAT_X, top: HEAD_H + 244, right: cw, bottom: HEAD_H + 310 }, DT_CENTER | DT_WORDBREAK, rgb(146, 154, 170), freg);
    } else if s.msgs.is_empty() {
        draw_text(mdc, "还没有消息，在下面输入框发一句吧", RECT { left: CHAT_X, top: HEAD_H + 160, right: cw, bottom: HEAD_H + 200 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(150, 158, 174), freg);
    } else {
        let maxw = ((chat_w * 2) / 3).clamp(160, 520);
        // 先量总高度
        let mut total = 0i32;
        let mut prev_ts = -9999i64;
        for m in &s.msgs {
            let show_time = (m.ts - prev_ts).abs() > 300;
            if show_time { total += 24; prev_ts = m.ts; }
            let wt = w(&m.text);
            let mut tr = RECT { left: 0, top: 0, right: maxw, bottom: 0 };
            let of = SelectObject(mdc, freg as HGDIOBJ);
            let th = DrawTextW(mdc, wt.as_ptr(), -1, &mut tr, DT_WORDBREAK | DT_CALCRECT).max(17);
            SelectObject(mdc, of);
            let tw = tr.right.clamp(28, maxw);
            let mut bh = th + 18;
            if s.conv_kind == 2 && !m.mine { bh += 17; }
            total += bh + 10;
        }
        let vis_h = composer_top - HEAD_H;
        let offset = (total - vis_h + 16).max(0);
        s.chat_max_scroll = offset;
        if s.chat_scroll > offset { s.chat_scroll = offset; }
        let mut y = HEAD_H + 12 - offset + s.chat_scroll;
        let mut prev_ts = -9999i64;
        for m in &s.msgs {
            let show_time = (m.ts - prev_ts).abs() > 300;
            if show_time {
                draw_text(mdc, &hhmm(m.ts), RECT { left: CHAT_X, top: y, right: cw, bottom: y + 20 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(150, 158, 174), fsmall);
                y += 24; prev_ts = m.ts;
            }
            let wt = w(&m.text);
            let mut tr = RECT { left: 0, top: 0, right: maxw, bottom: 0 };
            let of = SelectObject(mdc, freg as HGDIOBJ);
            let th = DrawTextW(mdc, wt.as_ptr(), -1, &mut tr, DT_WORDBREAK | DT_CALCRECT).max(17);
            SelectObject(mdc, of);
            let tw = tr.right.clamp(28, maxw);
            let bw = tw + 24;
            let mut bh = th + 18;
            let mut by = y;
            if s.conv_kind == 2 && !m.mine {
                draw_text(mdc, &m.name, RECT { left: CHAT_X + 58, top: y, right: cw - 60, bottom: y + 17 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE, rgb(126, 134, 150), fsmall);
                by += 17;
            }
            if m.mine {
                let bx1 = cw - 56;
                let bx0 = bx1 - bw;
                draw_avatar(mdc, cw - 42, by - 2, cw - 14, by + 26, my_av, rgb(37, 99, 235), "我", fsmall, true);
                round_box(mdc, bx0, by, bx1, by + bh, 14, rgb(37, 99, 235), rgb(37, 99, 235));
                draw_text(mdc, &m.text, RECT { left: bx0 + 12, top: by + 8, right: bx1 - 12, bottom: by + bh - 8 }, DT_LEFT | DT_WORDBREAK, rgb(255, 255, 255), freg);
            } else {
                let bx0 = CHAT_X + 56;
                let bx1 = bx0 + bw;
                let ac = hash_color(&m.sender);
                let oav = s.friend_avatars.get(&m.sender).map(|(_, b)| b.as_slice());
                let ini = m.name.chars().next().map(|c| c.to_string()).unwrap_or_else(|| "?".into());
                draw_avatar(mdc, CHAT_X + 16, by - 2, CHAT_X + 44, by + 26, oav, ac, &ini, fsmall, true);
                round_box(mdc, bx0, by, bx1, by + bh, 14, rgb(255, 255, 255), rgb(224, 229, 239));
                draw_text(mdc, &m.text, RECT { left: bx0 + 12, top: by + 8, right: bx1 - 12, bottom: by + bh - 8 }, DT_LEFT | DT_WORDBREAK, rgb(30, 36, 50), freg);
            }
            y = by + bh + 10;
        }
    }
    RestoreDC(mdc, saved);

    // ---------------- 聊天头部 ----------------
    fill_rect(mdc, CHAT_X, 0, cw, HEAD_H, rgb(255, 255, 255));
    fill_rect(mdc, CHAT_X, HEAD_H - 1, cw, HEAD_H, rgb(230, 234, 242));
    if !s.conv.is_empty() {
        let nm = clean_title(&s.conv_name);
        let av_color = hash_color(&s.conv);
        let cav = if s.conv_kind == 1 { s.friend_avatars.get(&s.conv).map(|(_, b)| b.clone()) } else { None };
        let ini = nm.chars().next().map(|c| c.to_string()).unwrap_or_else(|| "?".into());
        draw_avatar(mdc, CHAT_X + 16, 13, CHAT_X + 54, 51, cav.as_deref(), av_color, &ini, fbold, false);
        draw_text(mdc, &nm, RECT { left: CHAT_X + 66, top: 8, right: cw - 320, bottom: 32 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS, rgb(20, 27, 41), fbold);
        let status = if s.conv_kind == 2 {
            "群聊 · 端到端加密".to_string()
        } else {
            let online = s.friends.iter().find(|f| f.peer_id == s.conv).map(|f| f.online).unwrap_or(false);
            if online { "在线 · 端到端加密".to_string() } else { "离线 · 端到端加密（消息会自动同步）".to_string() }
        };
        let scol = if s.conv_kind == 2 || s.friends.iter().find(|f| f.peer_id == s.conv).map(|f| f.online).unwrap_or(false) { rgb(46, 168, 96) } else { rgb(148, 156, 172) };
        draw_text(mdc, &status, RECT { left: CHAT_X + 66, top: 33, right: cw - 320, bottom: 55 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE, scol, fsmall);
    } else {
        draw_text(mdc, "FXQE", RECT { left: CHAT_X + 18, top: 8, right: cw - 320, bottom: 36 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE, rgb(20, 27, 41), ftitle);
        draw_text(mdc, "QQ 风格原生窗口 · 端到端加密聊天 / 远控 / 文件", RECT { left: CHAT_X + 18, top: 36, right: cw - 320, bottom: 56 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE, rgb(138, 146, 162), fsmall);
    }
    // 头部按钮
    let mut hdr_btns: Vec<(RECT, usize)> = Vec::new();
    for (r, id) in s.hits.iter() {
        if r.top >= 10 && r.bottom <= 56 && r.left >= CHAT_X { hdr_btns.push((RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }, *id)); }
    }
    for (r, id) in hdr_btns {
        round_box(mdc, r.left, r.top + 3, r.right, r.bottom - 3, 10, rgb(240, 244, 251), rgb(230, 235, 245));
        draw_text(mdc, hit_label(id), r, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(64, 82, 118), fsmall);
    }

    // ---------------- 输入区 ----------------
    fill_rect(mdc, CHAT_X, composer_top, cw, ch, rgb(250, 251, 253));
    fill_rect(mdc, CHAT_X, composer_top, cw, composer_top + 1, rgb(229, 233, 241));
    let mut tool_btns: Vec<(RECT, usize)> = Vec::new();
    for (r, id) in s.hits.iter() {
        if r.top >= composer_top && r.bottom <= composer_top + 42 && *id != ID_SEND {
            tool_btns.push((RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }, *id));
        }
    }
    for (r, id) in tool_btns {
        draw_text(mdc, hit_label(id), r, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(84, 100, 132), fsmall);
    }
    let (ix, iy, iw, ih) = (CHAT_X + 16, composer_top + 42, (cw - 108 - (CHAT_X + 16)).max(120), (ch - 14 - (composer_top + 42)).max(30));
    round_box(mdc, ix, iy, ix + iw, iy + ih, 10, rgb(255, 255, 255), rgb(208, 218, 234));
    if let Some(r) = hit_rect(s, ID_SEND) {
        round_box(mdc, r.left, r.top, r.right, r.bottom, 12, rgb(37, 99, 235), rgb(37, 99, 235));
        draw_text(mdc, "发送", r, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(255, 255, 255), fbold);
    }

    // ---------------- 虚拟局域网页面 ----------------
    if s.lan_open {
        paint_lan_page(mdc, cw, ch, s);
    }

    // ---------------- 输入面板卡片 ----------------
    if s.prompt_kind != 0 {
        let pr = prompt_card_rect(cw, ch);
        round_box(mdc, pr.left + 4, pr.top + 5, pr.right + 4, pr.bottom + 5, 18, rgb(224, 228, 237), rgb(224, 228, 237));
        round_box(mdc, pr.left, pr.top, pr.right, pr.bottom, 18, rgb(255, 255, 255), rgb(190, 204, 230));
        fill_rect(mdc, pr.left + 20, pr.top + 88, pr.right - 20, pr.top + 89, rgb(232, 236, 244));
        draw_text(mdc, "FXQE 操作", RECT { left: pr.left + 20, top: pr.top + 4, right: pr.right - 20, bottom: pr.top + 19 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE, rgb(130, 140, 160), fsmall);
    }

    BitBlt(hdc, 0, 0, cw, ch, mdc, 0, 0, SRCCOPY);
    SelectObject(mdc, old_bmp);
    DeleteObject(bmp as HGDIOBJ);
    DeleteDC(mdc);
    EndPaint(hwnd, &ps);
}

/// 虚拟局域网页面：只展示脱敏信息（名称 / 虚拟 IP / 网络标识 / 成员 / 加密保存的好友网络），不显示密钥
unsafe fn paint_lan_page(hdc: *mut c_void, cw: i32, ch: i32, s: &State) {
    let freg = s.font;
    let fbold = s.font_bold;
    let fsmall = s.font_small;
    let ftitle = s.font_title;
    fill_rect(hdc, CHAT_X, 0, cw, ch, rgb(244, 246, 250));
    // 顶栏
    fill_rect(hdc, CHAT_X, 0, cw, HEAD_H, rgb(255, 255, 255));
    fill_rect(hdc, CHAT_X, HEAD_H - 1, cw, HEAD_H, rgb(230, 234, 242));
    draw_text(hdc, "虚拟局域网", RECT { left: CHAT_X + 18, top: 8, right: cw - 180, bottom: 36 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE, rgb(20, 27, 41), ftitle);
    draw_text(hdc, "每台电脑自己的 EasyTier 网络 · 加好友自动交换并同时组网 · 密钥用本机私钥加密保存", RECT { left: CHAT_X + 18, top: 36, right: cw - 180, bottom: 56 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE, rgb(138, 146, 162), fsmall);
    round_box(hdc, cw - 150, 20, cw - 20, 46, 12, rgb(235, 244, 255), rgb(210, 226, 250));
    draw_text(hdc, "内置 EasyTier", RECT { left: cw - 150, top: 20, right: cw - 20, bottom: 46 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(37, 99, 235), fsmall);

    let Some(v) = s.lan.as_ref() else {
        draw_text(hdc, "正在读取虚拟局域网信息…", RECT { left: CHAT_X, top: 140, right: cw, bottom: 180 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(140, 148, 164), freg);
        return;
    };
    if v.get("ok").and_then(|x| x.as_bool()) == Some(false) {
        draw_text(hdc, "读取失败：本机界面服务未响应", RECT { left: CHAT_X, top: 140, right: cw, bottom: 180 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(200, 70, 70), freg);
        return;
    }
    // ---------- 我的虚拟局域网 ----------
    let x1 = CHAT_X + 20;
    let x2 = cw - 20;
    let y1 = 80;
    let y2 = 392;
    round_box(hdc, x1, y1, x2, y2, 16, rgb(255, 255, 255), rgb(224, 230, 242));
    let name = jget(v, "name");
    let enabled = v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false);
    let addr = jget(v, "addr");
    let network = jget(v, "network");
    let configured = v.get("configured").and_then(|x| x.as_bool()).unwrap_or(false);
    draw_text(hdc, if name.is_empty() { "我的虚拟局域网" } else { name }, RECT { left: x1 + 20, top: y1 + 12, right: x2 - 150, bottom: y1 + 44 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS, rgb(20, 27, 41), ftitle);
    let (st_txt, st_bg, st_fg) = if !configured {
        ("未配置", rgb(244, 244, 248), rgb(130, 138, 154))
    } else if enabled {
        ("已开启", rgb(226, 247, 233), rgb(36, 153, 84))
    } else {
        ("已关闭", rgb(240, 242, 247), rgb(120, 128, 144))
    };
    round_box(hdc, x2 - 118, y1 + 14, x2 - 20, y1 + 42, 14, st_bg, st_bg);
    draw_text(hdc, st_txt, RECT { left: x2 - 118, top: y1 + 14, right: x2 - 20, bottom: y1 + 42 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, st_fg, fsmall);

    let line1 = format!("虚拟 IP  {}    网络标识  {}", if addr.is_empty() { "未分配" } else { addr }, if network.is_empty() { "未生成" } else { network });
    draw_text(hdc, &line1, RECT { left: x1 + 20, top: y1 + 50, right: x2 - 20, bottom: y1 + 72 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS, rgb(52, 62, 82), freg);
    draw_text(hdc, "网络密钥   ●●●●●●●● 已用本机私钥加密保存（界面不显示明文，别人拿到数据文件也读不出）", RECT { left: x1 + 20, top: y1 + 76, right: x2 - 20, bottom: y1 + 98 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS, rgb(52, 62, 82), freg);
    draw_text(hdc, "首次启动时设置；加好友时自动交换配置，本机启动时自动用内置 EasyTier 同时运行「自己的网络 + 好友的网络」，每个网络独立网段，不用手动填参数。", RECT { left: x1 + 20, top: y1 + 104, right: x2 - 20, bottom: y1 + 150 }, DT_LEFT | DT_WORDBREAK, rgb(120, 130, 148), fsmall);

    // 按钮
    for (r, id) in s.lan_hits.iter() {
        let primary = *id == ID_LAN_TOGGLE || *id == ID_GAME_START;
        let label = if *id == ID_LAN_TOGGLE { if enabled { "关闭虚拟网" } else { "开启虚拟网" } } else { hit_label(*id) };
        round_box(hdc, r.left, r.top, r.right, r.bottom, 12, if primary { rgb(37, 99, 235) } else { rgb(240, 244, 251) }, if primary { rgb(37, 99, 235) } else { rgb(218, 226, 242) });
        draw_text(hdc, label, RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, if primary { rgb(255, 255, 255) } else { rgb(52, 70, 108) }, fsmall);
    }
    // 成员
    let mems = v.get("members").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let mut mem_line = String::from("本网成员：");
    if mems.is_empty() {
        mem_line.push_str("暂无（好友加你之后会自动出现在这里）");
    } else {
        for (i, m) in mems.iter().take(4).enumerate() {
            if i > 0 { mem_line.push_str("   "); }
            let on = m.get("online").and_then(|x| x.as_bool()).unwrap_or(false);
            mem_line.push_str(&format!("{} {} {}", if on { "●" } else { "○" }, jget(m, "name"), jget(m, "ip")));
        }
        if mems.len() > 4 { mem_line.push_str(&format!("   …共 {} 人", mems.len())); }
    }
    draw_text(hdc, &mem_line, RECT { left: x1 + 20, top: y2 - 38, right: x2 - 20, bottom: y2 - 14 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS, rgb(70, 82, 104), fsmall);
    let game_line = match s.game.as_ref() {
        Some(g) => {
            let act = g.get("active").and_then(|x| x.as_bool()).unwrap_or(false);
            let ip = jget(g, "my_ip");
            let my = g.get("my_servers").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
            let srv = g.get("servers").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
            format!("联机：{} · 本机虚拟 IP {} · 我开服 {} 个 · 扫描到好友开服 {} 个 · 默认不转发端口", if act { "已开启" } else { "未开启" }, if ip.is_empty() { "未分配" } else { ip }, my, srv)
        }
        None => "联机：点「一起玩游戏」邀请好友进入同一虚拟局域网；对方开服后点「扫描开服」可见（默认不转发端口）".to_string(),
    };
    draw_text(hdc, &game_line, RECT { left: x1 + 20, top: y2 - 66, right: x2 - 20, bottom: y2 - 40 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS, rgb(37, 99, 235), fsmall);

    // ---------- 好友的虚拟局域网 ----------
    let y3 = 408;
    round_box(hdc, x1, y3, x2, ch - 16, 16, rgb(255, 255, 255), rgb(224, 230, 242));
    let joined = v.get("joined").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    draw_text(hdc, &format!("好友的虚拟局域网（已自动加入，重启后同时组网，无需手动配置）  共 {} 个", joined.len()), RECT { left: x1 + 20, top: y3 + 12, right: x2 - 20, bottom: y3 + 40 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE, rgb(20, 27, 41), fbold);
    fill_rect(hdc, x1 + 20, y3 + 46, x2 - 20, y3 + 47, rgb(234, 238, 246));
    if joined.is_empty() {
        draw_text(hdc, "还没有。加一个好友后，对方电脑的虚拟局域网配置会自动加密保存到本机，并显示在这里。\n（不用向对方要网络名/密钥，也不用双方填成一样的参数；加好友后自动加入并组网）", RECT { left: x1 + 20, top: y3 + 66, right: x2 - 20, bottom: y3 + 130 }, DT_LEFT | DT_WORDBREAK, rgb(140, 148, 164), freg);
        return;
    }
    let mut ry = y3 + 58;
    let max_y = ch - 34;
    for (i, j) in joined.iter().enumerate() {
        if ry + 56 > max_y { break; }
        if i > 0 { fill_rect(hdc, x1 + 20, ry - 4, x2 - 20, ry - 3, rgb(238, 241, 248)); }
        let owner_name = jget(j, "owner_name");
        let title = format!("{} 的虚拟局域网：{}", if owner_name.is_empty() { "好友" } else { owner_name }, jget(j, "name"));
        draw_text(hdc, &title, RECT { left: x1 + 20, top: ry + 4, right: x2 - 140, bottom: ry + 26 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS, rgb(26, 32, 46), fbold);
        let sub = format!("网络标识 {}  ·  好友虚拟 IP {}:{}  ·  密钥仅本机私钥可解密", jget(j, "network"), jget(j, "ip"), j.get("port").and_then(|x| x.as_u64()).unwrap_or(0));
        draw_text(hdc, &sub, RECT { left: x1 + 20, top: ry + 28, right: x2 - 140, bottom: ry + 48 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS, rgb(130, 138, 154), fsmall);
        round_box(hdc, x2 - 118, ry + 8, x2 - 20, ry + 34, 12, rgb(235, 244, 255), rgb(214, 228, 250));
        draw_text(hdc, if enabled { "自动组网" } else { "已保存" }, RECT { left: x2 - 118, top: ry + 8, right: x2 - 20, bottom: ry + 34 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(37, 99, 235), fsmall);
        ry += 58;
    }
}

unsafe fn qq_click(st: *mut State, x: i32, y: i32) {
    let mut action: Option<usize> = None;
    for (r, id) in sref(st).lan_hits.iter() {
        if x >= r.left && x < r.right && y >= r.top && y < r.bottom {
            action = Some(*id);
            break;
        }
    }
    if action.is_none() {
        for (r, id) in sref(st).hits.iter() {
            if x >= r.left && x < r.right && y >= r.top && y < r.bottom {
                action = Some(*id);
                break;
            }
        }
    }
    if let Some(id) = action {
        SendMessageW(sref(st).hwnd, WM_COMMAND, id as WPARAM, 0);
        InvalidateRect(sref(st).hwnd, std::ptr::null(), 0);
        return;
    }
    let mut row: Option<usize> = None;
    for (r, idx) in sref(st).rows.iter() {
        if x >= r.left && x < r.right && y >= r.top && y < r.bottom {
            row = Some(*idx);
            break;
        }
    }
    if let Some(idx) = row {
        if idx < sref(st).items.len() {
            SendMessageW(sref(st).list, LB_SETCURSEL, idx, 0);
            SendMessageW(sref(st).hwnd, WM_COMMAND, (1usize << 16) | ID_LIST, sref(st).list as LPARAM);
            InvalidateRect(sref(st).hwnd, std::ptr::null(), 0);
        }
    }
}

unsafe fn append_menu(menu: HMENU, label: &str, id: usize) {
    AppendMenuW(menu, 0, id, w(label).as_ptr());
}

unsafe fn show_qq_menu(st: *mut State, kind: u8) {
    let hwnd = sref(st).hwnd;
    let menu = CreatePopupMenu();
    if menu.is_null() { return; }
    if kind == 0 {
        append_menu(menu, "加好友", ID_ADD_F);
        append_menu(menu, "加群", ID_ADD_G);
        append_menu(menu, "建群", ID_NEWG);
        AppendMenuW(menu, 0x800, 0, std::ptr::null());
        append_menu(menu, "附近的人", ID_TAB_D);
        append_menu(menu, "节点管理", ID_TAB_N);
        append_menu(menu, "同步好友/群列表", ID_SYNC);
    } else {
        append_menu(menu, "复制我的 ID", ID_COPY);
        append_menu(menu, "我的二维码", ID_QR);
        append_menu(menu, "改昵称", ID_NICK);
        append_menu(menu, "设置头像（同时作为软件图标）", ID_AVATAR);
        append_menu(menu, "清除头像", ID_AVATAR_CLEAR);
        append_menu(menu, "虚拟局域网开关（EasyTier）", ID_PUBLIC);
        append_menu(menu, "汇聚服务器设置", ID_RDV);
        append_menu(menu, "加节点", ID_ADDN);
        append_menu(menu, "测节点", ID_PROBN);
        AppendMenuW(menu, 0x800, 0, std::ptr::null());
        append_menu(menu, "发图片 / 视频 / 表情", ID_MEDIA);
        append_menu(menu, "发文件", ID_SENDFILE);
        append_menu(menu, "打开收到的文件", ID_OPENFILE);
        append_menu(menu, "文件库（拖出保存）", ID_FILES);
        append_menu(menu, "文件夹共享", ID_SHARE);
        AppendMenuW(menu, 0x800, 0, std::ptr::null());
        append_menu(menu, "语音通话", ID_CALL_A);
        append_menu(menu, "视频通话", ID_CALL_V);
        append_menu(menu, "看对方屏幕（全屏）", ID_SCREEN);
        append_menu(menu, "看对方摄像头（全屏）", ID_CAMERA);
        append_menu(menu, "通话 / 外部程序设置", ID_CALLSET);
        append_menu(menu, "远控（内置 · 6 位码联机 · 联机后整屏）", ID_REMOTE);
        append_menu(menu, "一次性邀请", ID_INVITE);
        AppendMenuW(menu, 0x800, 0, std::ptr::null());
        append_menu(menu, "群管理", ID_GADMIN);
        append_menu(menu, "群规则（任意语言 / 自定义）", ID_GRULES);
        append_menu(menu, "群成员", ID_MEMBERS);
        append_menu(menu, "群二维码", ID_GROUPQR);
        append_menu(menu, "拉好友进群", ID_INVITEG);
        append_menu(menu, "踢成员", ID_KICK);
        append_menu(menu, "转群主", ID_TRANSFER);
        AppendMenuW(menu, 0x800, 0, std::ptr::null());
        append_menu(menu, "虚拟局域网（查看 / 改名）", ID_LAN);
        append_menu(menu, "🔍 全局搜索（原生）", ID_NSEARCH);
        append_menu(menu, "📅 日历日程（原生）", ID_NCAL);
        append_menu(menu, "🧩 小程序中心（原生）", ID_NMINI);
        append_menu(menu, "🧵 话题线程回复（原生）", ID_NTHREAD);
        append_menu(menu, "🌐 Matrix 联邦互通（原生）", ID_NMTX);
        append_menu(menu, "完整功能面板（网页版 · 全部面板可视化）", ID_WEBUI);
        AppendMenuW(menu, 0x800, 0, std::ptr::null());
        append_menu(menu, "同步好友 / 群列表", ID_SYNC);
        AppendMenuW(menu, 0x800, 0, std::ptr::null());
        append_menu(menu, "检查更新（自动替换旧版文件）", ID_APPUPD);
        append_menu(menu, "开机自启（开 / 关）", ID_AUTOSTART);
        append_menu(menu, "帮助", ID_HELP);
    }
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, 0x0100 /* TPM_RETURNCMD */, pt.x, pt.y, 0, hwnd, std::ptr::null());
    DestroyMenu(menu);
    if cmd != 0 {
        PostMessageW(hwnd, WM_COMMAND, cmd as WPARAM, 0);
    }
}

// 找子控件句柄：按控件 ID 反查
#[link(name = "user32")]
extern "system" {
    fn GetDlgItem(hwnd: HWND, id: isize) -> HWND;
    fn GetWindowRect(hwnd: HWND, rc: *mut RECT) -> i32;
    fn RedrawWindow(hwnd: HWND, rc: *const RECT, hrgn: *mut c_void, flags: u32) -> i32;
    fn GetParent(hwnd: HWND) -> HWND;
}
unsafe fn GetDlgItem_hack(hwnd: HWND, id: usize) -> HWND {
    GetDlgItem(hwnd, id as isize)
}

unsafe fn text_of(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd).max(0) as usize;
    let mut buf: Vec<u16> = vec![0; len + 2];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), (len + 1) as i32);
    String::from_utf16_lossy(&buf[..n.max(0) as usize]).to_string()
}

unsafe fn refresh(st: *mut State) {
    let port = sref(st).port;
    let st_ref = &mut *st;
    // 1) 好友列表（顺带拿到在线状态）
    let mut friends = Vec::new();
    if let Some(v) = http(port, "GET", "/api/friends", None) {
        if let Some(arr) = v.get("friends").and_then(|x| x.as_array()) {
            for f in arr {
                friends.push(Friend {
                    peer_id: jget(f, "peer_id").to_string(),
                    name: jget(f, "name").to_string(),
                    addr: jget(f, "addr").to_string(),
                    online: f.get("online").and_then(|x| x.as_bool()).unwrap_or(false),
                    last_seen: f.get("last_seen").and_then(|x| x.as_i64()).unwrap_or(0),
                    verified: f.get("verified").and_then(|x| x.as_bool()).unwrap_or(false),
                    avatar_hash: jget(f, "avatar_hash").to_string(),
                });
            }
        }
    }
    st_ref.friends = friends.clone();

    // 1b) 我的头像：同步到侧栏 logo / 聊天头像 / 窗口与任务栏图标
    if let Some(me) = http(port, "GET", "/api/me", None) {
        let has_me = me.get("has_avatar").and_then(|x| x.as_bool()).unwrap_or(false)
            || !jget(&me, "avatar_hash").is_empty();
        let hash_me = jget(&me, "avatar_hash").to_string();
        if has_me {
            if hash_me != st_ref.my_avatar_hash || st_ref.my_avatar.is_empty() {
                if let Some(bytes) = http_bytes(port, "/api/avatar?me=1") {
                    if bmp_info(&bytes).is_some() {
                        st_ref.my_avatar = bytes;
                        st_ref.my_avatar_hash = hash_me;
                        if !st_ref.hwnd.is_null() { apply_window_icon(st_ref.hwnd, &st_ref.my_avatar); }
                    }
                }
            }
        } else if !st_ref.my_avatar.is_empty() {
            st_ref.my_avatar.clear();
            st_ref.my_avatar_hash.clear();
            if !st_ref.hwnd.is_null() {
                let h = LoadIconW(std::ptr::null_mut(), 32512 as *const u16);
                if !h.is_null() { SendMessageW(st_ref.hwnd, WM_SETICON, 0, h as isize); SendMessageW(st_ref.hwnd, WM_SETICON, 1, h as isize); }
            }
        }
    }

    // 1c) 好友头像（按 avatar_hash 缓存，变了才重新拉）
    let mut need_av: Vec<(String, String)> = Vec::new();
    for f in &friends {
        if f.avatar_hash.is_empty() { continue; }
        let stale = st_ref.friend_avatars.get(&f.peer_id).map(|(h, _)| h != &f.avatar_hash).unwrap_or(true);
        if stale { need_av.push((f.peer_id.clone(), f.avatar_hash.clone())); }
    }
    for (pid, hash) in need_av {
        if let Some(bytes) = http_bytes(port, &format!("/api/avatar?peer={}", url_enc(&pid))) {
            if bmp_info(&bytes).is_some() {
                st_ref.friend_avatars.insert(pid, (hash, bytes));
            }
        }
    }
    let alive: std::collections::HashSet<&str> = friends.iter().map(|f| f.peer_id.as_str()).collect();
    st_ref.friend_avatars.retain(|k, _| alive.contains(k.as_str()));

    // 2) 按当前标签拼列表
    let mut items: Vec<Item> = Vec::new();
    match st_ref.tab {
        0 => {
            for f in &friends {
                items.push(Item {
                    conv: f.peer_id.clone(),
                    kind: 1,
                    title: format!("{} {}", if f.online { "●" } else { "○" }, f.name),
                    addr: f.addr.clone(),
                });
            }
        }
        1 => {
            if let Some(v) = http(port, "GET", "/api/groups", None) {
                if let Some(arr) = v.get("groups").and_then(|x| x.as_array()) {
                    for g in arr {
                        let members = g.get("members").and_then(|x| x.as_i64()).unwrap_or(0);
                        items.push(Item {
                            conv: jget(g, "id").to_string(),
                            kind: 2,
                            title: format!("{}  ({}人)", jget(g, "name"), members),
                            addr: String::new(),
                        });
                    }
                }
            }
        }
        3 => {
            // 附近：局域网/虚拟网发现到的在线节点，点一条即可直接加好友
            let mut near = Vec::new();
            if let Some(v) = http(port, "GET", "/api/discover", None) {
                if let Some(arr) = v.get("seen").and_then(|x| x.as_array()) {
                    for n in arr {
                        let peer_id = jget(n, "peer_id").to_string();
                        let name = jget(n, "name").to_string();
                        let addr = jget(n, "addr").to_string();
                        let online = n.get("online").and_then(|x| x.as_bool()).unwrap_or(false);
                        items.push(Item {
                            conv: peer_id.clone(),
                            kind: 4,
                            title: format!("{} {}  {}  ({})", if online { "●" } else { "○" }, if name.is_empty() { peer_id.chars().take(8).collect::<String>() } else { name.clone() }, addr, if online { "在线" } else { "离线" }),
                            addr: addr.clone(),
                        });
                        near.push(Near { peer_id, name, addr, online });
                    }
                }
            }
            st_ref.near = near;
            if items.is_empty() {
                items.push(Item { conv: String::new(), kind: 0, title: "还没有发现附近节点。让对端也开着 FXQE，点上方「同步」刷新".into(), addr: String::new() });
            }
        }
        _ => {
            // 节点视图：EasyTier 节点清单（可加/可停用/可探测），与安卓端一致
            if let Some(v) = http(port, "GET", "/api/nodes", None) {
                if let Some(arr) = v.get("nodes").and_then(|x| x.as_array()) {
                    for n in arr {
                        let url = jget(n, "url").to_string();
                        let enabled = n.get("enabled").and_then(|x| x.as_bool()).unwrap_or(true);
                        let relay = n.get("relay").and_then(|x| x.as_bool());
                        let probe = st_ref.node_probe.get(&url).cloned().unwrap_or_default();
                        let relay_s = match relay { Some(true) => "可中转", Some(false) => "仅直连", None => "中转未知" };
                        let tail = if probe.is_empty() { String::new() } else { format!("  · {}", probe) };
                        items.push(Item {
                            conv: url,
                            kind: 3,
                            title: format!("{} {}  [{}]{}", if enabled { "✓" } else { "✗" }, jget(n, "name"), relay_s, tail),
                            addr: String::new(),
                        });
                    }
                }
            }
            if items.is_empty() {
                items.push(Item { conv: String::new(), kind: 0, title: "还没有节点，点上方「加节点」添加".into(), addr: String::new() });
            }
        }
    }
    let sig: String = items
        .iter()
        .map(|i| format!("{}|{}|{}", i.conv, i.kind, i.title))
        .collect::<Vec<_>>()
        .join("\n");
    if sig != st_ref.sig {
        st_ref.sig = sig;
        st_ref.items = items;
        SendMessageW(st_ref.list, LB_RESETCONTENT, 0, 0);
        for it in &st_ref.items {
            SendMessageW(st_ref.list, LB_ADDSTRING, 0, w(&it.title).as_ptr() as LPARAM);
        }
        layout_qq(st);
    }

    // 2.5) QQ 风格会话预览：最后一条消息 / 时间 / 未读数
    let mut chats = std::collections::HashMap::new();
    if let Some(v) = http(port, "GET", "/api/chats", None) {
        if let Some(arr) = v.get("chats").and_then(|x| x.as_array()) {
            for c in arr {
                chats.insert(jget(c, "conv").to_string(), ChatPreview {
                    last: jget(c, "last").to_string(),
                    last_ts: c.get("last_ts").and_then(|x| x.as_i64()).unwrap_or(0),
                    unread: c.get("unread").and_then(|x| x.as_i64()).unwrap_or(0),
                });
            }
        }
    }
    st_ref.chats = chats;

    // 2.8) 虚拟局域网状态（脱敏：不含密钥）
    if let Some(v) = http(port, "GET", "/api/lan", None) {
        st_ref.lan = Some(v);
    }

    // 3) 状态栏
    let short: String = st_ref.peer_id.chars().take(12).collect();
    let hint = format!("我的ID {}… · 本机界面端口 {} · 好友 {} 人", short, port, friends.len());
    let cur = text_of(st_ref.hint);
    if cur != hint {
        SetWindowTextW(st_ref.hint, w(&hint).as_ptr());
    }

    // 4) 聊天区
    if !st_ref.conv.is_empty() {
        load_messages(st);
    }
    InvalidateRect(sref(st).hwnd, std::ptr::null(), 0);
}

unsafe fn load_messages(st: *mut State) {
    let s = &mut *st;
    if s.conv.is_empty() {
        return;
    }
    let path = format!("/api/messages?conv={}", url_encode(&s.conv));
    let Some(v) = http(s.port, "GET", &path, None) else { return };
    let mut out = String::new();
    let mut msgs: Vec<ChatMsg> = Vec::new();
    if let Some(arr) = v.get("messages").and_then(|x| x.as_array()) {
        for m in arr {
            let sender = jget(m, "sender").to_string();
            let ts = m.get("ts").and_then(|x| x.as_i64()).unwrap_or(0);
            let mut text = jget(m, "text").to_string();
            let kind = jget(m, "kind").to_string();
            if kind == "file" {
                let nm = m.get("name").and_then(|x| x.as_str()).unwrap_or(&text).to_string();
                let ext = nm.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
                let icon = if ["png","jpg","jpeg","gif","webp","bmp"].contains(&ext.as_str()) { "[图片]" }
                    else if ["mp4","webm","mkv","mov"].contains(&ext.as_str()) { "[视频]" }
                    else if ["mp3","wav","ogg","m4a","flac"].contains(&ext.as_str()) { "[音频]" }
                    else if ["txt","md"].contains(&ext.as_str()) { "[表情/文件]" } else { "[文件]" };
                text = format!("{} {}  （点「打开收到的文件」输入文件名即可外部打开播放）", icon, nm);
            }
            let enc = m.get("encrypted").and_then(|x| x.as_bool()).unwrap_or(false);
            let tag = if enc { "[ENC加密] " } else { "" };
            out.push_str(&format!("{}{}  {}\r\n{}\r\n\r\n", tag, s.name_of(&sender), hhmm(ts), text));
            let nm = s.name_of(&sender);
            msgs.push(ChatMsg { mine: sender == s.peer_id, sender, name: nm, text, ts, enc });
        }
    }
    s.msgs = msgs;
    if out.is_empty() {
        out = "还没有消息。说点什么吧。".to_string();
    }
    if out != s.last_chat {
        s.last_chat = out.clone();
        SetWindowTextW(s.chat, w(&out).as_ptr());
        SendMessageW(s.chat, EM_SETSEL, usize::MAX, -1);
        SendMessageW(s.chat, EM_SCROLLCARET, 0, 0);
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

unsafe fn switch_tab(st: *mut State, t: u8) {
    sref(st).tab = t;
    sref(st).lan_open = false;
    let tab_title = match t { 0 => "FXQE — 消息", 1 => "FXQE — 群聊", 2 => "FXQE — 节点", _ => "FXQE — 附近" };
    SetWindowTextW(sref(st).hwnd, w(tab_title).as_ptr());
    sref(st).sig.clear();
    let up = |id: usize, on: bool, label: &str| {
        let h = GetDlgItem_hack(sref(st).hwnd, id);
        if !h.is_null() {
            let txt = if on { format!("• {label}") } else { label.to_string() };
            SetWindowTextW(h, w(&txt).as_ptr());
        }
    };
    up(ID_TAB_F, t == 0, "好友");
    up(ID_TAB_G, t == 1, "群聊");
    up(ID_TAB_D, t == 3, "附近");
    up(ID_TAB_N, t == 2, "节点");
    sref(st).list_scroll = 0;
    refresh(st);
    InvalidateRect(sref(st).hwnd, std::ptr::null(), 0);
}

/// 检查更新：发现新版本时后台下载、校验并替换旧文件；已替换好则提示重启生效
unsafe fn check_app_update(st: *mut State) {
    let port = sref(st).port;
    let cur = http(port, "GET", "/api/app/update", None);
    let ver = cur.as_ref().map(|v| jget(v, "version").to_string()).unwrap_or_default();
    let auto = cur.as_ref().and_then(|v| v.get("auto_update").and_then(|x| x.as_bool())).unwrap_or(true);
    let pend = cur.as_ref().and_then(|v| v.get("pending_restart").and_then(|x| x.as_bool())).unwrap_or(false);
    let last = cur.as_ref().map(|v| jget(v, "last_result").to_string()).unwrap_or_default();
    if pend {
        let r = MessageBoxW(
            sref(st).hwnd,
            w(&format!("新版本已经替换好，重启 FXQE 就会生效。\n\n当前运行：{ver}\n{last}\n\n现在重启吗？")).as_ptr(),
            w("FXQE 更新").as_ptr(),
            0x0000_0001, /* MB_OKCANCEL */
        );
        if r == 1 {
            let _ = http(port, "POST", "/api/app/update", Some("{\"action\":\"restart\"}"));
        }
        return;
    }
    let r = MessageBoxW(
        sref(st).hwnd,
        w(&format!(
            "当前版本：{ver}\n启动时自动检查更新：{}\n\n点「确定」立刻检查并更新：发现新版本会在后台下载、按 SHA256SUMS 校验后直接替换旧文件（旧版自动留一份备份），重启后生效。\n点「取消」不动。",
            if auto { "已开启" } else { "已关闭（可在下方提示里用设置面板打开）" }
        ))
        .as_ptr(),
        w("FXQE 检查更新").as_ptr(),
        0x0000_0001,
    );
    if r != 1 { return; }
    match http(port, "POST", "/api/app/update", Some("{\"action\":\"apply\"}")) {
        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
            msgbox(st, "已开始后台下载并校验。\n\n完成后自动替换旧版文件，下次打开就是新版；也可以在「更多 → 检查更新」里选择立即重启。");
        }
        Some(v) => msgbox(st, &format!("更新请求失败：{}", jget(&v, "error"))),
        None => msgbox(st, "更新请求失败：连不上本机界面服务"),
    }
}

/// 开机自启开关（写当前用户注册表 Run 项，不需要管理员权限）
unsafe fn toggle_autostart(st: *mut State) {
    let port = sref(st).port;
    let cur = http(port, "GET", "/api/app/update", None);
    let on = cur.as_ref().and_then(|v| v.get("autostart").and_then(|x| x.as_bool())).unwrap_or(false);
    let body = format!("{{\"action\":\"autostart\",\"enabled\":{}}}", if on { "false" } else { "true" });
    match http(port, "POST", "/api/app/update", Some(&body)) {
        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
            msgbox(st, &jget(&v, "note").to_string());
        }
        Some(v) => msgbox(st, &format!("设置失败：{}", jget(&v, "error"))),
        None => msgbox(st, "设置失败：连不上本机界面服务"),
    }
}

unsafe fn msgbox(st: *mut State, text: &str) {
    MessageBoxW(sref(st).hwnd, w(text).as_ptr(), w("FXQE").as_ptr(), 0x40 /* MB_ICONINFORMATION */);
}

unsafe fn do_send(st: *mut State) {
    let s = &mut *st;
    if s.conv.is_empty() {
        msgbox(st, "先在左边选一个会话");
        return;
    }
    let text = text_of(s.input).trim().to_string();
    if text.is_empty() {
        return;
    }
    let (path, body) = if s.conv_kind == 2 {
        (
            "/api/group/send",
            serde_json::json!({"group": s.conv, "text": text}).to_string(),
        )
    } else {
        // 只传 conv，让后端按联系人记录/局域网发现自动解析最新地址并逐个重试，避免旧地址导致发送失败
        (
            "/api/send",
            serde_json::json!({"conv": s.conv, "text": text}).to_string(),
        )
    };
    match http(s.port, "POST", path, Some(&body)) {
        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
            SetWindowTextW(s.input, w("").as_ptr());
            s.last_chat.clear();
            load_messages(st);
            InvalidateRect(s.hwnd, std::ptr::null(), 0);
        }
        Some(v) => {
            let e = jget(&v, "error").to_string();
            msgbox(st, &format!("发送失败：{}", if e.is_empty() { "未知错误".into() } else { e }));
        }
        None => msgbox(st, "发送失败：连不上本机界面服务"),
    }
}

unsafe fn copy_text_clip(st: *mut State, text: &str) {
    let hwnd = sref(st).hwnd;
    if OpenClipboard(hwnd) == 0 { return; }
    EmptyClipboard();
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    let h = GlobalAlloc(0x0002, bytes);
    if !h.is_null() {
        let p = GlobalLock(h) as *mut u16;
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            GlobalUnlock(h);
            SetClipboardData(CF_UNICODETEXT, h);
        }
    }
    CloseClipboard();
}

unsafe fn remote_prompt_cmd(st: *mut State, input: &str) {
    let s = &mut *st;
    let parts: Vec<&str> = input.splitn(3, char::is_whitespace).filter(|x| !x.is_empty()).collect();
    let Some(cmd) = parts.first().copied() else { msgbox(st, "远控命令为空"); return };
    match cmd {
        "invite" => {
            let perm = match parts.get(1).copied().unwrap_or("control") {
                "view" => "view", "temp" => "temp", _ => "control",
            };
            let ttl: i64 = parts.get(2).and_then(|x| x.parse().ok()).unwrap_or(600);
            let body = serde_json::json!({"perm": perm, "ttl": ttl}).to_string();
            match http(s.port, "POST", "/api/remote/invite", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    let js = v.get("invite").map(|x| x.to_string()).unwrap_or_default();
                    copy_text_clip(st, &js);
                    msgbox(st, &format!("远控邀请已生成并复制到剪贴板（{}，{} 秒有效）\n发给对方后，让对方在远控里执行 join <你的ID前缀或地址> <邀请JSON>", perm, ttl));
                }
                Some(v) => msgbox(st, &format!("生成失败：{}", jget(&v, "error"))),
                None => msgbox(st, "生成失败：连不上本机界面服务"),
            }
        }
        "join" => {
            // join <目标> <邀请JSON>：邀请 JSON 里没有空格，可以直接拆
            let rest = input.trim_start_matches("join").trim();
            let (target, js) = match rest.split_once(char::is_whitespace) {
                Some((a, b)) => (a.trim(), b.trim()),
                None => { msgbox(st, "格式：join <好友ID前缀或地址> <邀请JSON>"); return; }
            };
            let Ok(invite) = serde_json::from_str::<serde_json::Value>(js) else { msgbox(st, "邀请 JSON 格式不对"); return };
            let body = serde_json::json!({"conv": target, "invite": invite}).to_string();
            match http(s.port, "POST", "/api/remote/request", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    msgbox(st, &format!("远控会话已建立：{}（{}）\n现在可以执行 click x y / text 文字 等命令", jget(&v, "session_id"), jget(&v, "permission")));
                }
                Some(v) => msgbox(st, &format!("建立失败：{}", jget(&v, "error"))),
                None => msgbox(st, "建立失败：连不上本机界面服务"),
            }
        }
        "click" | "right" | "middle" | "move" | "scroll" | "key" | "text" => {
            // 找本机作为 guest 的活跃远控会话
            let Some(sv) = http(s.port, "GET", "/api/remote/sessions", None) else { msgbox(st, "读会话失败：连不上本机界面服务"); return };
            let me = s.peer_id.clone();
            let sess = sv.get("sessions").and_then(|x| x.as_array()).and_then(|arr| {
                arr.iter().find(|x| {
                    let state_ok = jget(x, "state").eq_ignore_ascii_case("active");
                    jget(x, "guest") == me && state_ok
                })
            });
            let Some(sess) = sess else { msgbox(st, "没有活跃的远控会话：先用 invite 生成邀请，让对方建立会话；或在网页「远控」面板里建立。"); return };
            let sid = jget(sess, "session").to_string();
            let host = jget(sess, "host").to_string();
            let rest = input.trim_start_matches(cmd).trim();
            let args: Vec<&str> = rest.split_whitespace().collect();
            let x: f64 = args.first().and_then(|v| v.parse().ok()).unwrap_or(0.5);
            let y: f64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(0.5);
            let payload = match cmd {
                "click" => serde_json::json!({"conv": host, "session": sid, "action": "click", "button": "left", "x": x, "y": y}),
                "right" => serde_json::json!({"conv": host, "session": sid, "action": "click", "button": "right", "x": x, "y": y}),
                "middle" => serde_json::json!({"conv": host, "session": sid, "action": "click", "button": "middle", "x": x, "y": y}),
                "move" => serde_json::json!({"conv": host, "session": sid, "action": "move", "x": x, "y": y}),
                "scroll" => serde_json::json!({"conv": host, "session": sid, "action": "scroll", "x": x, "y": y, "delta": args.get(2).and_then(|v| v.parse::<i64>().ok()).unwrap_or(1)}),
                "key" => serde_json::json!({"conv": host, "session": sid, "action": "key", "key": rest}),
                "text" => serde_json::json!({"conv": host, "session": sid, "action": "text", "text": rest}),
                _ => serde_json::json!({}),
            };
            match http(s.port, "POST", "/api/remote/input", Some(&payload.to_string())) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, &format!("远控输入已发送：{} {}", cmd, rest)),
                Some(v) => msgbox(st, &format!("输入失败：{}", jget(&v, "error"))),
                None => msgbox(st, "输入失败：连不上本机界面服务"),
            }
        }
        _ => msgbox(st, "远控命令：invite [view|control|temp] [秒] ｜ join <好友ID前缀/地址> <邀请JSON> ｜ click/right/move/scroll x y ... ｜ key Enter ｜ text 文字"),
    }
}

unsafe fn folder_prompt_cmd(st: *mut State, input: &str) {
    let s = &mut *st;
    let parts: Vec<&str> = input.split_whitespace().collect();
    let Some(cmd) = parts.first().copied() else { msgbox(st, "命令为空"); return };
    let ja = |v: &serde_json::Value| v.get("error").and_then(|x| x.as_str()).unwrap_or("操作失败").to_string();
    match cmd {
        "share" => {
            let path = parts.get(1).copied().unwrap_or("");
            if path.is_empty() { msgbox(st, "格式：share <本机文件夹绝对路径> [ro|rw] [允许好友ID前缀,..]"); return; }
            let mode = match parts.get(2).copied().unwrap_or("rw") { "ro" => "ro", _ => "rw" };
            let allowed = parts.get(3).copied().unwrap_or("");
            let body = serde_json::json!({"path": path, "mode": mode, "allowed": allowed}).to_string();
            match http(s.port, "POST", "/api/shares", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, &format!("已共享文件夹：{}（{}）\n共享ID：{}\n对方在「文件夹共享 → list <你的ID前缀>」就能看到并远程操作", jget(&v, "name"), if mode == "rw" { "可读写" } else { "只读" }, jget(&v, "id"))),
                Some(v) => msgbox(st, &format!("共享失败：{}", ja(&v))),
                None => msgbox(st, "共享失败：连不上本机界面服务"),
            }
        }
        "shares" => match http(s.port, "GET", "/api/shares", None) {
            Some(v) => {
                let mut out = String::from("我共享的文件夹：\n");
                if let Some(arr) = v.get("shares").and_then(|x| x.as_array()) {
                    for x in arr { out.push_str(&format!("{}  {}  [{}]  {}\n", jget(x, "id"), jget(x, "name"), jget(x, "mode"), jget(x, "path"))); }
                    if arr.is_empty() { out.push_str("（暂无，用 share <路径> 创建）\n"); }
                }
                msgbox(st, &out);
            }
            None => msgbox(st, "读取失败：连不上本机界面服务"),
        },
        "del" => {
            let id = parts.get(1).copied().unwrap_or("");
            let body = serde_json::json!({"id": id}).to_string();
            match http(s.port, "POST", "/api/shares/delete", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, "已取消共享"),
                Some(v) => msgbox(st, &format!("失败：{}", ja(&v))),
                None => msgbox(st, "失败：连不上本机界面服务"),
            }
        }
        "list" => {
            let who = parts.get(1).copied().unwrap_or("");
            let path = format!("/api/shares/remote?conv={}", url_enc(who));
            match http(s.port, "GET", &path, None) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    let mut out = format!("{} 共享的文件夹：\n", who);
                    if let Some(arr) = v.get("shares").and_then(|x| x.as_array()) {
                        for x in arr { out.push_str(&format!("{}  {}  [{}]\n", jget(x, "id"), jget(x, "name"), jget(x, "mode"))); }
                        if arr.is_empty() { out.push_str("（对方没有共享给你）\n"); }
                    }
                    msgbox(st, &out);
                }
                Some(v) => msgbox(st, &format!("读取失败：{}", ja(&v))),
                None => msgbox(st, "读取失败：连不上本机界面服务"),
            }
        }
        "ls" => {
            let (who, sid, rel) = (parts.get(1).copied().unwrap_or(""), parts.get(2).copied().unwrap_or(""), parts.get(3).copied().unwrap_or(""));
            let path = format!("/api/share/list?conv={}&share={}&path={}", url_enc(who), url_enc(sid), url_enc(rel));
            match http(s.port, "GET", &path, None) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    let mut out = format!("/{} 目录内容：\n", rel);
                    if let Some(arr) = v.get("entries").and_then(|x| x.as_array()) {
                        for x in arr {
                            let dir = x.get("dir").and_then(|d| d.as_bool()).unwrap_or(false);
                            out.push_str(&format!("{} {}{}  ({} B)\n", if dir { "[目录]" } else { "[文件]" }, jget(x, "name"), if dir { "/" } else { "" }, x.get("size").and_then(|z| z.as_u64()).unwrap_or(0)));
                        }
                        if arr.is_empty() { out.push_str("（空文件夹）\n"); }
                    }
                    msgbox(st, &out);
                }
                Some(v) => msgbox(st, &format!("读取失败：{}", ja(&v))),
                None => msgbox(st, "读取失败：连不上本机界面服务"),
            }
        }
        "get" => {
            let (who, sid, rel) = (parts.get(1).copied().unwrap_or(""), parts.get(2).copied().unwrap_or(""), parts.get(3).copied().unwrap_or(""));
            let path = format!("/api/share/download?conv={}&share={}&path={}", url_enc(who), url_enc(sid), url_enc(rel));
            match http(s.port, "GET", &path, None) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    s.sig.clear(); refresh(st);
                    msgbox(st, &format!("已下载到本机文件库：{}\n点「文件库」可保存到本地磁盘，或直接拖出去。", jget(&v, "local")));
                }
                Some(v) => msgbox(st, &format!("下载失败：{}", ja(&v))),
                None => msgbox(st, "下载失败：连不上本机界面服务"),
            }
        }
        "put" => {
            let (who, sid, rel, local) = (parts.get(1).copied().unwrap_or(""), parts.get(2).copied().unwrap_or(""), parts.get(3).copied().unwrap_or(""), parts.get(4).copied().unwrap_or(""));
            let Ok(data) = std::fs::read(local) else { msgbox(st, &format!("读取本地文件失败：{local}")); return; };
            let name = std::path::Path::new(local).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "upload.bin".into());
            let path = format!("/api/share/upload?conv={}&share={}&path={}&name={}", url_enc(who), url_enc(sid), url_enc(rel), url_enc(&name));
            match http_raw(s.port, &path, &data) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, &format!("已上传到对方文件夹：{}/{}（{} B）", rel, name, data.len())),
                Some(v) => msgbox(st, &format!("上传失败：{}", ja(&v))),
                None => msgbox(st, "上传失败：连不上本机界面服务"),
            }
        }
        "mkdir" | "rm" | "rename" | "mv" => {
            let (who, sid, rel) = (parts.get(1).copied().unwrap_or(""), parts.get(2).copied().unwrap_or(""), parts.get(3).copied().unwrap_or(""));
            let (api_path, body) = match cmd {
                "mkdir" => ("/api/share/mkdir", serde_json::json!({"conv": who, "share": sid, "path": rel}).to_string()),
                "rm" => ("/api/share/delete", serde_json::json!({"conv": who, "share": sid, "path": rel}).to_string()),
                _ => {
                    let to = parts.get(4).copied().unwrap_or("");
                    if to.is_empty() { msgbox(st, "格式：mv <好友> <共享ID> <原路径> <新路径>"); return; }
                    ("/api/share/rename", serde_json::json!({"conv": who, "share": sid, "path": rel, "to": to}).to_string())
                }
            };
            match http(s.port, "POST", api_path, Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, "远程文件夹操作成功"),
                Some(v) => msgbox(st, &format!("操作失败：{}", ja(&v))),
                None => msgbox(st, "操作失败：连不上本机界面服务"),
            }
        }
        "mount" => {
            // 把好友的共享文件夹挂载到本地（Windows 映射成盘符，后台自动同步）
            let who = parts.get(1).copied().unwrap_or("");
            let sid = parts.get(2).copied().unwrap_or("");
            if who.is_empty() || sid.is_empty() { msgbox(st, "格式：mount <好友ID前缀或地址> <共享ID>"); return; }
            let body = serde_json::json!({"conv": who, "share": sid}).to_string();
            match http(s.port, "POST", "/api/mounts", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    let m = v.get("mount").cloned().unwrap_or_default();
                    msgbox(st, &format!("已挂载到本地：{}（{}）\n正在后台同步文件。\n挂载ID：{}", jget(&m, "display"), if jget(&m, "rw") == "true" { "可读写" } else { "只读" }, jget(&m, "id")));
                }
                Some(v) => msgbox(st, &format!("挂载失败：{}", ja(&v))),
                None => msgbox(st, "挂载失败：连不上本机界面服务"),
            }
        }
        "mounts" => match http(s.port, "GET", "/api/mounts", None) {
            Some(v) => {
                let mut out = String::from("我的本地挂载：\n");
                if let Some(arr) = v.get("mounts").and_then(|x| x.as_array()) {
                    if arr.is_empty() { out.push_str("（还没有挂载，用 mount <好友> <共享ID> 添加）\n"); }
                    for m in arr {
                        out.push_str(&format!("· {} → {} [{}] {} 个文件\n  {}\n  ID: {}\n", jget(m, "share_name"), jget(m, "display"), if jget(m, "rw") == "true" { "可读写" } else { "只读" }, jget(m, "file_count"), jget(m, "last_result"), jget(m, "id")));
                    }
                }
                msgbox(st, out.trim_end());
            }
            None => msgbox(st, "读取失败：连不上本机界面服务"),
        },
        "sync" => {
            let mid = parts.get(1).copied().unwrap_or("");
            if mid.is_empty() { msgbox(st, "格式：sync <挂载ID>"); return; }
            let body = serde_json::json!({"id": mid}).to_string();
            match http(s.port, "POST", "/api/mounts/sync", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, &format!("同步完成：拉取 {} 个，回传 {} 个，共 {} 个文件", jget(&v, "pulled"), jget(&v, "pushed"), jget(&v, "files"))),
                Some(v) => msgbox(st, &format!("同步失败：{}", ja(&v))),
                None => msgbox(st, "同步失败：连不上本机界面服务"),
            }
        }
        "unmount" => {
            let mid = parts.get(1).copied().unwrap_or("");
            if mid.is_empty() { msgbox(st, "格式：unmount <挂载ID>"); return; }
            let body = serde_json::json!({"id": mid, "remove": true}).to_string();
            match http(s.port, "POST", "/api/mounts/unmount", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, "已取消挂载（本地已同步的文件保留）"),
                Some(v) => msgbox(st, &format!("取消失败：{}", ja(&v))),
                None => msgbox(st, "取消失败：连不上本机界面服务"),
            }
        }
        _ => msgbox(st, "文件夹共享命令：share <路径> [ro|rw] [好友ID前缀,..] ｜ shares ｜ del <共享ID> ｜ list <好友> ｜ ls <好友> <共享ID> [路径] ｜ get <好友> <共享ID> <远程路径> ｜ put <好友> <共享ID> <远程目录> <本地文件> ｜ mkdir/rm/mv ｜ mount <好友> <共享ID> ｜ mounts ｜ sync <挂载ID> ｜ unmount <挂载ID>"),
    }
}

unsafe fn call_media(st: *mut State, media: &str) {
    let s = &mut *st;
    if s.conv.is_empty() {
        msgbox(st, "先在左边选一位好友");
        return;
    }
    if s.conv_kind == 2 {
        msgbox(st, "通话/看屏请先选一位好友");
        return;
    }
    let body = serde_json::json!({"conv": s.conv, "media": media}).to_string();
    let label = if media == "screen" { "观看对方屏幕（全屏）" } else if media == "camera" { "查看对方摄像头（全屏）" } else if media == "video" { "视频通话（全屏）" } else { "语音通话" };
    match http(s.port, "POST", "/api/call", Some(&body)) {
        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
            msgbox(st, &format!("正在发起{label}…\n本机用 ffmpeg 采集：{}\n对方用 ffplay 全屏播放（按 Q 或 Esc 退出全屏）；需要双方都安装 FFmpeg 或填写自定义采集/播放命令。", jget(&v, "capture")));
        }
        Some(v) => msgbox(st, &format!("发起失败：{}", jget(&v, "error"))),
        None => msgbox(st, "发起失败：连不上本机界面服务"),
    }
}

unsafe fn show_prompt(st: *mut State, kind: u8, label: &str) {
    let s = &mut *st;
    s.prompt_kind = kind;
    SetWindowTextW(s.p_label, w(label).as_ptr());
    SetWindowTextW(s.p_edit, w("").as_ptr());
    layout_controls(st);
    for h in [s.p_label, s.p_edit, s.p_ok, s.p_cancel] {
        SetWindowPos(h, std::ptr::null_mut(), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0040);
        ShowWindow(h, 5);
    }
    layout_qq(st);
    InvalidateRect(s.hwnd, std::ptr::null(), 0);
    // 置顶顺序：label → edit → ok → cancel
    SetFocus(s.p_edit);
    RedrawWindow(s.p_label, std::ptr::null(), std::ptr::null_mut(), 0x0001 | 0x0100 | 0x0020 /* INVALIDATE|UPDATENOW|ALLCHILDREN */);
}

unsafe fn hide_prompt(st: *mut State) {
    let s = &mut *st;
    for h in [s.p_label, s.p_edit, s.p_ok, s.p_cancel] {
        ShowWindow(h, 0);
    }
    s.prompt_kind = 0;
    layout_qq(st);
    InvalidateRect(s.hwnd, std::ptr::null(), 0);
}

unsafe fn pick_avatar_file(st: *mut State) {
    let s = &mut *st;
    let mut buf: Vec<u16> = vec![0; 1024];
    let filter: Vec<u16> = "图片 (*.bmp;*.png;*.jpg;*.jpeg)\0*.bmp;*.png;*.jpg;*.jpeg\0所有文件 (*.*)\0*.*\0\0".encode_utf16().collect();
    let title = w("选择头像图片（BMP / PNG / JPG，自动裁成 64×64）");
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: s.hwnd,
        hInstance: std::ptr::null_mut(),
        lpstrFilter: filter.as_ptr(),
        lpstrCustomFilter: std::ptr::null_mut(),
        nMaxCustFilter: 0,
        nFilterIndex: 1,
        lpstrFile: buf.as_mut_ptr(),
        nMaxFile: buf.len() as u32,
        lpstrFileTitle: std::ptr::null_mut(),
        nMaxFileTitle: 0,
        lpstrInitialDir: std::ptr::null(),
        lpstrTitle: title.as_ptr(),
        Flags: 0x0000_1000 | 0x0000_0800 | 0x0000_0008 | 0x0000_0004, // 文件必须存在 | 路径必须存在 | 不改工作目录 | 隐藏只读
        nFileOffset: 0,
        nFileExtension: 0,
        lpstrDefExt: std::ptr::null(),
        lCustData: 0,
        lpfnHook: std::ptr::null_mut(),
        lpTemplateName: std::ptr::null(),
        pvReserved: std::ptr::null_mut(),
        dwReserved: 0,
        FlagsEx: 0,
    };
    if GetOpenFileNameW(&mut ofn) == 0 { return; } // 用户取消
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    let path = String::from_utf16_lossy(&buf[..n]);
    let data = match std::fs::read(&path) {
        Ok(d) => d,
        Err(e) => { msgbox(st, &format!("读取图片失败：{e}")); return; }
    };
    let name = std::path::Path::new(&path).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "avatar.bmp".into());
    let api = format!("/api/avatar?name={}", url_enc(&name));
    match http_raw(s.port, &api, &data) {
        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
            s.my_avatar_hash.clear();
            refresh(st);
            let aw = v.get("width").and_then(|x| x.as_u64()).unwrap_or(0);
            let ah = v.get("height").and_then(|x| x.as_u64()).unwrap_or(0);
            msgbox(st, &format!("头像已设置（{aw}×{ah}），并已同步为软件图标和好友可见头像。"));
        }
        Some(v) => msgbox(st, &format!("头像设置失败：{}", jget(&v, "error"))),
        None => msgbox(st, "头像设置失败：连不上本机界面服务"),
    }
}

unsafe fn open_group_rules_prompt(st: *mut State) {
    let s = &mut *st;
    if s.conv.is_empty() || s.conv_kind != 2 {
        msgbox(st, "先在左边选一个群聊，再设置群规则。");
        return;
    }
    let gid = s.conv.clone();
    let mut rules = String::new();
    let mut custom: Vec<String> = Vec::new();
    if let Some(v) = http(s.port, "GET", "/api/groups", None) {
        if let Some(arr) = v.get("groups").and_then(|x| x.as_array()) {
            if let Some(g) = arr.iter().find(|g| jget(g, "id") == gid) {
                rules = jget(g, "rules").to_string();
                if let Some(a) = g.get("custom_rules").and_then(|x| x.as_array()) {
                    custom = a.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect();
                }
            }
        }
    }
    let prefill = if custom.is_empty() { rules } else { format!("{} | {}", rules, custom.join("; ")) };
    show_prompt(st, 20, "群规则：直接写自然语言（如：广告和链接请私聊，群里不要发；别超过一百个字；每5分钟最多10条；晚上11点到早上7点别吵；不要@所有人）。自定义规则放在 | 后，用 ; 分隔（如 max_length=100; ban=广告,加群; quiet=23:00-07:00）");
    if !prefill.is_empty() {
        SetWindowTextW(s.p_edit, w(&prefill).as_ptr());
        SendMessageW(s.p_edit, EM_SETSEL, 0, -1);
    }
}


fn pct_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' || b == b'~' { o.push(b as char); }
        else { o.push_str(&format!("%{:02X}", b)); }
    }
    o
}

/// 原生全局搜索：调用 /api/search 并在消息框列出命中结果
unsafe fn native_search(st: *mut State, kw: &str) {
    let kw = kw.trim();
    if kw.is_empty() { return; }
    let port = sref(st).port;
    let path = format!("/api/search?q={}", pct_encode(kw));
    let Some(v) = http(port, "GET", &path, None) else { msgbox(st, "搜索失败：连不上本机界面服务"); return; };
    if !v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) { msgbox(st, &format!("搜索失败：{}", jget(&v, "error"))); return; }
    let items = v.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    if items.is_empty() { msgbox(st, &format!("没有找到包含「{kw}」的消息")); return; }
    let mut out = String::new();
    for it in items.iter().take(20) {
        let txt: String = jget(it, "text").chars().take(60).collect();
        out.push_str(&format!("【{}】{}：{}\n", jget(it, "conv_name"), jget(it, "sender_name"), txt));
    }
    msgbox(st, &format!("🔍 找到 {} 条包含「{kw}」的消息（显示前 {} 条；要看全部/点击跳转请用完整功能面板）：\n\n{}", items.len(), items.len().min(20), out));
}

/// 日历：先列出全部日程（消息框），再弹出输入框新建
unsafe fn ncal_store(st: *mut State) -> Vec<serde_json::Value> {
    let port = sref(st).port;
    http(port, "GET", "/api/calendar", None).and_then(|v| v.get("items").and_then(|x| x.as_array()).cloned()).unwrap_or_default()
}
unsafe fn ncal_list(st: *mut State) {
    let items = ncal_store(st);
    if items.is_empty() { msgbox(st, "📅 日历：还没有日程。\n接下来在弹出的输入框里按格式新建：\n标题 | YYYY-MM-DD | HH:MM(可空) | 备注(可空)\n例如：体检 | 2026-12-28 | 09:00 | 带身份证"); }
    else {
        let mut out = String::new();
        for e in items.iter().take(40) {
            out.push_str(&format!("📅 {} {}  {}  {}\n", jget(e, "date"), jget(e, "time"), jget(e, "title"), jget(e, "note")));
        }
        msgbox(st, &format!("📅 日历日程（共 {} 条，显示前 {} 条）：\n\n{}\n接下来在弹出的输入框里新建：标题 | YYYY-MM-DD | HH:MM(可空) | 备注(可空)", items.len(), items.len().min(40), out));
    }
}
unsafe fn ncal_open(st: *mut State) { ncal_list(st); show_prompt(st, 26, "新建日程：标题 | YYYY-MM-DD | HH:MM（可空=全天）| 备注（可空）"); }

/// 小程序中心：列出已安装小程序（标注 WASM 高性能模块）
unsafe fn nmini_list(st: *mut State) {
    let port = sref(st).port;
    let Some(v) = http(port, "GET", "/api/miniapps", None) else { msgbox(st, "读取小程序失败：连不上本机界面服务"); return; };
    let apps = v.get("apps").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    if apps.is_empty() {
        msgbox(st, "🧩 小程序中心：还没有小程序。\n可在「完整功能面板（网页版）」里导入/管理，或调用 POST /api/miniapps/register 注册。\nWASM 高性能小程序支持 Rust / C / C++ 编译的 .wasm，运行前会弹出谨慎运行提示与权限防护。");
        return;
    }
    let mut out = String::new();
    for m in apps.iter() {
        out.push_str(&format!("{} {} v{} {} — {}\n", if m.get("has_wasm").and_then(|x| x.as_bool()).unwrap_or(false) { "⚙" } else { "🧩" }, jget(m, "name"), jget(m, "version"), if m.get("builtin").and_then(|x| x.as_bool()).unwrap_or(false) { "（内置）" } else { "" }, jget(m, "description")));
    }
    msgbox(st, &format!("🧩 小程序中心（共 {} 个）：\n\n{}\nWASM 高性能小程序支持 Rust / C / C++；运行非 WASM/可执行小程序前会弹出风险确认。页面渲染类小程序请在完整功能面板中运行。", apps.len(), out));
}

/// Matrix 联邦互通：先显示配置状态，再弹输入框（config|... 保存配置 / clear 清空 / 直接输入文字=发送到已配置房间）
unsafe fn nmtx_open(st: *mut State) {
    let port = sref(st).port;
    let sub = match http(port, "GET", "/api/matrix", None) {
        Some(v) => format!("服务器：{}\n账号：{}\n房间：{}\nToken：{}", jget(&v, "homeserver"), jget(&v, "user_id"), jget(&v, "room_id"), if v.get("token_set").and_then(|x| x.as_bool()).unwrap_or(false) { "已保存" } else { "未设置" }),
        None => "读取状态失败".to_string(),
    };
    let opts = [
        ("保存配置…", 30u8), ("测试连接（whoami）", 31), ("加入房间…", 32), ("发送消息…", 33), ("拉取新消息（sync）", 34), ("查看历史消息", 35), ("清空配置", 36),
    ];
    // 轻量原生菜单
    let _ = &opts;
    msgbox(st, &format!("🌐 Matrix 联邦互通当前状态：\n{sub}\n\n提示：在下一步输入框里可用：\n· config|homeserver|token|user_id|room_id 保存配置\n· clear 清空\n· 其它任意文字 = 发送到已配置房间\n（测试连接/加入房间/同步/历史 请用 完整功能面板）"));
    show_prompt(st, 28, "Matrix：config|homeserver|token|user_id|room_id 保存配置；clear 清空；或直接输入要发送的文字");
}

/// 话题线程：读取当前会话消息（在输入框里填「回复内容 | 根消息uuid」，uuid 可空=最后一条）
unsafe fn nth_open(st: *mut State) {
    let s = &mut *st;
    if s.conv.is_empty() { msgbox(st, "先在左侧选中一个好友或群，再回复话题"); return; }
    let conv = s.conv.clone();
    let port = s.port;
    let path = format!("/api/messages?conv={}", pct_encode(&conv));
    let msgs = http(port, "GET", &path, None).and_then(|v| v.get("messages").and_then(|x| x.as_array()).cloned()).unwrap_or_default();
    if msgs.is_empty() { msgbox(st, "当前会话还没有消息"); return; }
    let mut out = String::new();
    for m in msgs.iter().rev().take(6) {
        let th = jget(m, "thread");
        let txt: String = jget(m, "text").chars().take(32).collect();
        out.push_str(&format!("{} {}\n   uuid：{}\n", if th.is_empty() { "💬" } else { "↪ 话题回复" }, txt, jget(m, "uuid")));
    }
    msgbox(st, &format!("🧵 话题线程（当前会话最近 6 条，最新在上）：\n\n{}\n下一步输入：回复内容 | 根消息uuid\n（uuid 留空 = 回复最后一条消息；可在完整功能面板里按话题浏览全部回复）", out));
    show_prompt(st, 29, "话题回复：回复内容 | 根消息uuid（uuid 可留空=最新一条）");
}
unsafe fn nth_send(st: *mut State, text: &str, uuid_in: &str) {
    let s = &mut *st;
    if text.trim().is_empty() { return; }
    let conv = s.conv.clone(); let port = s.port;
    let mut root = uuid_in.trim().to_string();
    if root.is_empty() {
        let path = format!("/api/messages?conv={}", pct_encode(&conv));
        if let Some(v) = http(port, "GET", &path, None) {
            if let Some(last) = v.get("messages").and_then(|x| x.as_array()).and_then(|a| a.last()) { root = jget(last, "uuid").to_string(); }
        }
    }
    if root.is_empty() { msgbox(st, "没找到可回复的消息 uuid"); return; }
    let body = serde_json::json!({"conv": conv, "text": text, "thread": root}).to_string();
    match http(port, "POST", "/api/send", Some(&body)) {
        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => { s.last_chat.clear(); load_messages(st); msgbox(st, "已回复到话题"); }
        Some(v) => msgbox(st, &format!("话题回复失败：{}", jget(&v, "error"))),
        None => msgbox(st, "话题回复失败：连不上本机界面服务"),
    }
}

unsafe fn submit_prompt(st: *mut State) {
    let s = &mut *st;
    let kind = s.prompt_kind;
    let input = text_of(s.p_edit).trim().to_string();
    hide_prompt(st);
    if input.is_empty() && kind != 3 {
        return;
    }
    match kind {
        24 => {
            // 我连别人：输入「对方地址 6位码」→ 用 6 位码建立远控会话 → 自动打开应用内全屏观看窗口
            let parts: Vec<&str> = input.split_whitespace().collect();
            let (addr, code) = if parts.last().map(|x| x.len() == 6).unwrap_or(false) && parts.len() >= 2 {
                (parts[..parts.len() - 1].join(" "), parts[parts.len() - 1].to_string())
            } else {
                msgbox(st, "格式：对方地址 6位码，例如 192.168.1.8:17105 ABC123"); return;
            };
            let body = serde_json::json!({"to": addr, "code": code}).to_string();
            match http(s.port, "POST", "/api/remote/join", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    let sid = jget(&v, "session_id").to_string();
                    let host = jget(&v, "host").to_string();
                    let host = if host.is_empty() { addr.clone() } else { host };
                    let perm = jget(&v, "permission").to_string();
                    s.sig.clear(); refresh(st);
                    rdview_open(s.port, &host, &sid);
                    let _ = perm;
                }
                Some(v) => msgbox(st, &format!("连接失败：{}", jget(&v, "error"))),
                None => msgbox(st, "连接失败：连不上本机界面服务"),
            }
        }
        21 => {
            let body = serde_json::json!({"peer": input}).to_string();
            match http(s.port, "POST", "/api/game/start", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, &format!("已进入联机模式。{}", jget(&v, "note"))),
                Some(v) => msgbox(st, &format!("启动联机失败：{}", jget(&v, "error"))),
                None => msgbox(st, "启动联机失败：连不上本机界面服务"),
            }
        }
        22 => {
            let parts: Vec<&str> = input.split_whitespace().collect();
            let port: u16 = parts.first().and_then(|x| x.parse().ok()).unwrap_or(0);
            if port == 0 { msgbox(st, "格式不对：第一项必须是端口号，例如 25565 tcp Minecraft"); return; }
            let proto = match parts.get(1).map(|x| x.to_ascii_lowercase()).as_deref() { Some("udp") => "udp", _ => "tcp" };
            let game = if parts.len() > 2 { parts[2..].join(" ") } else { "自定义服务".into() };
            let body = serde_json::json!({"game": game, "port": port, "proto": proto, "name": ""}).to_string();
            match http(s.port, "POST", "/api/game/register", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => { if let Some(g) = http(s.port, "GET", "/api/game", None) { s.game = Some(g); } msgbox(st, &format!("已登记开服：{game} {}:{proto}，好友扫描即可看到", port)); }
                Some(v) => msgbox(st, &format!("登记失败：{}", jget(&v, "error"))),
                None => msgbox(st, "登记失败：连不上本机界面服务"),
            }
        }
        23 => {
            let mut body = serde_json::Map::new();
            for kv in input.split_whitespace() {
                let Some((k, val)) = kv.split_once('=') else { continue };
                let k = k.trim().trim_start_matches('-');
                let val = val.trim();
                let on = matches!(val.to_ascii_lowercase().as_str(), "on" | "1" | "true" | "yes" | "开");
                match k {
                    "p2p" => { body.insert("p2p".into(), serde_json::json!(on)); }
                    "udp" | "udp_hole" => { body.insert("udp_hole".into(), serde_json::json!(on)); }
                    "tcp" | "tcp_hole" => { body.insert("tcp_hole".into(), serde_json::json!(on)); }
                    "ipv6" => { body.insert("ipv6".into(), serde_json::json!(on)); }
                    "upnp" => { body.insert("upnp".into(), serde_json::json!(on)); }
                    "latency" | "latency_first" => { body.insert("latency_first".into(), serde_json::json!(on)); }
                    "broadcast" | "udp_broadcast" => { body.insert("udp_broadcast".into(), serde_json::json!(on)); }
                    "p2p_only" => { body.insert("p2p_only".into(), serde_json::json!(on)); }
                    "multi_thread" => { body.insert("multi_thread".into(), serde_json::json!(on)); }
                    "private_mode" => { body.insert("private_mode".into(), serde_json::json!(on)); }
                    "protocol" => { body.insert("protocol".into(), serde_json::json!(val.to_ascii_lowercase())); }
                    "mtu" => { body.insert("mtu".into(), serde_json::json!(val.parse::<u64>().unwrap_or(1380))); }
                    _ => {}
                }
            }
            if body.is_empty() { msgbox(st, "没识别到参数。示例：p2p=on udp=on ipv6=on protocol=tcp mtu=1380 upnp=off"); return; }
            match http(s.port, "POST", "/api/lan/params", Some(&serde_json::Value::Object(body).to_string())) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    if let Some(l) = http(s.port, "GET", "/api/lan", None) { s.lan = Some(l); }
                    msgbox(st, &format!("虚拟网参数已保存。{}", jget(&v, "note")));
                }
                Some(v) => msgbox(st, &format!("保存失败：{}", jget(&v, "error"))),
                None => msgbox(st, "保存失败：连不上本机界面服务"),
            }
        }
        9 => {
            let mut body = serde_json::json!({"group": s.conv});
            for kv in input.split(';') {
                let Some((k, val)) = kv.split_once('=') else { continue };
                let k = k.trim(); let val = val.trim();
                match k {
                    "name" => { body["name"] = serde_json::json!(val); }
                    "notice" => { body["notice"] = serde_json::json!(val); }
                    "mode" => { body["mode"] = serde_json::json!(if val.eq_ignore_ascii_case("B") { "B" } else { "A" }); }
                    "words" => {
                        let arr: Vec<String> = val.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
                        body["sensitive_words"] = serde_json::json!(arr);
                    }
                    "admins" => {
                        let arr: Vec<String> = val.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
                        body["admins"] = serde_json::json!(arr);
                    }
                    _ => {}
                }
            }
            match http(s.port, "POST", "/api/groups/update", Some(&body.to_string())) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    s.sig.clear(); refresh(st);
                    msgbox(st, &format!("群设置已更新（版本 {}，通知 {} 人）", jget(&v, "version"), jget(&v, "notified")));
                }
                Some(v) => msgbox(st, &format!("保存失败：{}", jget(&v, "error"))),
                None => msgbox(st, "保存失败：连不上本机界面服务"),
            }
        }
        10 => {
            let body = serde_json::json!({"group": s.conv, "peer": input}).to_string();
            match http(s.port, "POST", "/api/groups/kick", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => { s.sig.clear(); refresh(st); msgbox(st, &format!("已移出：{}", jget(&v, "kicked"))); }
                Some(v) => msgbox(st, &format!("移出失败：{}", jget(&v, "error"))),
                None => msgbox(st, "移出失败：连不上本机界面服务"),
            }
        }
        11 => {
            let body = serde_json::json!({"group": s.conv, "peer": input}).to_string();
            match http(s.port, "POST", "/api/groups/transfer", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => { s.sig.clear(); refresh(st); msgbox(st, &format!("群主已转让给：{}", jget(&v, "new_owner"))); }
                Some(v) => msgbox(st, &format!("转让失败：{}", jget(&v, "error"))),
                None => msgbox(st, "转让失败：连不上本机界面服务"),
            }
        }
        15 => {
            // 成员操作：「mute/unmute/kick/transfer 成员ID前缀」
            let mut it = input.split_whitespace();
            let act = it.next().unwrap_or("");
            let target = it.next().unwrap_or("");
            if target.is_empty() { msgbox(st, "格式：mute/unmute/kick/transfer 成员ID前缀"); return; }
            let (path, body) = match act {
                "mute" => ("/api/groups/mute", serde_json::json!({"group": s.conv, "peer": target, "muted": true, "minutes": 0})),
                "unmute" => ("/api/groups/mute", serde_json::json!({"group": s.conv, "peer": target, "muted": false, "minutes": 0})),
                "kick" => ("/api/groups/kick", serde_json::json!({"group": s.conv, "peer": target})),
                "transfer" => ("/api/groups/transfer", serde_json::json!({"group": s.conv, "peer": target})),
                _ => { msgbox(st, "未知动作：可用 mute / unmute / kick / transfer"); return; }
            };
            match http(s.port, "POST", path, Some(&body.to_string())) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => { s.sig.clear(); refresh(st); msgbox(st, "成员操作成功"); }
                Some(v) => msgbox(st, &format!("操作失败：{}", jget(&v, "error"))),
                None => msgbox(st, "操作失败：连不上本机界面服务"),
            }
        }
        20 => {
            let gid = s.conv.clone();
            if gid.is_empty() || s.conv_kind != 2 { msgbox(st, "先在左边选一个群聊"); return; }
            let (nat, cus) = match input.split_once('|') {
                Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
                None => (input.trim().to_string(), String::new()),
            };
            let custom: Vec<String> = cus.split(|c| c == ';' || c == '；' || c == '\n')
                .map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
            let body = serde_json::json!({"group": gid, "rules": nat, "custom_rules": custom}).to_string();
            match http(s.port, "POST", "/api/groups/update", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    s.sig.clear(); refresh(st);
                    let mut m = format!("群规则已保存并分发给成员（版本 {}，通知 {} 人）\n识别结果：{}", jget(&v, "version"), jget(&v, "notified"), jget(&v, "rules_summary"));
                    let notes: Vec<String> = v.get("rules_notes").and_then(|x| x.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default();
                    if !notes.is_empty() { m.push_str(&format!("\n仅记录（无法自动拦截）：{}", notes.join("；"))); }
                    msgbox(st, &m);
                }
                Some(v) => msgbox(st, &format!("保存失败：{}", jget(&v, "error"))),
                None => msgbox(st, "保存失败：连不上本机界面服务"),
            }
        }
        19 => {
            let path = input.trim().to_string();
            match std::fs::read(&path) {
                Ok(data) => {
                    let name = std::path::Path::new(&path).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "avatar.bmp".into());
                    let api = format!("/api/avatar?name={}", url_enc(&name));
                    match http_raw(s.port, &api, &data) {
                        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                            s.my_avatar_hash.clear();
                            refresh(st);
                            let aw = v.get("width").and_then(|x| x.as_u64()).unwrap_or(0);
                            let ah = v.get("height").and_then(|x| x.as_u64()).unwrap_or(0);
                            msgbox(st, &format!("头像已设置（{aw}×{ah}），并已同步为软件图标和好友可见头像。"));
                        }
                        Some(v) => msgbox(st, &format!("头像设置失败：{}", jget(&v, "error"))),
                        None => msgbox(st, "头像设置失败：连不上本机界面服务"),
                    }
                }
                Err(e) => msgbox(st, &format!("读取图片失败：{e}")),
            }
        }
        16 => {
            let body = serde_json::json!({"name": input}).to_string();
            match http(s.port, "POST", "/api/profile", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, &format!("昵称已改为：{}", jget(&v, "name"))),
                Some(v) => msgbox(st, &format!("修改失败：{}", jget(&v, "error"))),
                None => msgbox(st, "修改失败：连不上本机界面服务"),
            }
        }
        18 => {
            let body = serde_json::json!({"name": input}).to_string();
            match http(s.port, "POST", "/api/lan/rename", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    if let Some(v2) = http(s.port, "GET", "/api/lan", None) { s.lan = Some(v2); }
                    msgbox(st, &format!("虚拟局域网已改名为：{}", jget(&v, "name")));
                }
                Some(v) => msgbox(st, &format!("改名失败：{}", jget(&v, "error"))),
                None => msgbox(st, "改名失败：连不上本机界面服务"),
            }
        }
        17 => {
            let on = match input.trim().to_ascii_lowercase().as_str() {
                "on" | "1" | "true" | "开" | "开启" => true,
                "off" | "0" | "false" | "关" | "关闭" => false,
                _ => { msgbox(st, "请输入 on 或 off"); return; }
            };
            let body = serde_json::json!({"public_mesh": on}).to_string();
            match http(s.port, "POST", "/api/settings", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    let addr = jget(&v, "public_addr").to_string();
                    let note = jget(&v, "note").to_string();
                    msgbox(st, &format!("虚拟局域网已{}。虚拟地址：{}\n{}\n提示：重启 FXQE 后生效。", if on { "开启" } else { "关闭" }, addr, note));
                }
                Some(v) => msgbox(st, &format!("保存失败：{}", jget(&v, "error"))),
                None => msgbox(st, "保存失败：连不上本机界面服务"),
            }
        }
        12 => remote_prompt_cmd(st, &input),
        13 => folder_prompt_cmd(st, &input),
        14 => {
            let gid = s.conv.clone();
            let peers: Vec<String> = input.split(|c: char| c == ',' || c == '，' || c == ' ' || c == '\n' || c == ';').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
            if peers.is_empty() { msgbox(st, "先填写好友 ID 前缀"); return; }
            let body = serde_json::json!({"group": gid, "peers": peers}).to_string();
            match http(s.port, "POST", "/api/groups/add_members", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    let added = v.get("added").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                    let notified = v.get("notified").and_then(|x| x.as_u64()).unwrap_or(0);
                    let total = v.get("members").and_then(|x| x.as_u64()).unwrap_or(0);
                    let mut fails = String::new();
                    if let Some(arr) = v.get("results").and_then(|x| x.as_array()) {
                        for r in arr {
                            if !r.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                                fails.push_str(&format!("\n· {}：{}", r.get("name").and_then(|x| x.as_str()).unwrap_or(""), r.get("error").and_then(|x| x.as_str()).unwrap_or("失败")));
                            }
                        }
                    }
                    s.last_chat.clear();
                    msgbox(st, &format!("已加入 {added} 人，已通知 {notified} 人，当前群成员 {total} 人{}", if fails.is_empty() { String::new() } else { format!("\n未成功：{fails}") }));
                }
                Some(v) => msgbox(st, &format!("拉进群失败：{}", jget(&v, "error"))),
                None => msgbox(st, "拉进群失败：连不上本机界面服务"),
            }
        }
        6 => {
            if std::path::Path::new(&input).is_file() {
                let body = serde_json::json!({"conv": s.conv, "path": input}).to_string();
                match http(s.port, "POST", "/api/file/send", Some(&body)) {
                    Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                        s.last_chat.clear();
                        load_messages(st);
                        msgbox(st, &format!("已加密发送：{}", input));
                    }
                    Some(v) => msgbox(st, &format!("发送失败：{}", jget(&v, "error"))),
                    None => msgbox(st, "发送失败：连不上本机界面服务"),
                }
            } else {
                // 不是本地文件就当作表情/emoji 文本走普通加密文本消息
                let (path, body) = if s.conv_kind == 2 {
                    ("/api/group/send", serde_json::json!({"group": s.conv, "text": input}).to_string())
                } else {
                    ("/api/send", serde_json::json!({"conv": s.conv, "text": input}).to_string())
                };
                match http(s.port, "POST", path, Some(&body)) {
                    Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                        s.last_chat.clear();
                        load_messages(st);
                        msgbox(st, "已作为表情/文本发送");
                    }
                    Some(v) => msgbox(st, &format!("发送失败：{}", jget(&v, "error"))),
                    None => msgbox(st, "发送失败：连不上本机界面服务"),
                }
            }
        }
        7 => {
            let body = serde_json::json!({"name": input}).to_string();
            match http(s.port, "POST", "/api/file/open", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    let p = jget(&v, "path").to_string();
                    msgbox(st, &format!("已交给系统默认外部程序打开：{p}"));
                }
                Some(v) => msgbox(st, &format!("打开失败：{}", jget(&v, "error"))),
                None => msgbox(st, "打开失败：连不上本机界面服务"),
            }
        }
        8 => {
            let mut body = serde_json::json!({});
            for kv in input.split(';') {
                if let Some((k, v)) = kv.split_once('=') {
                    let k = k.trim();
                    match k {
                        "player" => { body["call_player"] = serde_json::json!(v.trim()); }
                        "capture" => { body["call_capture"] = serde_json::json!(v.trim()); }
                        "screen" => { body["screen_capture"] = serde_json::json!(v.trim()); }
                        _ => {}
                    }
                }
            }
            match http(s.port, "POST", "/api/settings", Some(&body.to_string())) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, "已完成外部程序设置（采集/播放/看屏命令可用 ffmpeg/ffplay 或自定义命令）"),
                Some(v) => msgbox(st, &format!("保存失败：{}", jget(&v, "error"))),
                None => msgbox(st, "保存失败：连不上本机界面服务"),
            }
        }
        5 => {
            let mut parts = input.split_whitespace();
            let raw = parts.next().unwrap_or("");
            let nm = parts.collect::<Vec<_>>().join(" ");
            let url = if raw.contains("://") { raw.to_string() } else { format!("tcp://{raw}") };
            let mut url = match fxqe_core::nodes::normalize_url(&url) {
                Ok(u) => u,
                Err(e) => { msgbox(st, &format!("加节点失败：{e}")); return; }
            };
            match http(s.port, "GET", "/api/nodes", None) {
                Some(v0) => {
                    let mut arr = v0.get("nodes").and_then(|x| x.as_array()).cloned().unwrap_or_default();
                    if arr.iter().any(|n| jget(n, "url") == url) {
                        msgbox(st, "这个地址已经在清单里");
                        return;
                    }
                    arr.push(serde_json::json!({
                        "url": url, "name": if nm.is_empty() { url.clone() } else { nm.clone() },
                        "source": "user", "relay": true, "enabled": true, "note": "电脑端手动添加"
                    }));
                    let body = serde_json::json!({"nodes": arr}).to_string();
                    match http(s.port, "POST", "/api/nodes", Some(&body)) {
                        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => { s.sig.clear(); refresh(st); }
                        Some(v) => msgbox(st, &format!("加节点失败：{}", jget(&v, "error"))),
                        None => msgbox(st, "加节点失败：连不上本机界面服务"),
                    }
                }
                None => msgbox(st, "加节点失败：连不上本机界面服务"),
            }
        }
        4 => {
            let body = serde_json::json!({"name": input}).to_string();
            match http(s.port, "POST", "/api/group", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    s.sig.clear();
                    refresh(st);
                    msgbox(st, &format!("群聊已创建：{}", input));
                }
                Some(v) => msgbox(st, &format!("建群失败：{}", jget(&v, "error"))),
                None => msgbox(st, "建群失败：连不上本机界面服务"),
            }
        }
        3 => {
            let body = serde_json::json!({"rendezvous_server": input}).to_string();
            match http(s.port, "POST", "/api/settings", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    let saved = jget(&v, "rendezvous_server").to_string();
                    let msg = if saved.is_empty() { "已清除汇聚服务器设置".to_string() } else { format!("已保存汇聚服务器：{saved}") };
                    msgbox(st, &msg);
                }
                Some(v) => msgbox(st, &format!("保存失败：{}", jget(&v, "error"))),
                None => msgbox(st, "保存失败：连不上本机界面服务"),
            }
        }
        1 => {
            let mut parts = input.split_whitespace();
            let a = parts.next().unwrap_or("");
            let b = parts.next().unwrap_or("");
            let name = parts.collect::<Vec<_>>().join(" ");
            let (pid, addr) = if a.starts_with("fxqe://") {
                (a, b)
            } else if b.is_empty() && a.contains(':') {
                ("", a)
            } else {
                (a, b)
            };
            let body = serde_json::json!({"peer_id": pid, "addr": addr, "name": name}).to_string();
            match http(s.port, "POST", "/api/friends/add", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    s.sig.clear();
                    switch_tab(st, 0);
                    let who = { let nm = jget(&v, "name").to_string(); let pid2 = jget(&v, "peer_id").to_string(); if nm.is_empty() { pid2.chars().take(8).collect::<String>() } else { nm } };
                    msgbox(st, &format!("好友已添加：{who}\n地址：{}", jget(&v, "addr")));
                }
                Some(v) => msgbox(st, &format!("加好友失败：{}", jget(&v, "error"))),
                None => msgbox(st, "加好友失败：连不上本机界面服务"),
            }
        }
        2 => {
            let body = if input.starts_with("fxqe://") {
                serde_json::json!({"group": input}).to_string()
            } else {
                let mut parts = input.split_whitespace();
                let g = parts.next().unwrap_or("");
                let a = parts.next().unwrap_or("");
                serde_json::json!({"group": g, "addr": a}).to_string()
            };
            match http(s.port, "POST", "/api/groups/join", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    s.sig.clear();
                    refresh(st);
                }
                Some(v) => msgbox(st, &format!("加群失败：{}", jget(&v, "error"))),
                None => msgbox(st, "加群失败：连不上本机界面服务"),
            }
        }
        _ => {}
        25 => native_search(st, &input),
        26 => {
            // 新建日程：标题 | YYYY-MM-DD | HH:MM（可空）| 备注（可空）
            let parts: Vec<&str> = input.split('|').map(|x| x.trim()).collect();
            let title = parts.first().copied().unwrap_or("");
            let date = parts.get(1).copied().unwrap_or("");
            let time = parts.get(2).copied().unwrap_or("");
            let note = parts.get(3).copied().unwrap_or("");
            let body = serde_json::json!({"title": title, "date": date, "time": time, "note": note}).to_string();
            match http(s.port, "POST", "/api/calendar/add", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => { ncal_list(st); }
                Some(v) => msgbox(st, &format!("保存日程失败：{}", jget(&v, "error"))),
                None => msgbox(st, "保存日程失败：连不上本机界面服务"),
            }
        }
        27 => nmini_list(st),
        28 => {
            // Matrix：config|homeserver|token|user_id|room_id  或直接输入文字=发到已配置房间；schedule 清空：clear
            let t = input.trim();
            if let Some(rest) = t.strip_prefix("config|") {
                let p: Vec<&str> = rest.split('|').map(|x| x.trim()).collect();
                let body = serde_json::json!({"homeserver": p.first().copied().unwrap_or(""), "token": p.get(1).copied().unwrap_or(""), "user_id": p.get(2).copied().unwrap_or(""), "room_id": p.get(3).copied().unwrap_or("")}).to_string();
                match http(s.port, "POST", "/api/matrix/config", Some(&body)) {
                    Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, "Matrix 配置已保存"),
                    Some(v) => msgbox(st, &format!("保存失败：{}", jget(&v, "error"))),
                    None => msgbox(st, "保存失败：连不上本机界面服务"),
                }
            } else if t == "clear" {
                match http(s.port, "POST", "/api/matrix/clear", Some("{}")) {
                    Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, "已清空 Matrix 配置与历史"),
                    _ => msgbox(st, "清空失败"),
                }
            } else {
                let cfg = http(s.port, "GET", "/api/matrix", None);
                let room = cfg.as_ref().map(|v| jget(v, "room_id").to_string()).unwrap_or_default();
                if room.is_empty() { msgbox(st, "还没配置 Matrix 房间：先输入 config|homeserver|token|user_id|room_id 保存"); return; }
                let body = serde_json::json!({"room": room, "text": t}).to_string();
                match http(s.port, "POST", "/api/matrix/send", Some(&body)) {
                    Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, "已发送到 Matrix 房间"),
                    Some(v) => msgbox(st, &format!("发送失败：{}", jget(&v, "error"))),
                    None => msgbox(st, "发送失败：连不上本机界面服务"),
                }
            }
        }
        29 => {
            // 话题回复：回复内容 | 根消息 uuid（uuid 留空=回复当前会话最后一条）
            let (text, uuid_in) = match input.split_once('|') { Some((a, b)) => (a.trim().to_string(), b.trim().to_string()), None => (input.clone(), String::new()) };
            nth_send(st, &text, &uuid_in);
        }
    }
}


// ---------------------------------------------------------------------------
// 「我的二维码」：从 /api/qr 取点阵，画成 24 位 BMP，再用 STATIC+SS_BITMAP 显示
// ---------------------------------------------------------------------------
const SS_BITMAP: u32 = 0x000E;
const STM_SETIMAGE: u32 = 0x0172;
const LR_LOADFROMFILE: u32 = 0x0010;

struct QrWin {
    bmp: *mut c_void,
}
unsafe extern "system" fn qr_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN | WM_KEYDOWN | WM_CLOSE => { DestroyWindow(hwnd); 0 }
        WM_DESTROY => {
            let w = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut QrWin;
            if !w.is_null() {
                let b = (*w).bmp;
                if !b.is_null() { DeleteObject(b as HGDIOBJ); }
                drop(Box::from_raw(w));
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// 直接在内存里画 32 位 DIB（白底黑块，带 4 模块静区），不经过临时文件，避免 Windows 上 LoadImage 失败
unsafe fn qr_dib(rows: &[String], size: usize) -> (*mut c_void, i32) {
    if size == 0 || rows.len() < size { return (std::ptr::null_mut(), 0); }
    let quiet = 4usize;
    let total = size + quiet * 2;
    let scale = (420 / total).max(3);
    let px = (total * scale) as i32;
    let bi = BitmapInfoHeader {
        biSize: std::mem::size_of::<BitmapInfoHeader>() as u32,
        biWidth: px, biHeight: -px, /* 负高度 = 自上而下 */
        biPlanes: 1, biBitCount: 32, biCompression: 0, biSizeImage: 0,
        biXPelsPerMeter: 0, biYPelsPerMeter: 0, biClrUsed: 0, biClrImportant: 0,
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    let hbmp = CreateDIBSection(std::ptr::null_mut(), &bi, 0 /* DIB_RGB_COLORS */, &mut bits, std::ptr::null_mut(), 0);
    if hbmp.is_null() || bits.is_null() { return (std::ptr::null_mut(), 0); }
    let n = (px as usize) * (px as usize);
    let buf = bits as *mut u8;
    for i in 0..n { *buf.add(i * 4) = 0xFF; *buf.add(i * 4 + 1) = 0xFF; *buf.add(i * 4 + 2) = 0xFF; *buf.add(i * 4 + 3) = 0xFF; }
    let pxs = px as usize;
    for y in 0..pxs {
        let my = y / scale;
        if my < quiet || my >= quiet + size { continue; }
        let sy = my - quiet;
        let row = rows.get(sy).map(|s| s.as_str()).unwrap_or("");
        let rb = row.as_bytes();
        for x in 0..pxs {
            let mx = x / scale;
            if mx < quiet || mx >= quiet + size { continue; }
            let sx = mx - quiet;
            if rb.get(sx).copied() == Some(b'1') {
                let off = (y * pxs + x) * 4;
                *buf.add(off) = 0; *buf.add(off + 1) = 0; *buf.add(off + 2) = 0; *buf.add(off + 3) = 0xFF;
            }
        }
    }
    (hbmp, px)
}

/// 写 24 位 BMP（白底黑块，带 4 模块静区）
fn write_qr_bmp(rows: &[String], size: usize, path: &std::path::Path) -> bool {
    if size == 0 || rows.len() < size { return false; }
    let quiet = 4usize;
    let total = size + quiet * 2;
    let scale = (420 / total).max(3);
    let px = total * scale;
    let row_bytes = (px * 3 + 3) / 4 * 4;
    let data_len = row_bytes * px;
    let file_len = 54 + data_len;
    let mut buf = vec![0xFFu8; file_len];
    // BMP 头部
    buf[0] = b'B'; buf[1] = b'M';
    buf[2..6].copy_from_slice(&(file_len as u32).to_le_bytes());
    buf[10..14].copy_from_slice(&54u32.to_le_bytes());
    buf[14..18].copy_from_slice(&40u32.to_le_bytes());
    buf[18..22].copy_from_slice(&(px as i32).to_le_bytes());
    buf[22..26].copy_from_slice(&(px as i32).to_le_bytes());
    buf[26..28].copy_from_slice(&1u16.to_le_bytes());
    buf[28..30].copy_from_slice(&24u16.to_le_bytes());
    buf[30..34].copy_from_slice(&0u32.to_le_bytes()); // BI_RGB 不压缩（原先把 data_len 写进压缩字段导致图片全黑）
    buf[34..38].copy_from_slice(&(data_len as u32).to_le_bytes()); // biSizeImage
    // 像素（BMP 自下而上）
    for y in 0..px {
        let by = px - 1 - y;
        let row_off = 54 + by * row_bytes;
        let my = y / scale;
        if my < quiet || my >= quiet + size { continue; }
        let sy = my - quiet;
        let row = rows.get(sy).map(|s| s.as_str()).unwrap_or("");
        let rb = row.as_bytes();
        for x in 0..px {
            let mx = x / scale;
            if mx < quiet || mx >= quiet + size { continue; }
            let sx = mx - quiet;
            if rb.get(sx).copied() == Some(b'1') {
                let off = row_off + x * 3;
                buf[off] = 0; buf[off + 1] = 0; buf[off + 2] = 0;
            }
        }
    }
    std::fs::write(path, &buf).is_ok()
}

unsafe fn show_my_qr(st: *mut State) {
    let port = sref(st).port;
    let Some(me) = http(port, "GET", "/api/me", None) else { msgbox(st, "连不上本机界面服务"); return; };
    let text = jget(&me, "friend_qr").to_string();
    if text.is_empty() { msgbox(st, "没有取到二维码内容"); return; }
    let sub = format!("我的网络 ID：{}", jget(&me, "peer_id"));
    show_qr_any(st, &text, "FXQE — 我的二维码（扫一扫加好友）", &sub);
}

/// 通用二维码窗口：好友码 / 群码 / 一次性邀请码共用
unsafe fn show_qr_any(st: *mut State, text: &str, title: &str, bottom: &str) {
    let port = sref(st).port;
    let enc = url_encode(text);
    let Some(q) = http(port, "GET", &format!("/api/qr?text={enc}"), None) else { msgbox(st, "二维码生成失败：连不上本机界面服务"); return; };
    if !q.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
        msgbox(st, &format!("二维码生成失败：{}", jget(&q, "error")));
        return;
    }
    let size = q.get("size").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
    let rows: Vec<String> = q.get("rows").and_then(|x| x.as_array())
        .map(|a| a.iter().map(|v| v.as_str().unwrap_or("").to_string()).collect())
        .unwrap_or_default();
    let mut hsh: u64 = 1469598103934665603;
    for b in text.as_bytes() { hsh ^= *b as u64; hsh = hsh.wrapping_mul(1099511628211); }
    let path = std::env::temp_dir().join(format!("fxqe_qr_{:x}.bmp", hsh));
    let path_s = path.to_string_lossy().to_string();

    let hinst = GetModuleHandleW(std::ptr::null());
    let cls_name = w("FxqeQrWnd");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0x0003,
        lpfnWndProc: Some(qr_wndproc),
        cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
        hIcon: std::ptr::null_mut(),
        hCursor: LoadCursorW(std::ptr::null_mut(), 32512 as *const u16),
        hbrBackground: 6 as HBRUSH,
        lpszMenuName: std::ptr::null(),
        lpszClassName: cls_name.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    let _ = RegisterClassExW(&wc);
    // 优先直接在内存里生成 DIB，不依赖临时文件与图片解码器
    let (mut hbmp, mut px) = qr_dib(&rows, size);
    if hbmp.is_null() {
        if !write_qr_bmp(&rows, size, &path) { msgbox(st, "生成二维码图片失败"); return; }
        hbmp = LoadImageW(hinst, w(&path_s).as_ptr(), 0 /* IMAGE_BITMAP */, 0, 0, LR_LOADFROMFILE);
        px = 420;
    }
    if hbmp.is_null() { msgbox(st, "加载二维码图片失败"); return; }
    let img_side = px.clamp(240, 520);
    let win_w = img_side + 48;
    let win_h = 40 + img_side + 58;
    let sw = GetSystemMetrics(0);
    let sh = GetSystemMetrics(1);
    let hwnd = CreateWindowExW(
        0x0000_0008 /* WS_EX_TOPMOST */,
        cls_name.as_ptr(),
        w(title).as_ptr(),
        WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
        (sw - win_w) / 2, (sh - win_h) / 2, win_w, win_h,
        std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null_mut(),
    );
    if hwnd.is_null() { DeleteObject(hbmp as HGDIOBJ); msgbox(st, "二维码窗口创建失败"); return; }
    let qw = Box::into_raw(Box::new(QrWin { bmp: hbmp }));
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, qw as isize);
    let htext = CreateWindowExW(0, w("STATIC").as_ptr(), w("让对方用 FXQE 扫一扫识别；点窗口关闭").as_ptr(),
        WS_CHILD | WS_VISIBLE, 12, 8, win_w - 24, 24, hwnd, std::ptr::null_mut(), hinst, std::ptr::null_mut());
    let _ = htext;
    let himg = CreateWindowExW(0, w("STATIC").as_ptr(), std::ptr::null(), WS_CHILD | WS_VISIBLE | SS_BITMAP,
        24, 38, img_side, img_side, hwnd, std::ptr::null_mut(), hinst, std::ptr::null_mut());
    SendMessageW(himg, STM_SETIMAGE, 0 /* IMAGE_BITMAP */, hbmp as isize);
    let hid = CreateWindowExW(0, w("STATIC").as_ptr(), w(bottom).as_ptr(), WS_CHILD | WS_VISIBLE,
        12, 38 + img_side + 4, win_w - 24, 42, hwnd, std::ptr::null_mut(), hinst, std::ptr::null_mut());
    let _ = hid;
    ShowWindow(hwnd, 5);
    UpdateWindow(hwnd);
    SetForegroundWindow(hwnd);
}

/// 群成员列表 + 管理（禁言/解除/移出/转让群主）
unsafe fn members_cmd(st: *mut State) {
    let (kind, gid) = { let r = sref(st); (r.conv_kind, r.conv.clone()) };
    if gid.is_empty() || kind != 2 { msgbox(st, "先在左边选一个群聊"); return; }
    let path = format!("/api/groups/members?group={}", url_enc(&gid));
    let Some(v) = http(sref(st).port, "GET", &path, None) else { msgbox(st, "读取成员失败：连不上本机界面服务"); return; };
    if !v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) { msgbox(st, &format!("读取成员失败：{}", jget(&v, "error"))); return; }
    let mut list = String::from("群成员（点「确定」后可继续操作）：\n");
    let mut n = 0;
    if let Some(arr) = v.get("members").and_then(|x| x.as_array()) {
        for m in arr {
            n += 1;
            let role = match jget(m, "role") { "owner" => "群主", "admin" => "管理员", _ => "成员" };
            let muted = m.get("muted").and_then(|x| x.as_bool()).unwrap_or(false);
            let me = m.get("me").and_then(|x| x.as_bool()).unwrap_or(false);
            let pid = jget(m, "peer_id");
            list.push_str(&format!("· {} [{}]{} {}  {}\n", jget(m, "name"), role, if muted { " 已禁言" } else { "" }, if me { "（我）" } else { "" }, pid.chars().take(12).collect::<String>()));
        }
    }
    list.push_str(&format!("\n共 {n} 人"));
    msgbox(st, &list);
    show_prompt(st, 15, "群成员操作：输入「动作 成员ID前缀」，动作 = mute / unmute / kick / transfer，回车执行");
}

/// 群二维码窗口
unsafe fn group_qr_cmd(st: *mut State) {
    let (kind, gid) = { let r = sref(st); (r.conv_kind, r.conv.clone()) };
    if gid.is_empty() || kind != 2 { msgbox(st, "先在左边选一个群聊"); return; }
    let Some(v) = http(sref(st).port, "GET", "/api/groups", None) else { msgbox(st, "读取群信息失败：连不上本机界面服务"); return; };
    let g = v.get("groups").and_then(|x| x.as_array()).and_then(|a| a.iter().find(|g| jget(g, "id") == gid)).cloned();
    let Some(g) = g else { msgbox(st, "没有找到这个群"); return; };
    let qr = jget(&g, "qr").to_string();
    if qr.is_empty() { msgbox(st, "这个群没有二维码内容"); return; }
    let bottom = format!("群：{}  {}", jget(&g, "name"), qr);
    show_qr_any(st, &qr, "FXQE — 群二维码（扫码加群）", &bottom);
}

/// 选本地文件发送到当前好友/群（走加密文件通道）
unsafe fn send_file_dialog(st: *mut State) {
    if sref(st).conv.is_empty() { msgbox(st, "先在左边选一个好友或群"); return; }
    let filter: Vec<u16> = "所有文件\0*.*\0图片/视频/音频\0*.png;*.jpg;*.jpeg;*.gif;*.webp;*.bmp;*.mp4;*.mov;*.mkv;*.mp3;*.wav;*.ogg\0\0".encode_utf16().collect();
    let title = w("选择要发送的文件");
    let mut buf: Vec<u16> = vec![0; 1024];
    let mut ofn: OPENFILENAMEW = std::mem::zeroed();
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = sref(st).hwnd;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = 0x0000_0004 /* FILEMUSTEXIST */ | 0x0000_0800 /* PATHMUSTEXIST */ | 0x0008_0000 /* EXPLORER */;
    if GetOpenFileNameW(&mut ofn) == 0 { return; }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..len]);
    if path.is_empty() { return; }
    let conv = sref(st).conv.clone();
    let body = serde_json::json!({"conv": conv, "path": path}).to_string();
    match http(sref(st).port, "POST", "/api/file/send", Some(&body)) {
        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
            sref(st).last_chat.clear();
            load_messages(st);
            msgbox(st, &format!("已加密发送文件：{}", path));
        }
        Some(v) => msgbox(st, &format!("发送文件失败：{}", jget(&v, "error"))),
        None => msgbox(st, "发送文件失败：连不上本机界面服务"),
    }
}

/// 节点行点击：询问是否切换启用/停用
unsafe fn toggle_node(st: *mut State, url: &str, title: &str) {
    let r = MessageBoxW(sref(st).hwnd,
        w(&format!("节点：{title}\n地址：{url}\n\n点「确定」切换 启用 / 停用，点「取消」不动。")).as_ptr(),
        w("FXQE 节点").as_ptr(), 0x0000_0001 /* MB_OKCANCEL */);
    if r != 1 { return; }
    match http(sref(st).port, "GET", "/api/nodes", None) {
        Some(v0) => {
            let mut arr = v0.get("nodes").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            let mut found = false;
            for n in arr.iter_mut() {
                if jget(n, "url") == url {
                    let cur = n.get("enabled").and_then(|x| x.as_bool()).unwrap_or(true);
                    n["enabled"] = serde_json::json!(!cur);
                    found = true;
                }
            }
            if !found { msgbox(st, "节点列表已变化，请刷新"); return; }
            let body = serde_json::json!({"nodes": arr}).to_string();
            match http(sref(st).port, "POST", "/api/nodes", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => { sref(st).sig.clear(); refresh(st); }
                Some(v) => msgbox(st, &format!("保存失败：{}", jget(&v, "error"))),
                None => msgbox(st, "保存失败：连不上本机界面服务"),
            }
        }
        None => msgbox(st, "保存失败：连不上本机界面服务"),
    }
}

/// 探测节点清单里所有 TCP 节点是否在线
unsafe fn probe_nodes(st: *mut State) {
    match http(sref(st).port, "POST", "/api/nodes/probe", Some("{}")) {
        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
            sref(st).node_probe.clear();
            let mut ok = 0usize;
            let mut total = 0usize;
            if let Some(arr) = v.get("probe").and_then(|x| x.as_array()) {
                total = arr.len();
                for p in arr {
                    let url = jget(p, "url").to_string();
                    let stt = jget(p, "state");
                    let text = match stt {
                        "ok" => { ok += 1; format!("在线{}", p.get("rtt").and_then(|x| x.as_u64()).map(|r| format!(" {r}ms")).unwrap_or_default()) }
                        "down" => "离线".to_string(),
                        _ => "非 TCP 未探测".to_string(),
                    };
                    sref(st).node_probe.insert(url, text);
                }
            }
            sref(st).sig.clear();
            refresh(st);
            msgbox(st, &format!("探测完成：在线 {ok} / 共 {total}"));
        }
        Some(v) => msgbox(st, &format!("探测失败：{}", jget(&v, "error"))),
        None => msgbox(st, "探测失败：连不上本机界面服务"),
    }
}

/// 内置帮助速查（不打开浏览器也能看；完整图文版在 /help）
const HELP_TEXT: &str = "FXQE 快速上手\r\n\
=========================\r\n\
【1】加好友（三种）\r\n\
  · 二维码：顶部「我的二维码」会显示真实可扫的二维码图片；\r\n\
    对方在手机端「扫一扫加好友」扫，或复制内容粘到「加好友」\r\n\
  · 邀请码：对方生成一次性邀请码（1 小时、用一次失效）→ 你粘贴\r\n\
  · 直接填：对方 IP:端口（EasyTier 虚拟 IP 如 10.144.144.3:12000）\r\n\
  多地址用英文逗号分隔，会并行竞速，先通者胜。\r\n\
\r\n\
【2】聊天\r\n\
  左边选好友/群 → 底部输入框输入 → 回车或点「发送」。\r\n\
  单聊自动走完整版 Double Ratchet（每条消息独立密钥）；\r\n\
  群聊走群密钥加密，消息前显示 [ENC加密] 表示密文。\r\n\
\r\n\
【3】群\r\n\
  「建群」填群名；「加群」粘群二维码 fxqe://group/…\r\n\
  「群成员」可看成员并禁言/解除/移出/转让；「群二维码」展示可扫码的群码；\r\n\
  「拉友进群」仅群主可用：按提示填好友 ID 前几位（多个用逗号）。\r\n\
  「群管理」支持 name=群名;notice=公告;mode=A或B;words=敏感词;admins=ID前缀\r\n\
\r\n\
【3.5】节点（EasyTier 中转）\r\n\
  「加节点」填「tcp://主机:端口 [名称]」；「测节点」实测在线；\r\n\
  左边「节点」页点某条可切换 启用/停用。\r\n\
\r\n\
【4】只凭网络 ID 加好友\r\n\
  「汇聚设置」填 host:port（双方填同一个汇聚服务器），\r\n\
  之后「加好友」只填对方网络 ID 即可。\r\n\
  汇聚服务器可由任意一方运行：fxqe rendezvous --port 12490\r\n\
\r\n\
【5】EasyTier 组网\r\n\
  启动加 --et；首次会自动进入配置向导（网络名/密钥双方必须一致），\r\n\
  配置保存在数据目录 easytier.toml，之后重配用 --et-setup。\r\n\
  命令行：fxqe et setup / et probe / et online / et update\r\n\
\r\n\
【6】语音/视频通话（走已加密会话）\r\n\
  fxqe call --to 对方ip:端口 --media audio|video\r\n\
  默认 ffmpeg 采集、ffplay 播放；自定义采集用 --input-cmd \"命令\"，\r\n\
  接收端自定义播放器用环境变量 FXQE_CALL_PLAYER。\r\n\
\r\n\
【7】其它启动方式\r\n\
  --browser 只用网页版   --no-open 纯后台\r\n\
  --home 目录  --port 网页端口  --listen 监听端口（一机多实例）\r\n\
\r\n\
【8】完整说明（24 节图文手册，已内嵌在程序里）\r\n\
  菜单里点「帮助」可看本速查；完整版：\r\n\
  浏览器访问 http://127.0.0.1:<网页端口>/help\r\n\
  或命令行 fxqe doc --out 说明.html 导出后用任意浏览器打开。\r\n\
\r\n\
安全提醒：启动口令即私钥密码，忘记无法恢复；\r\n\
公共 EasyTier 节点是第三方免费服务，跨网段建议自建节点。\r\n\
\r\n\
软件开发者：xhy\r\n\
QQ3623149967@qq.com · QQ3623149967\r\n\
有问题请联系我 QQ";

unsafe fn show_help(st: *mut State) {
    // 点「帮助」先弹出开发者信息卡（多第 5 行），关闭后再显示帮助速查
    show_splash(false, 0);
    let s = &mut *st;
    SetWindowTextW(s.chat, w(HELP_TEXT).as_ptr());
    let title = "FXQE — 帮助（速查）";
    SetWindowTextW(s.hwnd, w(title).as_ptr());
    s.conv.clear();
    s.conv_name = "帮助".into();
    s.conv_kind = 0;
}

unsafe fn do_sync(st: *mut State) {
    match http(sref(st).port, "POST", "/api/sync", Some("{}")) {
        Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
            let n = v.get("results").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
            sref(st).sig.clear();
            refresh(st);
            let _ = n;
        }
        Some(v) => msgbox(st, &format!("同步失败：{}", jget(&v, "error"))),
        None => msgbox(st, "同步失败：连不上本机界面服务"),
    }
}

unsafe fn copy_id(st: *mut State) {
    let s = &*st;
    if OpenClipboard(s.hwnd) == 0 {
        return;
    }
    EmptyClipboard();
    let wide: Vec<u16> = s.peer_id.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    let h = GlobalAlloc(0x0002 /* GMEM_MOVEABLE */, bytes);
    if !h.is_null() {
        let p = GlobalLock(h) as *mut u16;
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            GlobalUnlock(h);
            SetClipboardData(CF_UNICODETEXT, h);
        }
    }
    CloseClipboard();
    msgbox(st, "已复制我的网络 ID");
}

// ---------------------------------------------------------------------------
// 简易模态输入框（prompt）
// ---------------------------------------------------------------------------
struct PromptCtx {
    edit: HWND,
    closed: bool,
    ok: bool,
    result: String,
}

thread_local! {
    static PROMPT: RefCell<Option<PromptCtx>> = const { RefCell::new(None) };
}

unsafe extern "system" fn prompt_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let hinst = GetModuleHandleW(std::ptr::null());
            let child = |class: &str, text: &str, style: u32, x: i32, y: i32, ww: i32, hh: i32, id: usize| -> HWND {
                let h = CreateWindowExW(
                    0x0200, w(class).as_ptr(), w(text).as_ptr(), WS_CHILD | WS_VISIBLE | style,
                    x, y, ww, hh, hwnd, id as HMENU, hinst, std::ptr::null_mut(),
                );
                let f = CreateFontW(-15, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w("Microsoft YaHei UI").as_ptr());
                SendMessageW(h, WM_SETFONT, f as WPARAM, 1);
                h
            };
            let secret = PROMPT_SECRET.with(|c| *c.borrow());
            let label = child("STATIC", "", 0, 16, 10, 448, 46, 0);
            let edit = child("EDIT", "", ES_AUTOHSCROLL | if secret { ES_PASSWORD } else { 0 }, 16, 58, 448, 28, 1001);
            let old_ep = SetWindowLongPtrW(edit, GWLP_WNDPROC, dlg_edit_proc as usize as isize);
            OLD_DLG_EDIT_PROC.with(|c| *c.borrow_mut() = old_ep);
            child("BUTTON", "确定", 0, 268, 108, 88, 30, 1);
            child("BUTTON", "取消", 0, 366, 108, 88, 30, 2);
            PROMPT.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    ctx.edit = edit;
                }
            });
            let t = PROMPT_LABEL.with(|l| l.borrow().clone());
            SetWindowTextW(label, w(&t).as_ptr());
            SetFocus(edit);
            0
        }
        WM_COMMAND => {
            let id = wp & 0xFFFF;
            if id == 1 {
                let edit = PROMPT.with(|c| c.borrow().as_ref().map(|x| x.edit).unwrap_or(std::ptr::null_mut()));
                let t = text_of(edit);
                PROMPT.with(|c| {
                    if let Some(ctx) = c.borrow_mut().as_mut() {
                        ctx.result = t;
                        ctx.ok = true;
                    }
                });
                DestroyWindow(hwnd);
            } else if id == 2 {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_TIMER if wp == 1 => {
            KillTimer(hwnd, 1);
            ShowWindow(hwnd, 5);
            SetWindowPos(hwnd, -1isize as HWND, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0040);
            SetFocus(GetDlgItem(hwnd, 1001));
            0
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wp as *mut c_void;
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, rgb(36, 42, 56));
            GetStockObject(0) as LRESULT
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PROMPT.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    ctx.closed = true;
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

thread_local! {
    static PROMPT_LABEL: RefCell<String> = const { RefCell::new(String::new()) };
    static PROMPT_SECRET: RefCell<bool> = const { RefCell::new(false) };
    static OLD_DLG_EDIT_PROC: RefCell<isize> = const { RefCell::new(0) };
}

/// 启动口令对话框的输入框：Enter = 确定
unsafe extern "system" fn dlg_edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN && wp == 0x0D {
        let parent = GetParent(hwnd);
        if !parent.is_null() { PostMessageW(parent, WM_COMMAND, 1, 0); }
        return 0;
    }
    if msg == WM_CHAR && wp == 0x0D { return 0; }
    let old = OLD_DLG_EDIT_PROC.with(|c| *c.borrow());
    CallWindowProcW(old, hwnd, msg, wp, lp)
}

unsafe fn prompt(parent: HWND, title: &str, label: &str, initial: &str) -> Option<String> {
    let hinst = GetModuleHandleW(std::ptr::null());
    let cls = w("FxqePromptWnd");
    // 注册一次即可（重复注册会失败，不影响）
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(prompt_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: std::ptr::null_mut(),
        hCursor: LoadCursorW(std::ptr::null_mut(), 32512 as *const u16),
        hbrBackground: 6 as HBRUSH,
        lpszMenuName: std::ptr::null(),
        lpszClassName: cls.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    RegisterClassExW(&wc);
    PROMPT_LABEL.with(|l| *l.borrow_mut() = label.to_string());
    PROMPT.with(|c| {
        *c.borrow_mut() = Some(PromptCtx {
            edit: std::ptr::null_mut(),
            closed: false,
            ok: false,
            result: String::new(),
        })
    });

    // 定位在主窗口中间
    let (pw, ph) = (480i32, 180i32);
    let (x, y) = if parent.is_null() {
        ((GetSystemMetrics(0) - pw) / 2, (GetSystemMetrics(1) - ph) / 2)
    } else {
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetClientRect(parent, &mut rc);
        (((rc.right - rc.left) - pw) / 2 + 40, ((rc.bottom - rc.top) - ph) / 2 + 40)
    };
    let h = CreateWindowExW(
        0,
        cls.as_ptr(),
        w(title).as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_VISIBLE,
        x, y, pw, ph,
        parent,
        std::ptr::null_mut(),
        hinst,
        std::ptr::null_mut(),
    );
    if h.is_null() {
        return None;
    }
    if !initial.is_empty() {
        let edit = GetDlgItem(h, 1001);
        if !edit.is_null() {
            SetWindowTextW(edit, w(initial).as_ptr());
        }
    }
    if !parent.is_null() {
        EnableWindow(parent, 0);
    }
    ShowWindow(h, 5);
    UpdateWindow(h);
    SetForegroundWindow(h);
    let edit0 = GetDlgItem(h, 1001);
    SetFocus(edit0);
    // 预填内容默认全选：直接打字就是替换（改名/起名/自定义密钥都方便），直接回车就是采用默认值
    if !edit0.is_null() && !initial.is_empty() {
        SendMessageW(edit0, EM_SETSEL, 0, -1);
    }


    let mut msg: MSG = std::mem::zeroed();
    let mut show_tries = 0u32;
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
        // Wine 下首帧可能仍未映射：消息循环跑起来后补几次 ShowWindow，真实 Windows 上重复调用无副作用
        if show_tries < 3 {
            show_tries += 1;
            ShowWindow(h, 5);
        }
        let closed = PROMPT.with(|c| c.borrow().as_ref().map(|x| x.closed).unwrap_or(true));
        if closed {
            break;
        }
    }
    if !parent.is_null() {
        EnableWindow(parent, 1);
        SetForegroundWindow(parent);
    }
    PROMPT.with(|c| c.borrow_mut().take()).and_then(|ctx| if ctx.ok { Some(ctx.result) } else { None })
}

/// 启动口令对话框（无父窗口、屏幕居中）。取消返回 None。

// ---------------------------------------------------------------------------
// 3.3.1 文件库窗口：列出已收文件，右键保存到本地 / 拖出窗口直接保存
// ---------------------------------------------------------------------------
#[repr(C)]
struct OPENFILENAMEW {
    lStructSize: u32,
    hwndOwner: HWND,
    hInstance: HINSTANCE,
    lpstrFilter: *const u16,
    lpstrCustomFilter: *mut u16,
    nMaxCustFilter: u32,
    nFilterIndex: u32,
    lpstrFile: *mut u16,
    nMaxFile: u32,
    lpstrFileTitle: *mut u16,
    nMaxFileTitle: u32,
    lpstrInitialDir: *const u16,
    lpstrTitle: *const u16,
    Flags: u32,
    nFileOffset: u16,
    nFileExtension: u16,
    lpstrDefExt: *const u16,
    lCustData: isize,
    lpfnHook: *const c_void,
    lpTemplateName: *const u16,
    pvReserved: *mut c_void,
    dwReserved: u32,
    FlagsEx: u32,
}
#[repr(C)]
struct GUID { d1: u32, d2: u16, d3: u16, d4: [u8; 8] }
const IID_IDATAOBJECT: GUID = GUID { d1: 0x0000010e, d2: 0, d3: 0, d4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46] };
#[repr(C)]
struct DropSrcVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    qcd: unsafe extern "system" fn(*mut c_void, i32, u32) -> i32,
    gf: unsafe extern "system" fn(*mut c_void, u32) -> i32,
}
#[repr(C)]
struct DropSrc { vtbl: *const DropSrcVtbl }
unsafe extern "system" fn ds_qi(_t: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> i32 {
    if !iid.is_null() && (*iid).d1 == 0x0000010e { *out = std::ptr::null_mut(); }
    0x80004002u32 as i32 // E_NOINTERFACE
}
unsafe extern "system" fn ds_addref(_t: *mut c_void) -> u32 { 1 }
unsafe extern "system" fn ds_release(_t: *mut c_void) -> u32 { 0 }
unsafe extern "system" fn ds_qcd(_t: *mut c_void, esc: i32, key: u32) -> i32 {
    if esc != 0 { return 0x00040101u32 as i32; } // DRAGDROP_S_CANCEL
    if key & 0x0001 == 0 { return 0x00040100u32 as i32; } // DRAGDROP_S_DROP
    0 // S_OK continue
}
unsafe extern "system" fn ds_gf(_t: *mut c_void, _eff: u32) -> i32 { 0x00040102u32 as i32 } // USE_DEFAULTCURSORS
static DROP_VTBL: DropSrcVtbl = DropSrcVtbl { qi: ds_qi, addref: ds_addref, release: ds_release, qcd: ds_qcd, gf: ds_gf };

#[link(name = "comdlg32")]
extern "system" {
    fn GetSaveFileNameW(ofn: *mut OPENFILENAMEW) -> i32;
    fn GetOpenFileNameW(ofn: *mut OPENFILENAMEW) -> i32;
}
#[link(name = "ole32")]
extern "system" {
    fn OleInitialize(pv: *mut c_void) -> i32;
}
#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(hwnd: HWND, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> *mut c_void;
    fn ILCreateFromPathW(path: *const u16) -> *mut c_void;
    fn ILFree(pidl: *mut c_void);
    fn ILFindLastID(pidl: *mut c_void) -> *const c_void;
    fn SHCreateDataObject(parent: *const c_void, cidl: u32, apidl: *const *const c_void, inner: *mut c_void, riid: *const GUID, ppv: *mut *mut c_void) -> i32;
    fn SHDoDragDrop(hwnd: HWND, data: *mut c_void, src: *mut c_void, effect: u32, out_effect: *mut u32) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> i32;
    fn GetKeyState(vk: i32) -> i16;
}

const FW_LIST: i32 = 501;
const FW_SAVE: i32 = 502;
const FW_HINT: i32 = 503;
const LB_GETTEXT: u32 = 0x0189;
const LB_GETTEXTLEN: u32 = 0x018A;
const LB_ITEMFROMPOINT: u32 = 0x01A9;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_CONTEXTMENU: u32 = 0x007B;
const WM_GETMINMAXINFO: u32 = 0x0024;

struct FileWin {
    port: u16,
    hwnd: HWND,
    list: HWND,
    entries: Vec<(String, String, u64)>, // stored, original name, size
    drag_idx: i32,
    drag_armed: bool,
}
thread_local! {
    static FILEWIN: RefCell<*mut FileWin> = const { RefCell::new(std::ptr::null_mut()) };
    static OLD_FLIST_PROC: RefCell<isize> = const { RefCell::new(0) };
    static OLE_READY: RefCell<bool> = const { RefCell::new(false) };
}

unsafe fn fwref<'a>() -> Option<&'a mut FileWin> {
    FILEWIN.with(|c| { let p = *c.borrow(); if p.is_null() { None } else { Some(&mut *p) } })
}

unsafe fn files_dir_path(port: u16) -> std::path::PathBuf {
    // 本机服务的 /api/files 会返回目录，直接解析一次最稳
    if let Some(v) = http(port, "GET", "/api/files", None) {
        if let Some(d) = v.get("dir").and_then(|x| x.as_str()) {
            if !d.is_empty() { return std::path::PathBuf::from(d); }
        }
    }
    fxqe_core::default_home().join("files")
}

unsafe fn save_file_entry(fw: &FileWin, idx: i32) {
    let Some((stored, name, _)) = fw.entries.get(idx as usize) else { return };
    let src = files_dir_path(fw.port).join(stored);
    if !src.exists() { fw_msg(fw.hwnd, "本地文件不存在（可能已被删除）"); return; }
    let mut buf: Vec<u16> = name.encode_utf16().collect();
    buf.resize(1024, 0);
    let title = w("保存文件到本地");
    let mut ofn: OPENFILENAMEW = std::mem::zeroed();
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = fw.hwnd;
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = 0x0000_0002 | 0x0000_0800 | 0x0008_0000; // OVERWRITEPROMPT | PATHMUSTEXIST | EXPLORER
    if GetSaveFileNameW(&mut ofn) == 0 { return; }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    let dest = String::from_utf16_lossy(&buf[..len]);
    match std::fs::copy(&src, &dest) {
        Ok(n) => fw_msg(fw.hwnd, &format!("已保存到本地：\n{dest}\n（{n} 字节）")),
        Err(e) => fw_msg(fw.hwnd, &format!("保存失败：{e}")),
    }
}

unsafe fn start_file_drag(fw: &FileWin, idx: i32) {
    let Some((stored, _, _)) = fw.entries.get(idx as usize) else { return };
    let src = files_dir_path(fw.port).join(stored);
    let Some(src_s) = src.to_str() else { return };
    if !src.exists() { return; }
    let parent = src.parent().and_then(|p| p.to_str()).unwrap_or("");
    OLE_READY.with(|c| { if !*c.borrow() { OleInitialize(std::ptr::null_mut()); *c.borrow_mut() = true; } });
    let full_w = w(&src_s.to_string());
    let parent_w = w(parent);
    let full = ILCreateFromPathW(full_w.as_ptr());
    let par = ILCreateFromPathW(parent_w.as_ptr());
    if full.is_null() || par.is_null() { if !full.is_null() { ILFree(full); } if !par.is_null() { ILFree(par); } return; }
    let child = ILFindLastID(full);
    let apidl = [child];
    let mut data: *mut c_void = std::ptr::null_mut();
    let hr = SHCreateDataObject(par, 1, apidl.as_ptr(), std::ptr::null_mut(), &IID_IDATAOBJECT, &mut data);
    if hr >= 0 && !data.is_null() {
        let mut ds = DropSrc { vtbl: &DROP_VTBL };
        let mut eff: u32 = 0;
        let _ = SHDoDragDrop(fw.hwnd, data, &mut ds as *mut DropSrc as *mut c_void, 1, &mut eff);
        // Release IDataObject
        let vt = *(data as *const *const usize);
        let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vt.add(2));
        release(data);
    }
    ILFree(full);
    ILFree(par);
}

unsafe extern "system" fn file_list_subclass(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let old = OLD_FLIST_PROC.with(|c| *c.borrow());
    match msg {
        WM_LBUTTONDOWN => {
            if let Some(fw) = fwref() {
                let idx = SendMessageW(hwnd, LB_ITEMFROMPOINT, 0, lp);
                fw.drag_idx = (idx & 0xFFFF) as i32;
                fw.drag_armed = (idx >> 16) == 0;
            }
            let r = CallWindowProcW(old, hwnd, msg, wp, lp);
            return r;
        }
        WM_MOUSEMOVE => {
            if let Some(fw) = fwref() {
                if fw.drag_armed && fw.drag_idx >= 0 && (wp & 1) != 0 {
                    // 读取按键状态（鼠标左键）
                    if GetKeyState(1) < 0 || (wp & 1) != 0 {
                        fw.drag_armed = false;
                        start_file_drag(fw, fw.drag_idx);
                    }
                }
            }
        }
        WM_LBUTTONUP => { if let Some(fw) = fwref() { fw.drag_armed = false; } }
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            if let Some(fw) = fwref() {
                let mut sel: i32 = -1;
                if msg == WM_RBUTTONUP {
                    let idx = SendMessageW(hwnd, LB_ITEMFROMPOINT, 0, lp);
                    sel = (idx & 0xFFFF) as i32;
                    if (idx >> 16) != 0 { sel = -1; }
                    if sel >= 0 { SendMessageW(hwnd, LB_SETCURSEL, sel as WPARAM, 0); }
                } else { sel = SendMessageW(hwnd, LB_GETCURSEL, 0, 0) as i32; }
                if sel >= 0 && (sel as usize) < fw.entries.len() {
                    let menu = CreatePopupMenu();
                    AppendMenuW(menu, 0, 1, w("保存文件到本地…").as_ptr());
                    AppendMenuW(menu, 0, 2, w("用外部程序打开").as_ptr());
                    AppendMenuW(menu, 0, 4, w("发送到当前聊天会话").as_ptr());
                    AppendMenuW(menu, 0, 3, w("删除本地文件库中的这个文件（仅本地）").as_ptr());
                    let mut pt = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut pt);
                    SetForegroundWindow(fw.hwnd);
                    let cmd = TrackPopupMenu(menu, 0x0100 | 0x0002, pt.x, pt.y, 0, fw.hwnd, std::ptr::null_mut());
                    DestroyMenu(menu);
                    match cmd {
                        1 => save_file_entry(fw, sel),
                        2 => { let stored = fw.entries[sel as usize].0.clone(); let body = serde_json::json!({"name": stored}).to_string(); let _ = http(fw.port, "POST", "/api/file/open", Some(&body)); }
                        3 => {
                            let stored = fw.entries[sel as usize].0.clone();
                            let body = serde_json::json!({"name": stored}).to_string();
                            if let Some(v) = http(fw.port, "POST", "/api/file/delete", Some(&body)) {
                                if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) { refresh_files_window(fw); }
                            }
                        }
                        4 => {
                            let stored = fw.entries[sel as usize].0.clone();
                            let (conv, cname) = MAIN_STATE.with(|c| { let p = *c.borrow(); if p.is_null() { (String::new(), String::new()) } else { let st = &mut *p; (st.conv.clone(), st.conv_name.clone()) } });
                            if conv.is_empty() { fw_msg(fw.hwnd, "先在主窗口左边选一个好友或群"); return 0; }
                            let body = serde_json::json!({"conv": conv, "stored": stored}).to_string();
                            match http(fw.port, "POST", "/api/file/send", Some(&body)) {
                                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                                    let g = v.get("group").and_then(|x| x.as_bool()).unwrap_or(false);
                                    if g { fw_msg(fw.hwnd, &format!("已分发给 {} 位在线群成员", v.get("ok_count").and_then(|x| x.as_u64()).unwrap_or(0))); }
                                    else { fw_msg(fw.hwnd, &format!("已发送给：{cname}")); }
                                }
                                Some(v) => fw_msg(fw.hwnd, &format!("发送失败：{}", jget(&v, "error"))),
                                None => fw_msg(fw.hwnd, "发送失败：连不上本机界面服务"),
                            }
                        }
                        _ => {}
                    }
                }
            }
            return 0;
        }
        _ => {}
    }
    CallWindowProcW(old, hwnd, msg, wp, lp)
}

unsafe fn refresh_files_window(fw: &mut FileWin) {
    fw.entries.clear();
    SendMessageW(fw.list, LB_RESETCONTENT, 0, 0);
    if let Some(v) = http(fw.port, "GET", "/api/files", None) {
        if let Some(arr) = v.get("files").and_then(|x| x.as_array()) {
            for f in arr {
                let stored = jget(f, "stored").to_string();
                let name = jget(f, "name").to_string();
                let size = f.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
                let line = format!("{}   ({} KB)", name, size / 1024);
                SendMessageW(fw.list, LB_ADDSTRING, 0, w(&line).as_ptr() as LPARAM);
                fw.entries.push((stored, name, size));
            }
        }
    }
    if fw.entries.is_empty() {
        SendMessageW(fw.list, LB_ADDSTRING, 0, w("（文件库为空：收到的文件、图片、视频会出现在这里）").as_ptr() as LPARAM);
    }
}

unsafe extern "system" fn files_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let fw_ptr = *(lp as *const *mut FileWin);
            FILEWIN.with(|c| *c.borrow_mut() = fw_ptr);
            let fw = &mut *fw_ptr;
            fw.hwnd = hwnd;
            let hinst = GetModuleHandleW(std::ptr::null());
            let font = CreateFontW(-15, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w("Microsoft YaHei UI").as_ptr());
            let hint = CreateWindowExW(0, w("STATIC").as_ptr(), w("左键拖住文件拖出窗口到桌面/文件夹即可保存；右键文件可选择「保存文件到本地…」").as_ptr(), WS_CHILD | WS_VISIBLE, 8, 8, 620, 22, hwnd, FW_HINT as HMENU, hinst, std::ptr::null_mut());
            SendMessageW(hint, WM_SETFONT, font as WPARAM, 1);
            let list = CreateWindowExW(0x0200, w("LISTBOX").as_ptr(), w("").as_ptr(), WS_CHILD | WS_VISIBLE | WS_VSCROLL | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | WS_BORDER, 8, 34, 620, 360, hwnd, FW_LIST as HMENU, hinst, std::ptr::null_mut());
            SendMessageW(list, WM_SETFONT, font as WPARAM, 1);
            fw.list = list;
            let old = SetWindowLongPtrW(list, GWLP_WNDPROC, file_list_subclass as usize as isize);
            OLD_FLIST_PROC.with(|c| *c.borrow_mut() = old);
            let btn = CreateWindowExW(0, w("BUTTON").as_ptr(), w("保存选中文件到本地…").as_ptr(), WS_CHILD | WS_VISIBLE, 8, 404, 160, 30, hwnd, FW_SAVE as HMENU, hinst, std::ptr::null_mut());
            SendMessageW(btn, WM_SETFONT, font as WPARAM, 1);
            refresh_files_window(fw);
            0
        }
        WM_SIZE => {
            if let Some(fw) = fwref() {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let cw = (rc.right - rc.left).max(100); let ch = (rc.bottom - rc.top).max(100);
                if let Some(h) = fw_hint(hwnd) { MoveWindow(h, 8, 8, cw - 16, 22, 1); }
                MoveWindow(fw.list, 8, 34, cw - 16, (ch - 34 - 50).max(60), 1);
                if let Some(b) = fw_savebtn(hwnd) { MoveWindow(b, 8, ch - 40, 180, 30, 1); }
                let _ = InvalidateRect(hwnd, std::ptr::null(), 1);
            }
            0
        }
        WM_COMMAND => {
            let id = (wp & 0xFFFF) as i32;
            if id == FW_SAVE {
                if let Some(fw) = fwref() {
                    let sel = SendMessageW(fw.list, LB_GETCURSEL, 0, 0) as i32;
                    if sel < 0 || (sel as usize) >= fw.entries.len() { fw_msg(hwnd, "先在列表里选中一个文件"); return 0; }
                    save_file_entry(fw, sel);
                }
            }
            0
        }
        WM_DESTROY => {
            if let Some(fw) = fwref() { let _ = fw; }
            FILEWIN.with(|c| *c.borrow_mut() = std::ptr::null_mut());
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
unsafe fn fw_msg(hwnd: HWND, text: &str) {
    MessageBoxW(hwnd, w(text).as_ptr(), w("FXQE").as_ptr(), 0x40);
}
unsafe fn fw_hint(hwnd: HWND) -> Option<HWND> { let h = GetDlgItem(hwnd, FW_HINT as isize); if h.is_null() { None } else { Some(h) } }
unsafe fn fw_savebtn(hwnd: HWND) -> Option<HWND> { let h = GetDlgItem(hwnd, FW_SAVE as isize); if h.is_null() { None } else { Some(h) } }

unsafe fn open_files_window(st: *mut State) {
    let s = &*st;
    let hinst = GetModuleHandleW(std::ptr::null());
    let cls = w("FXQEFiles");
    let mut wc: WNDCLASSEXW = std::mem::zeroed();
    wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
    wc.lpfnWndProc = Some(files_wndproc);
    wc.hInstance = hinst;
    wc.hCursor = LoadCursorW(std::ptr::null_mut(), atom(32512));
    wc.hbrBackground = GetStockObject(5) as HBRUSH;
    wc.lpszClassName = cls.as_ptr();
    RegisterClassExW(&wc);
    let fw = Box::into_raw(Box::new(FileWin { port: s.port, hwnd: std::ptr::null_mut(), list: std::ptr::null_mut(), entries: Vec::new(), drag_idx: -1, drag_armed: false }));
    let hwnd = CreateWindowExW(0, cls.as_ptr(), w("FXQE 文件库（拖出保存 / 右键保存）").as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 160, 120, 680, 480,
        std::ptr::null_mut(), std::ptr::null_mut(), hinst, fw as *mut c_void);
    if hwnd.is_null() { msgbox(st, "打开文件库窗口失败"); let _ = Box::from_raw(fw); return; }
    ShowWindow(hwnd, 5);
    UpdateWindow(hwnd);
}

/// 原生提示框（双击 exe 启动时控制台隐藏，出错也能看见）
pub fn alert(text: &str) {
    unsafe {
        MessageBoxW(std::ptr::null_mut(), w(text).as_ptr(), w("FXQE").as_ptr(), 0x10 /* MB_ICONERROR */);
    }
}

/// 判断是否双击 exe 独占一个新控制台；是则隐藏黑框，让原生窗口干净显示。
/// 从 cmd/PowerShell 脚本启动时控制台里还有父进程，保持可见，CLI 菜单仍正常使用。
pub fn hide_console_if_own() {
    unsafe {
        let mut pids = [0u32; 4];
        let n = GetConsoleProcessList(pids.as_mut_ptr(), 4);
        if n <= 1 {
            let h = GetConsoleWindow();
            if !h.is_null() {
                ShowWindow(h, 0);
            }
        }
    }
}

pub fn ask_password(title: &str, label: &str) -> Option<String> {
    PROMPT_SECRET.with(|c| *c.borrow_mut() = true);
    let r = unsafe { prompt(std::ptr::null_mut(), title, label, "") };
    PROMPT_SECRET.with(|c| *c.borrow_mut() = false);
    r
}

fn ask_text(title: &str, label: &str, initial: &str) -> Option<String> {
    PROMPT_SECRET.with(|c| *c.borrow_mut() = false);
    unsafe { prompt(std::ptr::null_mut(), title, label, initial) }
}

fn ask_secret_default(title: &str, label: &str, initial: &str) -> Option<String> {
    PROMPT_SECRET.with(|c| *c.borrow_mut() = true);
    let r = unsafe { prompt(std::ptr::null_mut(), title, label, initial) };
    PROMPT_SECRET.with(|c| *c.borrow_mut() = false);
    r
}

/// 首次启动向导（第二步）：设置本机虚拟局域网名称和网络密钥。
/// 名称可改；密钥默认随机生成并已填好，直接回车即可；两者都以本机私钥封装后保存，不落明文。
pub fn lan_onboarding(home: &std::path::Path, id: &fxqe_core::identity::Identity) {
    let Ok(store) = fxqe_core::store::Store::open(&home.join("fxqe.db")) else { return };
    if store.config_get(fxqe_core::lan::KEY_CONFIGURED).as_deref() == Some("1") {
        return;
    }
    let nick = store.config_get("nickname").unwrap_or_else(|| "我".into());
    let nick = if nick.trim().is_empty() { "我".to_string() } else { nick.trim().to_string() };
    let def_name: String = format!("{}的虚拟局域网", nick.chars().take(12).collect::<String>());
    loop {
        let Some(name) = ask_text(
            "FXQE 首次启动 · 虚拟局域网",
            "给本机虚拟局域网起个名字（以后可改名，最多32字）",
            &def_name,
        ) else {
            std::process::exit(0);
        };
        let def_secret = fxqe_core::lan::generate_secret();
        let Some(secret) = ask_secret_default(
            "虚拟局域网密钥",
            "密钥已自动填好，直接回车即可（加好友时自动发给对方）",
            &def_secret,
        ) else {
            std::process::exit(0);
        };
        let secret_use = if secret.trim().is_empty() { def_secret } else { secret };
        match fxqe_core::lan::setup_own(&store, id, &name, &secret_use) {
            Ok(_) => break,
            Err(e) => alert(&format!("虚拟局域网设置失败：{e}")),
        }
    }
}

// ---------------------------------------------------------------------------
// 帮助开发者信息卡（原生绘制；启动时不再显示，帮助弹窗多第 5 行）
// ---------------------------------------------------------------------------
struct SplashCtx {
    hwnd: HWND,
    help: bool,
    close: bool,
    progress: f32,
    f_role: HFONT,
    f_name: HFONT,
    f_mail: HFONT,
    f_qq: HFONT,
    f_contact: HFONT,
    f_btn: HFONT,
}

unsafe fn paint_splash(dc: *mut c_void, ctx: &SplashCtx) {
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    GetClientRect(ctx.hwnd, &mut rc);
    let cw = rc.right.max(1);
    let ch = rc.bottom.max(1);
    // 双缓冲，避免进度条闪烁
    let mdc = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, cw, ch);
    let old_bmp = SelectObject(mdc, bmp);

    // 蓝色外框 + 装饰圆
    fill_rect(mdc, 0, 0, cw, ch, rgb(10, 147, 242));
    fill_circle(mdc, cw - 120, -80, cw + 70, 110, rgb(42, 168, 250));
    fill_circle(mdc, -90, ch - 120, 80, ch + 60, rgb(26, 158, 246));
    fill_circle(mdc, cw - 66, 54, cw - 52, 68, rgb(150, 220, 255));
    fill_circle(mdc, 44, ch - 74, 56, ch - 62, rgb(150, 220, 255));
    // 白色圆角主卡
    round_box(mdc, 16, 16, cw - 16, ch - 16, 30, rgb(255, 255, 255), rgb(220, 239, 255));

    // 第 1 行：软件开发者（最小，胶囊标签）
    let pill_w = 176;
    let px = (cw - pill_w) / 2;
    round_box(mdc, px, 46, px + pill_w, 78, 32, rgb(234, 246, 255), rgb(234, 246, 255));
    draw_text(mdc, "软 件 开 发 者",
        RECT { left: px, top: 46, right: px + pill_w, bottom: 78 },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(61, 127, 181), ctx.f_role);

    // 第 2 行：xhy（中间最大）
    draw_text(mdc, "xhy",
        RECT { left: 2, top: 86, right: cw - 14, bottom: 198 },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(214, 240, 255), ctx.f_name);
    draw_text(mdc, "xhy",
        RECT { left: 0, top: 82, right: cw - 16, bottom: 194 },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(59, 130, 246), ctx.f_name);

    // 第 3、4 行
    draw_text(mdc, "QQ3623149967@qq.com",
        RECT { left: 16, top: 198, right: cw - 16, bottom: 234 },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(34, 54, 79), ctx.f_mail);
    draw_text(mdc, "QQ3623149967",
        RECT { left: 16, top: 236, right: cw - 16, bottom: 276 },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(11, 111, 194), ctx.f_qq);

    if ctx.help {
        // 第 5 行（仅点帮助时出现）
        let bw2 = 276;
        let bx2 = (cw - bw2) / 2;
        round_box(mdc, bx2, 286, bx2 + bw2, 336, 24, rgb(233, 246, 255), rgb(201, 232, 255));
        draw_text(mdc, "有问题请联系我 QQ",
            RECT { left: bx2, top: 286, right: bx2 + bw2, bottom: 336 },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(0, 134, 230), ctx.f_contact);
        // 关闭按钮
        let wbtn = 124;
        let hbtn = 38;
        let xbtn = (cw - wbtn) / 2;
        let ybtn = ch - 86;
        round_box(mdc, xbtn, ybtn, xbtn + wbtn, ybtn + hbtn, hbtn, rgb(59, 130, 246), rgb(59, 130, 246));
        draw_text(mdc, "关闭",
            RECT { left: xbtn, top: ybtn, right: xbtn + wbtn, bottom: ybtn + hbtn },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE, rgb(255, 255, 255), ctx.f_btn);
    } else {
        // 5 秒进度条
        let tw = 280;
        let tx = (cw - tw) / 2;
        let ty = ch - 82;
        round_box(mdc, tx, ty, tx + tw, ty + 6, 6, rgb(231, 241, 251), rgb(231, 241, 251));
        let pw = ((tw as f32) * ctx.progress.clamp(0.0, 1.0)) as i32;
        if pw > 2 {
            let end = (tx + pw.max(6)).min(tx + tw);
            round_box(mdc, tx, ty, end, ty + 6, 6, rgb(59, 130, 246), rgb(59, 130, 246));
        }
    }
    BitBlt(dc, 0, 0, cw, ch, mdc, 0, 0, 0x00CC0020);
    SelectObject(mdc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(mdc);
}

unsafe extern "system" fn splash_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SplashCtx;
            if !p.is_null() { paint_splash(dc, &*p); }
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN | WM_CLOSE => {
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SplashCtx;
            if !p.is_null() { (*p).close = true; }
            0
        }
        WM_KEYDOWN => {
            if matches!(wp as u32, 0x0D | 0x1B | 0x20) {
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SplashCtx;
                if !p.is_null() { (*p).close = true; }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, _lp),
    }
}

unsafe fn pump_messages() {
    let mut msg: MSG = std::mem::zeroed();
    while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, 1) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

/// 显示开发者信息卡：仅帮助菜单调用（5 行 + 关闭按钮，等点击/回车/ESC）
unsafe fn show_splash(startup: bool, duration_ms: u64) {
    let hinst = GetModuleHandleW(std::ptr::null());
    let cls = w("FxqeSplashWnd");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0x0003,
        lpfnWndProc: Some(splash_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: std::ptr::null_mut(),
        hCursor: LoadCursorW(std::ptr::null_mut(), 32512 as *const u16),
        hbrBackground: 0 as HBRUSH,
        lpszMenuName: std::ptr::null(),
        lpszClassName: cls.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    let _ = RegisterClassExW(&wc);

    let help = !startup;
    let cw = 460i32;
    let ch = if help { 478i32 } else { 430i32 };
    let sw = GetSystemMetrics(0);
    let sh = GetSystemMetrics(1);
    let x = (sw - cw) / 2;
    let y = (sh - ch) / 2;

    let face_cn = w("Microsoft YaHei");
    let face_name = w("Segoe UI");
    let f_role = CreateFontW(-15, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, face_cn.as_ptr());
    let f_name = CreateFontW(-84, 0, 0, 0, 800, 0, 0, 0, 1, 0, 0, 5, 0, face_name.as_ptr());
    let f_mail = CreateFontW(-23, 0, 0, 0, 650, 0, 0, 0, 1, 0, 0, 5, 0, face_cn.as_ptr());
    let f_qq = CreateFontW(-23, 0, 0, 0, 650, 0, 0, 0, 1, 0, 0, 5, 0, face_cn.as_ptr());
    let f_contact = CreateFontW(-21, 0, 0, 0, 650, 0, 0, 0, 1, 0, 0, 5, 0, face_cn.as_ptr());
    let f_btn = CreateFontW(-16, 0, 0, 0, 650, 0, 0, 0, 1, 0, 0, 5, 0, face_cn.as_ptr());

    let ctx = Box::into_raw(Box::new(SplashCtx {
        hwnd: std::ptr::null_mut(),
        help,
        close: false,
        progress: 0.0,
        f_role, f_name, f_mail, f_qq, f_contact, f_btn,
    }));

    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST,
        cls.as_ptr(),
        w("FXQE").as_ptr(),
        WS_POPUP,
        x, y, cw, ch,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        hinst,
        std::ptr::null_mut(),
    );
    if hwnd.is_null() {
        let b = Box::from_raw(ctx);
        for f in [b.f_role, b.f_name, b.f_mail, b.f_qq, b.f_contact, b.f_btn] {
            if !f.is_null() { DeleteObject(f as HGDIOBJ); }
        }
        return;
    }
    (*ctx).hwnd = hwnd;
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx as isize);
    let rgn = CreateRoundRectRgn(0, 0, cw + 1, ch + 1, 34, 34);
    if !rgn.is_null() {
        if SetWindowRgn(hwnd, rgn, 1) == 0 { DeleteObject(rgn as HGDIOBJ); }
    }
    ShowWindow(hwnd, 5);
    UpdateWindow(hwnd);

    if startup {
        // 启动卡：固定等待 duration_ms，进度条平滑走完
        let start = std::time::Instant::now();
        let dur = duration_ms.max(1);
        loop {
            pump_messages();
            let elapsed = start.elapsed().as_millis() as u64;
            (*ctx).progress = (elapsed as f32 / dur as f32).clamp(0.0, 1.0);
            if elapsed >= dur { break; }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            UpdateWindow(hwnd);
            Sleep(16);
        }
    } else {
        // 帮助卡：显示第 5 行，等点击 / 回车 / ESC 关闭
        (*ctx).progress = 1.0;
        InvalidateRect(hwnd, std::ptr::null(), 0);
        UpdateWindow(hwnd);
        while !(*ctx).close {
            pump_messages();
            Sleep(15);
        }
    }
    pump_messages();
    DestroyWindow(hwnd);
    let b = Box::from_raw(ctx);
    for f in [b.f_role, b.f_name, b.f_mail, b.f_qq, b.f_contact, b.f_btn] {
        if !f.is_null() { DeleteObject(f as HGDIOBJ); }
    }
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------
pub fn run_gui(ui_port: u16, peer_id: String) {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = w("FxqeGuiWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0x0003,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), 32512 as *const u16),
            hbrBackground: 0 as HBRUSH,
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);

        let sw = GetSystemMetrics(0);
        let sh = GetSystemMetrics(1);
        let ww = 1180.min(sw - 60);
        let wh = 760.min(sh - 80);
        let x = (sw - ww) / 2;
        let y = (sh - wh) / 2;

        let st = Box::into_raw(Box::new(State {
            port: ui_port,
            peer_id: peer_id.clone(),
            hwnd: std::ptr::null_mut(),
            list: std::ptr::null_mut(),
            chat: std::ptr::null_mut(),
            input: std::ptr::null_mut(),
            hint: std::ptr::null_mut(),
            p_label: std::ptr::null_mut(),
            p_edit: std::ptr::null_mut(),
            p_ok: std::ptr::null_mut(),
            p_cancel: std::ptr::null_mut(),
            prompt_kind: 0,
            font: std::ptr::null_mut(),
            tab: 0,
            items: Vec::new(),
            sig: String::new(),
            friends: Vec::new(),
            conv: String::new(),
            conv_name: String::new(),
            conv_kind: 0,
            last_chat: String::new(),
            node_probe: std::collections::HashMap::new(),
            near: Vec::new(),
            msgs: Vec::new(),
            chats: std::collections::HashMap::new(),
            hits: Vec::new(),
            rows: Vec::new(),
            chat_scroll: 0,
            chat_max_scroll: 0,
            list_scroll: 0,
            font_bold: std::ptr::null_mut(),
            font_small: std::ptr::null_mut(),
            font_title: std::ptr::null_mut(),
            lan_open: false,
            lan: None,
            game: None,
            lan_hits: Vec::new(),
            my_avatar: Vec::new(),
            my_avatar_hash: String::new(),
            friend_avatars: std::collections::HashMap::new(),
        }));

        let title = "FXQE";
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            w(title).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            x, y, ww, wh,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            st as *mut c_void,
        );
        if hwnd.is_null() {
            eprintln!("创建窗口失败");
            return;
        }
        ShowWindow(hwnd, 5);
        UpdateWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = DeleteObject(sref(st).font);
    }
}
// ===========================================================================================
// 应用内全屏远控观看窗口（内置 RustDesk，使用 FXQE 自己的 GUI，不启动任何外部 RustDesk 窗口）
// 联机成功后在 FXQE 自己的无边框全屏窗口里显示对方屏幕；鼠标/键盘直接作用于对方。
// 按 Esc、点右上角「关闭」或在任务栏关闭 = 一次关闭：窗口销毁 + 自动结束远控会话。
// 帧数据来自本机界面服务的 /api/remote/tiles（32×32 分块增量，纯 Rust 抓屏，不依赖 ffmpeg）。
// ===========================================================================================
const ID_RDM_CODE: usize = 260;
const ID_RDM_JOIN: usize = 261;
const ID_RDM_VIEW: usize = 262;
const ID_RDM_END: usize = 263;

static VIEW_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

struct RdView {
    port: u16,
    conv: String,
    session: String,
    w: u32,
    h: u32,
    bgra: Vec<u8>,
    has_frame: bool,
    err: String,
    pending: String,
    dragging: bool,
    last_move: std::time::Instant,
    closed_sent: bool,
}

fn rdview_mutex() -> &'static std::sync::Mutex<Option<usize>> {
    static M: std::sync::OnceLock<std::sync::Mutex<Option<usize>>> = std::sync::OnceLock::new();
    M.get_or_init(|| std::sync::Mutex::new(None))
}

/// 打开全屏远控窗口（如果已经开着就把旧窗口提到前面，不会再开第二个）
pub fn rdview_open(port: u16, conv: &str, session: &str) {
    let cur = VIEW_HWND.load(std::sync::atomic::Ordering::SeqCst);
    if cur != 0 {
        unsafe { SetForegroundWindow(cur as HWND); }
        return;
    }
    let (port, conv, session) = (port, conv.to_string(), session.to_string());
    std::thread::Builder::new().name("fxqe-rdview".into()).spawn(move || unsafe { rdview_run(port, conv, session) }).ok();
}

unsafe fn rdview_run(port: u16, conv: String, session: String) {
    let hinst = GetModuleHandleW(std::ptr::null());
    let cls = w("FxqeRdViewWnd");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0x0003,
        lpfnWndProc: Some(rdview_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: std::ptr::null_mut(),
        hCursor: LoadCursorW(std::ptr::null_mut(), 32512 as *const u16),
        hbrBackground: 0 as HBRUSH,
        lpszMenuName: std::ptr::null(),
        lpszClassName: cls.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    RegisterClassExW(&wc);
    let sw = GetSystemMetrics(0);
    let sh = GetSystemMetrics(1);
    let mut st = Box::new(RdView {
        port, conv: conv.clone(), session: session.clone(), w: 0, h: 0, bgra: Vec::new(),
        has_frame: false, err: String::new(), pending: String::new(), dragging: false,
        last_move: std::time::Instant::now(), closed_sent: false,
    });
    let stp = &mut *st as *mut RdView;
    let title = w("FXQE 远控");
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST,
        cls.as_ptr(),
        title.as_ptr(),
        WS_POPUP | WS_VISIBLE,
        0, 0, sw, sh,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        hinst,
        std::ptr::null_mut(),
    );
    if hwnd.is_null() { return; }
    if let Some(p) = stp.as_mut() { p.port = port; }
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, stp as isize);
    VIEW_HWND.store(hwnd as isize, std::sync::atomic::Ordering::SeqCst);
    SetForegroundWindow(hwnd);
    SetFocus(hwnd);
    SetTimer(hwnd, 1, 120, None);
    InvalidateRect(hwnd, std::ptr::null(), 0);
    let mut msg: MSG = std::mem::zeroed();
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    // 窗口关闭后结束会话（一次关闭 = 窗口 + 会话一起结束）
    let body = serde_json::json!({"conv": conv, "to": conv, "session": session}).to_string();
    let _ = http(port, "POST", "/api/remote/end", Some(&body));
    drop(st);
}

unsafe fn rdview_send(s: &mut RdView, body: serde_json::Value) {
    let _ = http(s.port, "POST", "/api/remote/input", Some(&body.to_string()));
}

unsafe fn rdview_tick(hwnd: HWND, s: &mut RdView) {
    // 1) 把攒下的键盘输入一次性发给对方
    if !s.pending.is_empty() {
        let txt = std::mem::take(&mut s.pending);
        let body = serde_json::json!({"conv": s.conv, "session": s.session, "action": "text", "text": txt});
        rdview_send(s, body);
    }
    // 2) 取一帧增量画面
    let body = serde_json::json!({"to": s.conv, "conv": s.conv, "session": s.session, "max": 1024, "full": !s.has_frame});
    let Some(v) = http(s.port, "POST", "/api/remote/tiles", Some(&body.to_string())) else { s.err = "连不上本机界面服务".into(); return };
    if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
        let e = jget(&v, "error");
        if !e.is_empty() { s.err = e.to_string(); }
        return;
    }
    let nw = v.get("w").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
    let nh = v.get("h").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
    if nw == 0 || nh == 0 { return; }
    let full = v.get("full").and_then(|x| x.as_bool()).unwrap_or(false);
    if nw != s.w || nh != s.h || s.bgra.len() != (nw * nh * 4) as usize || full {
        s.w = nw; s.h = nh;
        s.bgra = vec![0u8; (nw * nh * 4) as usize];
        s.has_frame = false;
    }
    let tile = v.get("tile").and_then(|x| x.as_u64()).unwrap_or(32) as u32;
    let mut applied = 0usize;
    if let Some(arr) = v.get("tiles").and_then(|x| x.as_array()) {
        for t in arr {
            let tx = t.get("x").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let ty = t.get("y").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let Some(raw) = t.get("d").and_then(|x| x.as_str()).and_then(fxqe_core::rd::capture::base64_decode) else { continue };
            let x0 = tx * tile; let y0 = ty * tile;
            if x0 >= s.w || y0 >= s.h { continue; }
            let tw = tile.min(s.w - x0) as usize;
            let th = tile.min(s.h - y0) as usize;
            if raw.len() < tw * th * 2 { continue; }
            let mut i = 0usize;
            for yy in 0..th {
                let row_base = ((y0 as usize + yy) * s.w as usize + x0 as usize) * 4;
                for xx in 0..tw {
                    let px = u16::from_le_bytes([raw[i], raw[i + 1]]);
                    i += 2;
                    let r = ((px >> 11) & 0x1F) as u8;
                    let g = ((px >> 5) & 0x3F) as u8;
                    let b = (px & 0x1F) as u8;
                    let o = row_base + xx * 4;
                    s.bgra[o] = (b << 3) | (b >> 2);
                    s.bgra[o + 1] = (g << 2) | (g >> 4);
                    s.bgra[o + 2] = (r << 3) | (r >> 2);
                    s.bgra[o + 3] = 0xFF;
                }
            }
            applied += 1;
        }
    }
    if applied > 0 { s.has_frame = true; s.err.clear(); }
    let _ = hwnd;
    InvalidateRect(hwnd, std::ptr::null(), 0);
}

/// 画面在窗口里的目标矩形（保持宽高比，居中；上下或左右留黑边）
fn rdview_dest(cw: i32, ch: i32, w: u32, h: u32) -> (i32, i32, i32, i32) {
    if w == 0 || h == 0 { return (0, 0, cw, ch); }
    let sw = cw as f64 / w as f64;
    let sh = ch as f64 / h as f64;
    let sc = sw.min(sh);
    let dw = (w as f64 * sc).round() as i32;
    let dh = (h as f64 * sc).round() as i32;
    ((cw - dw) / 2, (ch - dh) / 2, dw, dh)
}

unsafe fn rdview_paint(hwnd: HWND, s: &mut RdView) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let (cw, ch) = (rc.right - rc.left, rc.bottom - rc.top);
    let black = CreateSolidBrush(0x000000);
    FillRect(hdc, &rc, black);
    DeleteObject(black as HGDIOBJ);
    if s.has_frame && s.w > 0 && s.h > 0 {
        let (dx, dy, dw, dh) = rdview_dest(cw, ch, s.w, s.h);
        let bmi = BitmapInfoHeader {
            biSize: 40, biWidth: s.w as i32, biHeight: -(s.h as i32) /* top-down */, biPlanes: 1, biBitCount: 32,
            biCompression: 0, biSizeImage: 0, biXPelsPerMeter: 0, biYPelsPerMeter: 0, biClrUsed: 0, biClrImportant: 0,
        };
        StretchDIBits(hdc, dx, dy, dw, dh, 0, 0, s.w as i32, s.h as i32, s.bgra.as_ptr() as *const c_void, &bmi as *const BitmapInfoHeader as *const c_void, 0, 0x00CC_0020);
    } else {
        let f = CreateFontW(-22, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 4, 0, w("Microsoft YaHei").as_ptr());
        let old = SelectObject(hdc, f);
        SetBkMode(hdc, 1);
        SetTextColor(hdc, 0x00E8_EEF4);
        let mut trc = RECT { left: 0, top: ch / 2 - 24, right: cw, bottom: ch / 2 + 24 };
        let tip = if s.err.is_empty() { "正在连接对方屏幕…".to_string() } else { format!("等待画面：{}", s.err) };
        let t = w(&tip);
        DrawTextW(hdc, t.as_ptr(), -1, &mut trc, 0x0001 | 0x0004 | 0x0020);
        SelectObject(hdc, old);
        DeleteObject(f as HGDIOBJ);
    }
    // 右上角常显一个「× 关闭」按钮，鼠标点它或按 Esc 都能一次退出
    let br = CreateSolidBrush(0x0020_2020);
    let btn = RECT { left: cw - 118, top: 8, right: cw - 8, bottom: 40 };
    FillRect(hdc, &btn, br);
    DeleteObject(br as HGDIOBJ);
    let f2 = CreateFontW(-16, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 4, 0, w("Microsoft YaHei").as_ptr());
    let old2 = SelectObject(hdc, f2);
    SetBkMode(hdc, 1);
    SetTextColor(hdc, 0x00F0_F0F0);
    let mut trc2 = RECT { left: cw - 114, top: 8, right: cw - 8, bottom: 40 };
    let t2 = w("× 关闭 (Esc)");
    DrawTextW(hdc, t2.as_ptr(), -1, &mut trc2, 0x0001 | 0x0004 | 0x0020);
    SelectObject(hdc, old2);
    DeleteObject(f2 as HGDIOBJ);
    EndPaint(hwnd, &ps);
}

unsafe fn rdview_input_xy(hwnd: HWND, s: &RdView, lp: LPARAM) -> Option<(f64, f64)> {
    let mx = (lp & 0xFFFF) as u16 as i16 as i32;
    let my = ((lp >> 16) & 0xFFFF) as u16 as i16 as i32;
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let (dx, dy, dw, dh) = rdview_dest(rc.right - rc.left, rc.bottom - rc.top, s.w, s.h);
    if s.w == 0 || s.h == 0 { return None; }
    let nx = ((mx - dx) as f64 / dw as f64).clamp(0.0, 1.0);
    let ny = ((my - dy) as f64 / dh as f64).clamp(0.0, 1.0);
    Some((nx, ny))
}

unsafe extern "system" fn rdview_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let s = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RdView;
    if s.is_null() {
        if msg == WM_ERASEBKGND { return 1; }
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let s = &mut *s;
    match msg {
        WM_TIMER => { rdview_tick(hwnd, s); 0 }
        WM_PAINT => { rdview_paint(hwnd, s); 0 }
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN => {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let mx = (lp & 0xFFFF) as u16 as i16 as i32;
            let my = ((lp >> 16) & 0xFFFF) as u16 as i16 as i32;
            if mx >= rc.right - 126 && my <= 46 && my >= 0 && mx <= rc.right {
                let _ = DestroyWindow(hwnd);
                return 0;
            }
            if let Some((x, y)) = rdview_input_xy(hwnd, s, lp) {
                s.dragging = true;
                let body = serde_json::json!({"conv": s.conv, "session": s.session, "action": "move", "x": x, "y": y});
                rdview_send(s, body);
                let body = serde_json::json!({"conv": s.conv, "session": s.session, "action": "click", "button": "left", "x": x, "y": y});
                rdview_send(s, body);
            }
            0
        }
        WM_LBUTTONUP => { s.dragging = false; 0 }
        WM_RBUTTONDOWN => {
            if let Some((x, y)) = rdview_input_xy(hwnd, s, lp) {
                let body = serde_json::json!({"conv": s.conv, "session": s.session, "action": "click", "button": "right", "x": x, "y": y});
                rdview_send(s, body);
            }
            0
        }
        WM_MOUSEMOVE => {
            if s.dragging && s.last_move.elapsed().as_millis() >= 60 {
                s.last_move = std::time::Instant::now();
                if let Some((x, y)) = rdview_input_xy(hwnd, s, lp) {
                    let body = serde_json::json!({"conv": s.conv, "session": s.session, "action": "move", "x": x, "y": y});
                    rdview_send(s, body);
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) & 0xFFFF) as u16 as i16 as i32;
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            ScreenToClient(hwnd, &mut pt);
            if s.w > 0 && s.h > 0 {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let (dx, dy, dw, dh) = rdview_dest(rc.right - rc.left, rc.bottom - rc.top, s.w, s.h);
                let x = ((pt.x - dx) as f64 / dw as f64).clamp(0.0, 1.0);
                let y = ((pt.y - dy) as f64 / dh as f64).clamp(0.0, 1.0);
                let scroll = if delta > 0 { 3 } else { -3 };
                let body = serde_json::json!({"conv": s.conv, "session": s.session, "action": "scroll", "x": x, "y": y, "delta": scroll});
                rdview_send(s, body);
            }
            0
        }
        WM_KEYDOWN => {
            let vk = wp & 0xFF;
            let name = match vk {
                0x1B => { let _ = DestroyWindow(hwnd); return 0; }
                0x0D => Some("Enter"),
                0x08 => Some("Backspace"),
                0x09 => Some("Tab"),
                0x2E => Some("Delete"),
                0x25 => Some("Left"),
                0x26 => Some("Up"),
                0x27 => Some("Right"),
                0x28 => Some("Down"),
                _ => None,
            };
            if let Some(k) = name {
                let body = serde_json::json!({"conv": s.conv, "session": s.session, "action": "key", "key": k});
                rdview_send(s, body);
            }
            0
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp as u32) {
                if !c.is_control() {
                    s.pending.push(c);
                    if s.pending.len() >= 32 {
                        let txt = std::mem::take(&mut s.pending);
                        let body = serde_json::json!({"conv": s.conv, "session": s.session, "action": "text", "text": txt});
                        rdview_send(s, body);
                    }
                }
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, 1);
            VIEW_HWND.store(0, std::sync::atomic::Ordering::SeqCst);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// 远控菜单（内置 RustDesk，FXQE 自己的 GUI，不出现任何外部 RustDesk 窗口）
unsafe fn show_rd_menu(st: *mut State) {
    let menu = CreatePopupMenu();
    if menu.is_null() { return; }
    append_menu(menu, "① 让别人连我：生成 6 位连接码", ID_RDM_CODE);
    append_menu(menu, "② 我连别人：输入对方地址 + 6 位码（联机后自动全屏）", ID_RDM_JOIN);
    append_menu(menu, "③ 全屏观看当前会话", ID_RDM_VIEW);
    append_menu(menu, "④ 结束当前会话", ID_RDM_END);
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(sref(st).hwnd);
    TrackPopupMenu(menu, 0x0002 /* TPM_LEFTALIGN */ | 0x0080 /* TPM_RETURNCMD */, pt.x, pt.y, 0, sref(st).hwnd, std::ptr::null());
    DestroyMenu(menu);
}

/// 处理远控菜单动作（供 WM_COMMAND 调用）
pub unsafe fn rd_menu_action(st: *mut State, id: usize) {
    let s = &mut *st;
    match id {
        ID_RDM_CODE => {
            let body = serde_json::json!({"perm": "control", "ttl": 600}).to_string();
            match http(s.port, "POST", "/api/remote/invite", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => {
                    let code = jget(&v, "code").to_string();
                    copy_text_clip(st, &code);
                    msgbox(st, &format!("你的 6 位连接码（已复制，10 分钟有效）：\n\n        {}        \n\n把上面的码告诉对方；对方在他的 FXQE「远控 → 我连别人」里输入「你的地址 + 这个码」就能连上你的屏幕。", code));
                }
                Some(v) => msgbox(st, &format!("生成连接码失败：{}", jget(&v, "error"))),
                None => msgbox(st, "生成连接码失败：连不上本机界面服务"),
            }
        }
        ID_RDM_JOIN => {
            show_prompt(st, 24, "我连别人：填「对方地址 6位码」，例如 192.168.1.8:17105 ABC123（右边那个在线好友也可以先点选）");
        }
        ID_RDM_VIEW => {
            let Some(sv) = http(s.port, "GET", "/api/remote/sessions", None) else { msgbox(st, "读取会话失败：连不上本机界面服务"); return };
            let me = s.peer_id.clone();
            let sess = sv.get("sessions").and_then(|x| x.as_array()).and_then(|arr| {
                arr.iter().find(|x| jget(x, "state").eq_ignore_ascii_case("active") && jget(x, "guest") == me)
            });
            let Some(sess) = sess else { msgbox(st, "没有进行中的远控会话：先「我连别人」用 6 位码连上对方。"); return };
            rdview_open(s.port, jget(sess, "host"), jget(sess, "session"));
        }
        ID_RDM_END => {
            let Some(sv) = http(s.port, "GET", "/api/remote/sessions", None) else { msgbox(st, "读取会话失败：连不上本机界面服务"); return };
            let me = s.peer_id.clone();
            let sess = sv.get("sessions").and_then(|x| x.as_array()).and_then(|arr| {
                arr.iter().find(|x| jget(x, "state").eq_ignore_ascii_case("active") && (jget(x, "guest") == me || jget(x, "host") == me))
            });
            let Some(sess) = sess else { msgbox(st, "当前没有进行中的远控会话。"); return };
            let body = serde_json::json!({"conv": jget(sess, "host"), "to": jget(sess, "host"), "session": jget(sess, "session")}).to_string();
            match http(s.port, "POST", "/api/remote/end", Some(&body)) {
                Some(v) if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) => msgbox(st, "已结束远控会话"),
                Some(v) => msgbox(st, &format!("结束失败：{}", jget(&v, "error"))),
                None => msgbox(st, "结束失败：连不上本机界面服务"),
            }
        }
        _ => {}
    }
}
