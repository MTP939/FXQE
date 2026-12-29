//! RustDesk 风格输入注入（`MouseEvent.mask` 位布局 + `KeyEvent` down/up/ControlKey/Unicode）。
//! 被控端由 `remote::inject_input` 调用；网页远控仍发送原来的 JSON 动作，新增 `down/up/key_down/key_up/move_rel`。
//! 参考上游：`third_party/rustdesk-1.5.5/src/server/input_service.rs` 与 `src/common.rs` 的鼠标常量。

use super::proto::{control_key as ck, mouse_type as mt, KeyEvent, KeyUnion, MouseEvent};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum MouseWhere {
    /// 归一化屏幕坐标 0..1（由平台层换算成像素写入 MouseEvent.x/y）
    Abs(f64, f64),
    /// 相对位移（像素，对应 RustDesk MOUSE_TYPE_MOVE_RELATIVE）
    Rel(i32, i32),
    /// 滚轮：正数向上，负数向下（对应 MOUSE_TYPE_WHEEL，鼠标键位 BUTTON_WHEEL）
    Wheel(i32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct MouseAction { pub ev: MouseEvent, pub place: MouseWhere }

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Mouse(MouseAction),
    Key(KeyEvent),
    Text(String),
}

fn button_bit(name: &str) -> i32 {
    match name {
        "right" => mt::BUTTON_RIGHT,
        "middle" | "wheel" => mt::BUTTON_WHEEL,
        "back" => mt::BUTTON_BACK,
        "forward" => mt::BUTTON_FORWARD,
        _ => mt::BUTTON_LEFT,
    }
}

fn key_from_name(name: &str) -> Option<KeyUnion> {
    let k = match name {
        "Enter" | "Return" => ck::RETURN,
        "Backspace" => ck::BACKSPACE,
        "Escape" | "Esc" => ck::ESCAPE,
        "Tab" => ck::TAB,
        "Space" | " " => ck::SPACE,
        "ArrowUp" | "Up" => ck::UP_ARROW,
        "ArrowDown" | "Down" => ck::DOWN_ARROW,
        "ArrowLeft" | "Left" => ck::LEFT_ARROW,
        "ArrowRight" | "Right" => ck::RIGHT_ARROW,
        "Delete" | "Del" => ck::DELETE,
        "Home" => ck::HOME,
        "End" => ck::END,
        "PageUp" => ck::PAGE_UP,
        "PageDown" => ck::PAGE_DOWN,
        "Insert" | "Ins" => ck::INSERT,
        "CapsLock" => ck::CAPS_LOCK,
        "NumLock" => ck::NUMPAD0 + 42, // 见下方特判
        "Control" | "Ctrl" => ck::CONTROL,
        "Shift" => ck::SHIFT,
        "Alt" | "Option" => ck::ALT,
        "Meta" | "Win" | "Super" => ck::META,
        "RShift" => ck::R_SHIFT,
        "RControl" => ck::R_CONTROL,
        "RAlt" => ck::R_ALT,
        "F1" => ck::F1, "F2" => ck::F2, "F3" => ck::F3, "F4" => ck::F4,
        "F5" => ck::F5, "F6" => ck::F6, "F7" => ck::F7, "F8" => ck::F8,
        "F9" => ck::F9, "F10" => ck::F10, "F11" => ck::F11, "F12" => ck::F12,
        "PrintScreen" | "Snapshot" | "Print" => 57,
        "Pause" => ck::PAUSE,
        "Numpad0" => ck::NUMPAD0, "Numpad1" => ck::NUMPAD1, "Numpad2" => ck::NUMPAD2,
        "Numpad3" => ck::NUMPAD3, "Numpad4" => ck::NUMPAD4, "Numpad5" => ck::NUMPAD5,
        "Numpad6" => ck::NUMPAD6, "Numpad7" => ck::NUMPAD7, "Numpad8" => ck::NUMPAD8,
        "Numpad9" => ck::NUMPAD9,
        "NumpadEnter" => ck::NUMPAD_ENTER,
        "Multiply" => ck::MULTIPLY, "Add" => ck::ADD, "Subtract" => ck::SUBTRACT,
        "Decimal" => ck::DECIMAL, "Divide" => ck::DIVIDE, "Equals" => ck::EQUALS,
        "VolumeMute" => ck::VOLUME_MUTE, "VolumeUp" => ck::VOLUME_UP, "VolumeDown" => ck::VOLUME_DOWN,
        "Apps" | "Menu" => ck::APPS,
        _ => {
            if name == "NumLock" { return Some(KeyUnion::ControlKey(63)); }
            let mut it = name.chars();
            let c = it.next()?;
            if it.next().is_some() { return None; }
            return Some(KeyUnion::Unicode(c as u32));
        }
    };
    Some(KeyUnion::ControlKey(k))
}

fn modifiers(v: &Value) -> Vec<i32> {
    v.get("modifiers").and_then(|m| m.as_array()).map(|a| {
        a.iter().filter_map(|x| x.as_str()).filter_map(|s| match key_from_name(s) {
            Some(KeyUnion::ControlKey(k)) => Some(k), _ => None,
        }).collect()
    }).unwrap_or_default()
}

fn frac(v: &Value) -> (f64, f64) {
    let x = v.get("x").and_then(|x| x.as_f64()).unwrap_or(0.5).clamp(0.0, 1.0);
    let y = v.get("y").and_then(|x| x.as_f64()).unwrap_or(0.5).clamp(0.0, 1.0);
    (x, y)
}

/// 把网页远控 JSON 转成 RustDesk 事件模型（纯函数，便于单测）
pub fn parse_actions(v: &Value) -> Result<Vec<Action>, String> {
    let action = v.get("action").and_then(|x| x.as_str()).unwrap_or("");
    let (fx, fy) = frac(v);
    let mods = modifiers(v);
    let mouse = |mask: i32, place: MouseWhere| Ok(vec![Action::Mouse(MouseAction { ev: MouseEvent { mask, x: 0, y: 0, modifiers: mods.clone() }, place })]);
    match action {
        "move" => mouse(mt::MOVE, MouseWhere::Abs(fx, fy)),
        "move_rel" | "moverel" => {
            let dx = v.get("dx").and_then(|x| x.as_i64()).unwrap_or(0).clamp(-10000, 10000) as i32;
            let dy = v.get("dy").and_then(|x| x.as_i64()).unwrap_or(0).clamp(-10000, 10000) as i32;
            mouse(mt::MOVE_RELATIVE, MouseWhere::Rel(dx, dy))
        }
        "down" | "mouse_down" | "up" | "mouse_up" => {
            let ty = if action.contains("down") { mt::DOWN } else { mt::UP };
            let btn = button_bit(v.get("button").and_then(|x| x.as_str()).unwrap_or("left"));
            mouse(ty | (btn << 3), MouseWhere::Abs(fx, fy))
        }
        "click" => {
            let btn = button_bit(v.get("button").and_then(|x| x.as_str()).unwrap_or("left"));
            Ok(vec![
                Action::Mouse(MouseAction { ev: MouseEvent { mask: mt::DOWN | (btn << 3), x: 0, y: 0, modifiers: mods.clone() }, place: MouseWhere::Abs(fx, fy) }),
                Action::Mouse(MouseAction { ev: MouseEvent { mask: mt::UP | (btn << 3), x: 0, y: 0, modifiers: mods }, place: MouseWhere::Abs(fx, fy) }),
            ])
        }
        "scroll" => {
            let delta = v.get("delta").and_then(|x| x.as_i64()).unwrap_or(1).clamp(-20, 20) as i32;
            mouse(mt::WHEEL | (mt::BUTTON_WHEEL << 3), MouseWhere::Wheel(delta))
        }
        "key" | "key_down" | "key_up" | "keydown" | "keyup" => {
            let name = v.get("key").and_then(|x| x.as_str()).unwrap_or("");
            if name.is_empty() { return Err("缺少 key".into()); }
            let union = key_from_name(name).ok_or_else(|| format!("不认识的按键：{name}"))?;
            let (down, press) = match action {
                "key_down" | "keydown" => (true, false),
                "key_up" | "keyup" => (false, false),
                _ => (true, true),
            };
            Ok(vec![Action::Key(KeyEvent { down, press, union, modifiers: mods, mode: 0 })])
        }
        "text" => {
            let text = v.get("text").and_then(|x| x.as_str()).unwrap_or("");
            if text.is_empty() { return Ok(vec![]); }
            Ok(vec![Action::Text(text.to_string())])
        }
        other => Err(format!("未知的远控动作：{other}")),
    }
}

/// 统一入口：解析并注入到本机
pub fn inject_json(v: &Value) -> Result<(), String> {
    let acts = parse_actions(v)?;
    #[cfg(target_os = "android")]
    {
        // Android 被控端：动作交给 Java 无障碍服务执行（dispatchGesture / ACTION_SET_TEXT）
        let _ = acts;
        return crate::rd::android_bridge::push_input(v);
    }
    #[cfg(not(target_os = "android"))]
    {
        for a in acts {
            platform_inject(a)?;
        }
        Ok(())
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
        fn SetCursorPos(x: i32, y: i32) -> i32;
        fn mouse_event(flags: u32, dx: u32, dy: u32, data: u32, extra: usize);
        fn keybd_event(vk: u8, scan: u8, flags: u32, extra: usize);
        fn VkKeyScanW(ch: u16) -> i16;
        fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
        fn GetDeviceCaps(hdc: *mut c_void, index: i32) -> i32;
        fn SendInput(n: u32, inputs: *const INPUT, size: i32) -> u32;
    }
    #[repr(C)]
    struct MOUSEINPUT { dx: i32, dy: i32, mouse_data: u32, flags: u32, time: u32, _pad: u32, extra: usize }
    #[repr(C)]
    struct KEYBDINPUT { vk: u16, scan: u16, flags: u32, time: u32, _pad: u32, extra: usize }
    #[repr(C)]
    union INPUTUNION { mi: std::mem::ManuallyDrop<MOUSEINPUT>, ki: std::mem::ManuallyDrop<KEYBDINPUT> }
    #[repr(C)]
    struct INPUT { typ: u32, _pad: u32, u: INPUTUNION }

    fn screen() -> (i32, i32) {
        let (mut w, mut h) = unsafe { (GetSystemMetrics(0), GetSystemMetrics(1)) };
        if w <= 0 || h <= 0 {
            unsafe {
                let hdc = GetDC(std::ptr::null_mut());
                if !hdc.is_null() { w = GetDeviceCaps(hdc, 8); h = GetDeviceCaps(hdc, 10); ReleaseDC(std::ptr::null_mut(), hdc); }
            }
        }
        (w.max(1), h.max(1))
    }

    fn send_unicode(ch: u16, down: bool) {
        let flags = 0x0004 | if down { 0 } else { 0x0002 };
        let input = INPUT { typ: 1, _pad: 0, u: INPUTUNION { ki: std::mem::ManuallyDrop::new(KEYBDINPUT { vk: 0, scan: ch, flags, time: 0, _pad: 0, extra: 0 }) } };
        unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32); }
    }

    /// RustDesk ControlKey 枚举 → (Windows 虚拟键码, 是否扩展键)
    fn vk_of_control(k: i32) -> Option<(u8, bool)> {
        use super::ck::*;
        Some(match k {
            ALT | R_ALT => (0x12, false),
            BACKSPACE => (0x08, false),
            CAPS_LOCK => (0x14, false),
            CONTROL | R_CONTROL => (0x11, false),
            DELETE => (0x2E, true),
            DOWN_ARROW => (0x28, true),
            END => (0x23, true),
            ESCAPE => (0x1B, false),
            F1 => (0x70, false), F2 => (0x71, false), F3 => (0x72, false), F4 => (0x73, false),
            F5 => (0x74, false), F6 => (0x75, false), F7 => (0x76, false), F8 => (0x77, false),
            F9 => (0x78, false), F10 => (0x79, false), F11 => (0x7A, false), F12 => (0x7B, false),
            HOME => (0x24, true),
            LEFT_ARROW => (0x25, true),
            META => (0x5B, true),
            OPTION => (0x12, false),
            PAGE_DOWN => (0x22, true),
            PAGE_UP => (0x21, true),
            RETURN => (0x0D, false),
            RIGHT_ARROW => (0x27, true),
            SHIFT | R_SHIFT => (0x10, false),
            SPACE => (0x20, false),
            TAB => (0x09, false),
            UP_ARROW => (0x26, true),
            NUMPAD0..=NUMPAD9 => (0x60 + (k - NUMPAD0) as u8, false),
            PAUSE => (0x13, false),
            SNAPSHOT_PRINT => (0x2C, true),
            INSERT => (0x2D, true),
            63 => (0x90, false), // NumLock
            64 => (0x5C, true),  // RWin
            APPS => (0x5D, true),
            MULTIPLY => (0x6A, false), ADD => (0x6B, false), SUBTRACT => (0x6D, false),
            DECIMAL => (0x6E, false), DIVIDE => (0x6F, false), EQUALS => (0xBB, false),
            NUMPAD_ENTER => (0x0D, true),
            VOLUME_MUTE => (0xAD, true), VOLUME_UP => (0xAF, true), VOLUME_DOWN => (0xAE, true),
            CTRL_ALT_DEL => (0x2E, true),
            _ => return None,
        })
    }
    const SNAPSHOT_PRINT: i32 = 57;

    fn key_event(e: &KeyEvent) {
        if let KeyUnion::Unicode(cp) = e.union {
            if let Some(ch) = char::from_u32(cp) {
                let mut buf = [0u16; 2];
                for u in ch.encode_utf16(&mut buf) {
                    if e.press || e.down { send_unicode(*u, true); }
                    if !e.down || e.press { send_unicode(*u, false); }
                }
            }
            return;
        }
        let (vk, ext) = match &e.union {
            KeyUnion::ControlKey(k) => vk_of_control(*k).unwrap_or((0, false)),
            KeyUnion::Chr(c) => {
                // 协议约定 Windows 的 chr 是扫描码
                let v = unsafe { MapVirtualKeyW(*c, 1) } as u8;
                (v, false)
            }
            KeyUnion::Seq(s) => {
                for ch in s.chars() {
                    let v = unsafe { VkKeyScanW(ch as u16) };
                    if v != -1 { let vk = (v & 0xff) as u8; unsafe { keybd_event(vk, 0, 0, 0); keybd_event(vk, 0, 2, 0); } }
                }
                return;
            }
            _ => (0, false),
        };
        if vk == 0 { return; }
        let extf = if ext { 0x0001u32 } else { 0 };
        unsafe {
            if e.press {
                keybd_event(vk, 0, extf, 0);
                keybd_event(vk, 0, extf | 0x0002, 0);
            } else if e.down {
                keybd_event(vk, 0, extf, 0);
            } else {
                keybd_event(vk, 0, extf | 0x0002, 0);
            }
        }
    }

    pub fn inject(a: Action) -> Result<(), String> {
        match a {
            Action::Text(t) => { for u in t.encode_utf16() { send_unicode(u, true); send_unicode(u, false); } Ok(()) }
            Action::Key(e) => { key_event(&e); Ok(()) }
            Action::Mouse(m) => {
                let ty = m.ev.mask & mt::TYPE_MASK;
                let buttons = m.ev.mask >> 3;
                let (w, h) = screen();
                match m.place {
                    MouseWhere::Wheel(delta) => {
                        unsafe { mouse_event(0x0800, 0, 0, (delta * 120) as u32, 0); }
                        return Ok(());
                    }
                    MouseWhere::Rel(dx, dy) => {
                        unsafe { mouse_event(0x0001, dx as u32, dy as u32, 0, 0); }
                        return Ok(());
                    }
                    MouseWhere::Abs(fx, fy) => {
                        let px = (fx * w as f64).round() as i32;
                        let py = (fy * h as f64).round() as i32;
                        unsafe { SetCursorPos(px, py); }
                    }
                }
                let click_flag = |down: bool| -> Option<(u32, u32)> {
                    Some(match (buttons, down) {
                        (mt::BUTTON_LEFT, true) => (0x0002, 0),
                        (mt::BUTTON_LEFT, false) => (0x0004, 0),
                        (mt::BUTTON_RIGHT, true) => (0x0008, 0),
                        (mt::BUTTON_RIGHT, false) => (0x0010, 0),
                        (mt::BUTTON_WHEEL, true) => (0x0020, 0),
                        (mt::BUTTON_WHEEL, false) => (0x0040, 0),
                        (mt::BUTTON_BACK, true) => (0x0080, 1),
                        (mt::BUTTON_BACK, false) => (0x0100, 1),
                        (mt::BUTTON_FORWARD, true) => (0x0080, 2),
                        (mt::BUTTON_FORWARD, false) => (0x0100, 2),
                        _ => return None,
                    })
                };
                if ty == mt::DOWN || ty == mt::UP {
                    if let Some((flag, data)) = click_flag(ty == mt::DOWN) {
                        std::thread::sleep(std::time::Duration::from_millis(15));
                        unsafe { mouse_event(flag, 0, 0, data, 0); }
                    }
                }
                Ok(())
            }
        }
    }
}

#[cfg(not(windows))]
mod unix {
    use super::*;
    use std::process::{Command, Stdio};

    fn run(args: &[&str]) -> Result<(), String> {
        let st = Command::new("xdotool").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status()
            .map_err(|e| format!("未找到 xdotool（请安装 xdotool，或在设置 remote_input_cmd 指定外部注入命令）：{e}"))?;
        if st.success() { Ok(()) } else { Err(format!("xdotool 执行失败：{:?}", st.code())) }
    }
    fn screen_size() -> Option<(i32, i32)> {
        let out = Command::new("xdotool").arg("getdisplaygeometry").output().ok()?;
        let s = String::from_utf8_lossy(&out.stdout);
        let mut it = s.split_whitespace();
        let w: i32 = it.next()?.parse().ok()?;
        let h: i32 = it.next()?.parse().ok()?;
        if w > 0 && h > 0 { Some((w, h)) } else { None }
    }
    fn move_to(fx: f64, fy: f64) -> Result<(), String> {
        let (w, h) = screen_size().ok_or_else(|| "拿不到屏幕尺寸（需要 X11 与 xdotool）".to_string())?;
        let x = (fx * w as f64).round() as i64;
        let y = (fy * h as f64).round() as i64;
        run(&["mousemove", "--sync", &x.to_string(), &y.to_string()])
    }
    fn xkey(k: i32) -> &'static str {
        use super::ck::*;
        match k {
            RETURN => "Return", BACKSPACE => "BackSpace", ESCAPE => "Escape", TAB => "Tab",
            SPACE => "space", UP_ARROW => "Up", DOWN_ARROW => "Down", LEFT_ARROW => "Left", RIGHT_ARROW => "Right",
            DELETE => "Delete", HOME => "Home", END => "End", PAGE_UP => "Prior", PAGE_DOWN => "Next",
            INSERT => "Insert", CAPS_LOCK => "Caps_Lock", CONTROL | R_CONTROL => "Control_L",
            SHIFT | R_SHIFT => "Shift_L", ALT | R_ALT | OPTION => "Alt_L", META | R_WIN => "Super_L",
            F1 => "F1", F2 => "F2", F3 => "F3", F4 => "F4", F5 => "F5", F6 => "F6",
            F7 => "F7", F8 => "F8", F9 => "F9", F10 => "F10", F11 => "F11", F12 => "F12",
            57 => "Print", PAUSE => "Pause", APPS => "Menu",
            NUMPAD0 => "KP_0", NUMPAD1 => "KP_1", NUMPAD2 => "KP_2", NUMPAD3 => "KP_3", NUMPAD4 => "KP_4",
            NUMPAD5 => "KP_5", NUMPAD6 => "KP_6", NUMPAD7 => "KP_7", NUMPAD8 => "KP_8", NUMPAD9 => "KP_9",
            NUMPAD_ENTER => "KP_Enter", MULTIPLY => "KP_Multiply", ADD => "KP_Add", SUBTRACT => "KP_Subtract",
            DECIMAL => "KP_Decimal", DIVIDE => "KP_Divide", EQUALS => "equal",
            _ => "",
        }
    }
    pub fn inject(a: Action) -> Result<(), String> {
        match a {
            Action::Text(t) => { if t.is_empty() { return Ok(()); } run(&["type", "--delay", "15", "--", &t]) }
            Action::Key(e) => {
                let sym = match &e.union {
                    KeyUnion::ControlKey(k) => {
                        if *k == 63 { "Num_Lock".to_string() } else { xkey(*k).to_string() }
                    }
                    KeyUnion::Chr(c) => (*c).to_string(),
                    KeyUnion::Unicode(cp) => char::from_u32(*cp).map(|c| c.to_string()).unwrap_or_default(),
                    KeyUnion::Seq(s) => s.clone(),
                    KeyUnion::Win2Win(_) | KeyUnion::None => String::new(),
                };
                if sym.is_empty() { return Err("不支持的按键事件".into()); }
                let cmd = if e.press { "key" } else if e.down { "keydown" } else { "keyup" };
                run(&[cmd, &sym])
            }
            Action::Mouse(m) => {
                let ty = m.ev.mask & mt::TYPE_MASK;
                let buttons = m.ev.mask >> 3;
                match m.place {
                    MouseWhere::Wheel(delta) => {
                        let btn = if delta >= 0 { "4" } else { "5" };
                        for _ in 0..delta.abs().max(1) { run(&["click", btn])?; }
                        Ok(())
                    }
                    MouseWhere::Rel(dx, dy) => run(&["mousemove_relative", "--", &dx.to_string(), &dy.to_string()]),
                    MouseWhere::Abs(fx, fy) => {
                        move_to(fx, fy)?;
                        let num = match buttons {
                            mt::BUTTON_RIGHT => "3", mt::BUTTON_WHEEL => "2", mt::BUTTON_BACK => "8", mt::BUTTON_FORWARD => "9", _ => "1",
                        };
                        match ty {
                            mt::DOWN => run(&["mousedown", num]),
                            mt::UP => run(&["mouseup", num]),
                            _ => Ok(()),
                        }
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
fn platform_inject(a: Action) -> Result<(), String> { win::inject(a) }
#[cfg(not(windows))]
fn platform_inject(a: Action) -> Result<(), String> { unix::inject(a) }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn click_expands_to_rustdesk_down_up_masks() {
        let a = parse_actions(&json!({"action":"click","button":"right","x":0.25,"y":0.75})).unwrap();
        assert_eq!(a.len(), 2);
        match (&a[0], &a[1]) {
            (Action::Mouse(d), Action::Mouse(u)) => {
                assert_eq!(d.ev.mask, mt::DOWN | (mt::BUTTON_RIGHT << 3));
                assert_eq!(u.ev.mask, mt::UP | (mt::BUTTON_RIGHT << 3));
                assert_eq!(d.place, MouseWhere::Abs(0.25, 0.75));
            }
            _ => panic!("应为鼠标事件"),
        }
    }

    #[test]
    fn scroll_and_relative_and_keys() {
        let s = parse_actions(&json!({"action":"scroll","delta":-3})).unwrap();
        match &s[0] { Action::Mouse(m) => { assert_eq!(m.ev.mask & mt::TYPE_MASK, mt::WHEEL); assert_eq!(m.place, MouseWhere::Wheel(-3)); } _ => panic!() }
        let r = parse_actions(&json!({"action":"move_rel","dx":12,"dy":-8})).unwrap();
        match &r[0] { Action::Mouse(m) => { assert_eq!(m.ev.mask, mt::MOVE_RELATIVE); assert_eq!(m.place, MouseWhere::Rel(12, -8)); } _ => panic!() }
        let k = parse_actions(&json!({"action":"key_down","key":"Enter","modifiers":["Control"]})).unwrap();
        match &k[0] { Action::Key(e) => { assert!(e.down && !e.press); assert_eq!(e.union, KeyUnion::ControlKey(ck::RETURN)); assert_eq!(e.modifiers, vec![ck::CONTROL]); } _ => panic!() }
        let t = parse_actions(&json!({"action":"key","key":"a"})).unwrap();
        assert!(matches!(&t[0], Action::Key(KeyEvent { union: KeyUnion::Unicode(97), press: true, .. })));
        assert!(parse_actions(&json!({"action":"nope"})).is_err());
    }
}
