//! RustDesk 协议线格式子集（与 RustDesk 1.5.5 `message.proto` / `bytes_codec.rs` 对齐）。
//! 仅用标准库手写 protobuf 编解码，不引入 protoc / protobuf crate，保证 Android/Windows 交叉编译体积可控。
//! 字段编号均与上游 proto 保持一致，测试中逐项核对。

// ---------- RustDesk BytesCodec 帧头：低 2 位 = 头长-1，其余位 = 负载长度（小端） ----------
pub const MAX_FRAME_LENGTH: usize = 0x3FFF_FFFF;

pub fn encode_frame(payload: &[u8]) -> Vec<u8> {
    let n = payload.len().min(MAX_FRAME_LENGTH);
    let mut out = Vec::with_capacity(n + 4);
    if n <= 0x3F {
        out.push((n << 2) as u8);
    } else if n <= 0x3FFF {
        out.extend_from_slice(&(((n << 2) | 1) as u16).to_le_bytes());
    } else if n <= 0x3F_FFFF {
        let v = ((n << 2) | 2) as u32;
        out.extend_from_slice(&v.to_le_bytes()[..3]);
    } else {
        let v = ((n << 2) | 3) as u32;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&payload[..n]);
    out
}

/// 从字节流头部解析一帧，返回 (负载切片, 整帧占用字节数)；数据不完整返回 None。
pub fn decode_frame(src: &[u8]) -> Option<(&[u8], usize)> {
    let first = *src.first()?;
    let head_len = ((first & 0x3) + 1) as usize;
    if src.len() < head_len { return None; }
    let mut raw = first as usize;
    if head_len > 1 { raw |= (src[1] as usize) << 8; }
    if head_len > 2 { raw |= (src[2] as usize) << 16; }
    if head_len > 3 { raw |= (src[3] as usize) << 24; }
    let n = raw >> 2;
    if n > MAX_FRAME_LENGTH { return None; }
    if src.len() < head_len + n { return None; }
    Some((&src[head_len..head_len + n], head_len + n))
}

// ---------- protobuf wire 基础 ----------
#[derive(Default)]
struct W { b: Vec<u8> }
impl W {
    fn varint(&mut self, mut v: u64) {
        loop {
            let mut byte = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 { byte |= 0x80; }
            self.b.push(byte);
            if v == 0 { break; }
        }
    }
    fn tag(&mut self, field: u32, wire: u32) { self.varint(((field as u64) << 3) | wire as u64); }
    fn int(&mut self, field: u32, v: i64) { self.tag(field, 0); self.varint(v as u64); }
    fn uint(&mut self, field: u32, v: u64) { self.tag(field, 0); self.varint(v); }
    fn bool(&mut self, field: u32, v: bool) { if v { self.tag(field, 0); self.varint(1); } }
    fn sint(&mut self, field: u32, v: i32) { self.tag(field, 0); self.varint(zigzag_enc(v)); }
    fn bytes(&mut self, field: u32, v: &[u8]) {
        if v.is_empty() { return; }
        self.tag(field, 2); self.varint(v.len() as u64); self.b.extend_from_slice(v);
    }
    fn string(&mut self, field: u32, v: &str) { if !v.is_empty() { self.bytes(field, v.as_bytes()); } }
    fn msg(&mut self, field: u32, body: &[u8]) { self.tag(field, 2); self.varint(body.len() as u64); self.b.extend_from_slice(body); }
    fn packed(&mut self, field: u32, vals: &[i32]) {
        if vals.is_empty() { return; }
        let mut inner = W::default();
        for &v in vals { inner.varint(v as i64 as u64); }
        self.msg(field, &inner.b);
    }
    fn finish(self) -> Vec<u8> { self.b }
}

fn zigzag_enc(v: i32) -> u64 { (((v << 1) ^ (v >> 31)) as u32) as u64 }
fn zigzag_dec(v: u64) -> i32 { let n = v as u32; ((n >> 1) as i32) ^ -((n & 1) as i32) }

struct R<'a> { b: &'a [u8], p: usize }
impl<'a> R<'a> {
    fn new(b: &'a [u8]) -> Self { Self { b, p: 0 } }
    fn done(&self) -> bool { self.p >= self.b.len() }
    fn varint(&mut self) -> Result<u64, String> {
        let mut v: u64 = 0; let mut shift = 0;
        loop {
            if self.p >= self.b.len() { return Err("protobuf 数据截断".into()); }
            let c = self.b[self.p]; self.p += 1;
            if shift >= 64 && c != 0 { return Err("varint 过长".into()); }
            v |= ((c & 0x7f) as u64) << shift.min(63);
            if c & 0x80 == 0 { break; }
            shift += 7;
            if shift > 70 { return Err("varint 过长".into()); }
        }
        Ok(v)
    }
    fn key(&mut self) -> Result<(u32, u32), String> {
        let k = self.varint()?;
        Ok(((k >> 3) as u32, (k & 7) as u32))
    }
    fn len(&mut self) -> Result<&'a [u8], String> {
        let n = self.varint()? as usize;
        if self.p + n > self.b.len() { return Err("protobuf 长度越界".into()); }
        let s = &self.b[self.p..self.p + n]; self.p += n; Ok(s)
    }
    fn skip(&mut self, wire: u32) -> Result<(), String> {
        match wire {
            0 => { self.varint()?; }
            1 => { if self.p + 8 > self.b.len() { return Err("截断".into()); } self.p += 8; }
            2 => { self.len()?; }
            5 => { if self.p + 4 > self.b.len() { return Err("截断".into()); } self.p += 4; }
            _ => return Err(format!("不支持的 protobuf wire 类型 {wire}")),
        }
        Ok(())
    }
}

fn unpack_ints(data: &[u8]) -> Result<Vec<i32>, String> {
    let mut r = R::new(data); let mut out = Vec::new();
    while !r.done() { out.push(r.varint()? as i32); }
    Ok(out)
}

// ---------- 协议枚举 / 消息 ----------
pub mod control_key {
    pub const ALT: i32 = 1;
    pub const BACKSPACE: i32 = 2;
    pub const CAPS_LOCK: i32 = 3;
    pub const CONTROL: i32 = 4;
    pub const DELETE: i32 = 5;
    pub const DOWN_ARROW: i32 = 6;
    pub const END: i32 = 7;
    pub const ESCAPE: i32 = 8;
    pub const F1: i32 = 9;
    pub const F10: i32 = 10;
    pub const F11: i32 = 11;
    pub const F12: i32 = 12;
    pub const F2: i32 = 13;
    pub const F3: i32 = 14;
    pub const F4: i32 = 15;
    pub const F5: i32 = 16;
    pub const F6: i32 = 17;
    pub const F7: i32 = 18;
    pub const F8: i32 = 19;
    pub const F9: i32 = 20;
    pub const HOME: i32 = 21;
    pub const LEFT_ARROW: i32 = 22;
    pub const META: i32 = 23;
    pub const OPTION: i32 = 24;
    pub const PAGE_DOWN: i32 = 25;
    pub const PAGE_UP: i32 = 26;
    pub const RETURN: i32 = 27;
    pub const RIGHT_ARROW: i32 = 28;
    pub const SHIFT: i32 = 29;
    pub const SPACE: i32 = 30;
    pub const TAB: i32 = 31;
    pub const UP_ARROW: i32 = 32;
    pub const NUMPAD0: i32 = 33;
    pub const NUMPAD1: i32 = 34;
    pub const NUMPAD2: i32 = 35;
    pub const NUMPAD3: i32 = 36;
    pub const NUMPAD4: i32 = 37;
    pub const NUMPAD5: i32 = 38;
    pub const NUMPAD6: i32 = 39;
    pub const NUMPAD7: i32 = 40;
    pub const NUMPAD8: i32 = 41;
    pub const NUMPAD9: i32 = 42;
    pub const PAUSE: i32 = 46;
    pub const INSERT: i32 = 58;
    pub const NUMPAD_ENTER: i32 = 72;
    pub const R_WIN: i32 = 64;
    pub const APPS: i32 = 65;
    pub const MULTIPLY: i32 = 66;
    pub const ADD: i32 = 67;
    pub const SUBTRACT: i32 = 68;
    pub const DECIMAL: i32 = 69;
    pub const DIVIDE: i32 = 70;
    pub const EQUALS: i32 = 71;
    pub const R_SHIFT: i32 = 73;
    pub const R_CONTROL: i32 = 74;
    pub const R_ALT: i32 = 75;
    pub const VOLUME_MUTE: i32 = 76;
    pub const VOLUME_UP: i32 = 77;
    pub const VOLUME_DOWN: i32 = 78;
    pub const CTRL_ALT_DEL: i32 = 100;
    pub const LOCK_SCREEN: i32 = 101;
}

pub mod mouse_type {
    pub const MOVE: i32 = 0;
    pub const DOWN: i32 = 1;
    pub const UP: i32 = 2;
    pub const WHEEL: i32 = 3;
    pub const TRACKPAD: i32 = 4;
    pub const MOVE_RELATIVE: i32 = 5;
    pub const TYPE_MASK: i32 = 0x7;
    pub const BUTTON_LEFT: i32 = 0x01;
    pub const BUTTON_RIGHT: i32 = 0x02;
    pub const BUTTON_WHEEL: i32 = 0x04;
    pub const BUTTON_BACK: i32 = 0x08;
    pub const BUTTON_FORWARD: i32 = 0x10;
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeyEvent {
    pub down: bool,
    pub press: bool,
    pub union: KeyUnion,
    pub modifiers: Vec<i32>,
    pub mode: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum KeyUnion {
    #[default]
    None,
    ControlKey(i32),
    Chr(u32),
    Unicode(u32),
    Seq(String),
    Win2Win(u32),
}

impl KeyEvent {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        w.bool(1, self.down);
        w.bool(2, self.press);
        match &self.union {
            KeyUnion::None => {}
            KeyUnion::ControlKey(v) => w.int(3, *v as i64),
            KeyUnion::Chr(v) => w.uint(4, *v as u64),
            KeyUnion::Unicode(v) => w.uint(5, *v as u64),
            KeyUnion::Seq(s) => w.string(6, s),
            KeyUnion::Win2Win(v) => w.uint(7, *v as u64),
        }
        w.packed(8, &self.modifiers);
        if self.mode != 0 { w.int(9, self.mode as i64); }
        w.finish()
    }
    pub fn decode(b: &[u8]) -> Result<Self, String> {
        let mut r = R::new(b); let mut e = KeyEvent::default();
        while !r.done() {
            let (f, wire) = r.key()?;
            match (f, wire) {
                (1, 0) => e.down = r.varint()? != 0,
                (2, 0) => e.press = r.varint()? != 0,
                (3, 0) => e.union = KeyUnion::ControlKey(r.varint()? as i32),
                (4, 0) => e.union = KeyUnion::Chr(r.varint()? as u32),
                (5, 0) => e.union = KeyUnion::Unicode(r.varint()? as u32),
                (6, 2) => e.union = KeyUnion::Seq(String::from_utf8_lossy(r.len()?).into_owned()),
                (7, 0) => e.union = KeyUnion::Win2Win(r.varint()? as u32),
                (8, 2) => e.modifiers.extend(unpack_ints(r.len()?)?),
                (8, 0) => e.modifiers.push(r.varint()? as i32),
                (9, 0) => e.mode = r.varint()? as i32,
                _ => r.skip(wire)?,
            }
        }
        Ok(e)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MouseEvent {
    pub mask: i32,
    pub x: i32,
    pub y: i32,
    pub modifiers: Vec<i32>,
}

impl MouseEvent {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        if self.mask != 0 { w.int(1, self.mask as i64); }
        if self.x != 0 { w.sint(2, self.x); }
        if self.y != 0 { w.sint(3, self.y); }
        w.packed(4, &self.modifiers);
        w.finish()
    }
    pub fn decode(b: &[u8]) -> Result<Self, String> {
        let mut r = R::new(b); let mut e = MouseEvent::default();
        while !r.done() {
            let (f, wire) = r.key()?;
            match (f, wire) {
                (1, 0) => e.mask = r.varint()? as i32,
                (2, 0) => e.x = zigzag_dec(r.varint()?),
                (3, 0) => e.y = zigzag_dec(r.varint()?),
                (4, 2) => e.modifiers.extend(unpack_ints(r.len()?)?),
                (4, 0) => e.modifiers.push(r.varint()? as i32),
                _ => r.skip(wire)?,
            }
        }
        Ok(e)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EncodedVideoFrame { pub data: Vec<u8>, pub key: bool, pub pts: i64 }

impl EncodedVideoFrame {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        w.bytes(1, &self.data);
        w.bool(2, self.key);
        if self.pts != 0 { w.int(3, self.pts); }
        w.finish()
    }
    pub fn decode(b: &[u8]) -> Result<Self, String> {
        let mut r = R::new(b); let mut e = EncodedVideoFrame::default();
        while !r.done() {
            let (f, wire) = r.key()?;
            match (f, wire) {
                (1, 2) => e.data = r.len()?.to_vec(),
                (2, 0) => e.key = r.varint()? != 0,
                (3, 0) => e.pts = r.varint()? as i64,
                _ => r.skip(wire)?,
            }
        }
        Ok(e)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFrame { pub codec: VideoCodec, pub display: i32 }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoCodec {
    Vp9(Vec<EncodedVideoFrame>),
    Rgb(bool),
    Yuv { compress: bool, stride: i32 },
    H264(Vec<EncodedVideoFrame>),
    H265(Vec<EncodedVideoFrame>),
    Vp8(Vec<EncodedVideoFrame>),
    Av1(Vec<EncodedVideoFrame>),
}

fn encode_frames(frames: &[EncodedVideoFrame]) -> Vec<u8> {
    let mut w = W::default();
    for f in frames { w.msg(1, &f.encode()); }
    w.finish()
}
fn decode_frames(b: &[u8]) -> Result<Vec<EncodedVideoFrame>, String> {
    let mut r = R::new(b); let mut out = Vec::new();
    while !r.done() {
        let (f, wire) = r.key()?;
        if f == 1 && wire == 2 { out.push(EncodedVideoFrame::decode(r.len()?)?); } else { r.skip(wire)?; }
    }
    Ok(out)
}

impl VideoFrame {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match &self.codec {
            VideoCodec::Vp9(v) => w.msg(6, &encode_frames(v)),
            VideoCodec::Rgb(c) => { let mut x = W::default(); x.bool(1, *c); w.msg(7, &x.finish()); }
            VideoCodec::Yuv { compress, stride } => { let mut x = W::default(); x.bool(1, *compress); if *stride != 0 { x.int(2, *stride as i64); } w.msg(8, &x.finish()); }
            VideoCodec::H264(v) => w.msg(10, &encode_frames(v)),
            VideoCodec::H265(v) => w.msg(11, &encode_frames(v)),
            VideoCodec::Vp8(v) => w.msg(12, &encode_frames(v)),
            VideoCodec::Av1(v) => w.msg(13, &encode_frames(v)),
        }
        if self.display != 0 { w.int(14, self.display as i64); }
        w.finish()
    }
    pub fn decode(b: &[u8]) -> Result<Self, String> {
        let mut r = R::new(b); let mut codec = None; let mut display = 0;
        while !r.done() {
            let (f, wire) = r.key()?;
            match (f, wire) {
                (6, 2) => codec = Some(VideoCodec::Vp9(decode_frames(r.len()?)?)),
                (7, 2) => { let mut x = R::new(r.len()?); let mut c = false; while !x.done() { let (ff, ww) = x.key()?; if ff == 1 && ww == 0 { c = x.varint()? != 0; } else { x.skip(ww)?; } } codec = Some(VideoCodec::Rgb(c)); }
                (8, 2) => { let mut x = R::new(r.len()?); let mut c = false; let mut s = 0; while !x.done() { let (ff, ww) = x.key()?; match (ff, ww) { (1, 0) => c = x.varint()? != 0, (2, 0) => s = x.varint()? as i32, _ => x.skip(ww)? } } codec = Some(VideoCodec::Yuv { compress: c, stride: s }); }
                (10, 2) => codec = Some(VideoCodec::H264(decode_frames(r.len()?)?)),
                (11, 2) => codec = Some(VideoCodec::H265(decode_frames(r.len()?)?)),
                (12, 2) => codec = Some(VideoCodec::Vp8(decode_frames(r.len()?)?)),
                (13, 2) => codec = Some(VideoCodec::Av1(decode_frames(r.len()?)?)),
                (14, 0) => display = r.varint()? as i32,
                _ => r.skip(wire)?,
            }
        }
        Ok(VideoFrame { codec: codec.ok_or_else(|| "VideoFrame 缺少 oneof 负载".to_string())?, display })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Misc { RefreshVideo(bool), VideoReceived(bool) }
impl Misc {
    fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match self { Misc::RefreshVideo(v) => w.bool(10, *v), Misc::VideoReceived(v) => w.bool(12, *v) }
        w.finish()
    }
    fn decode(b: &[u8]) -> Result<Self, String> {
        let mut r = R::new(b); let mut out = None;
        while !r.done() {
            let (f, wire) = r.key()?;
            match (f, wire) {
                (10, 0) => out = Some(Misc::RefreshVideo(r.varint()? != 0)),
                (12, 0) => out = Some(Misc::VideoReceived(r.varint()? != 0)),
                _ => r.skip(wire)?,
            }
        }
        out.ok_or_else(|| "Misc 缺少已支持的字段".into())
    }
}

/// RustDesk `Clipboard` 消息（文本剪贴板：format=0 Text；content 为 UTF-8 原文）
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Clipboard {
    pub compress: bool,
    pub content: Vec<u8>,
    pub width: i32,
    pub height: i32,
    pub format: i32,
    pub special_name: String,
}

impl Clipboard {
    pub fn text(s: &str) -> Self {
        Self { compress: false, content: s.as_bytes().to_vec(), width: 0, height: 0, format: 0, special_name: String::new() }
    }
    pub fn text_content(&self) -> Option<&str> {
        if self.format == 0 && !self.compress { std::str::from_utf8(&self.content).ok() } else { None }
    }
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        w.bool(1, self.compress);
        w.bytes(2, &self.content);
        if self.width != 0 { w.int(3, self.width as i64); }
        if self.height != 0 { w.int(4, self.height as i64); }
        if self.format != 0 { w.int(5, self.format as i64); }
        w.string(6, &self.special_name);
        w.finish()
    }
    pub fn decode(b: &[u8]) -> Result<Self, String> {
        let mut r = R::new(b); let mut e = Clipboard::default();
        while !r.done() {
            let (f, wire) = r.key()?;
            match (f, wire) {
                (1, 0) => e.compress = r.varint()? != 0,
                (2, 2) => e.content = r.len()?.to_vec(),
                (3, 0) => e.width = r.varint()? as i32,
                (4, 0) => e.height = r.varint()? as i32,
                (5, 0) => e.format = r.varint()? as i32,
                (6, 2) => e.special_name = String::from_utf8_lossy(r.len()?).into_owned(),
                _ => r.skip(wire)?,
            }
        }
        Ok(e)
    }
}

/// RustDesk `Message` 的 oneof 子集（字段编号与上游一致）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    SignedId(Vec<u8>),                 // 3
    PublicKey { asym: Vec<u8>, sym: Vec<u8>, kx_version: u32 }, // 4
    VideoFrame(VideoFrame),            // 6
    MouseEvent(MouseEvent),            // 10
    CursorPosition(i32, i32),          // 13
    KeyEvent(KeyEvent),                // 15
    Clipboard(Clipboard),              // 16
    Misc(Misc),                        // 19
}

impl Message {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match self {
            Message::SignedId(id) => { let mut x = W::default(); x.bytes(1, id); w.msg(3, &x.finish()); }
            Message::PublicKey { asym, sym, kx_version } => { let mut x = W::default(); x.bytes(1, asym); x.bytes(2, sym); if *kx_version != 0 { x.uint(3, *kx_version as u64); } w.msg(4, &x.finish()); }
            Message::VideoFrame(v) => w.msg(6, &v.encode()),
            Message::MouseEvent(m) => w.msg(10, &m.encode()),
            Message::CursorPosition(x, y) => { let mut p = W::default(); if *x != 0 { p.sint(1, *x); } if *y != 0 { p.sint(2, *y); } w.msg(13, &p.finish()); }
            Message::KeyEvent(k) => w.msg(15, &k.encode()),
            Message::Clipboard(c) => w.msg(16, &c.encode()),
            Message::Misc(m) => w.msg(19, &m.encode()),
        }
        w.finish()
    }
    pub fn decode(b: &[u8]) -> Result<Self, String> {
        let mut r = R::new(b); let mut out = None;
        while !r.done() {
            let (f, wire) = r.key()?;
            if wire != 2 { r.skip(wire)?; continue; }
            let body = r.len()?;
            out = Some(match f {
                3 => { let mut x = R::new(body); let mut id = Vec::new(); while !x.done() { let (ff, ww) = x.key()?; if ff == 1 && ww == 2 { id = x.len()?.to_vec(); } else { x.skip(ww)?; } } Message::SignedId(id) }
                4 => { let mut x = R::new(body); let (mut a, mut s, mut k) = (Vec::new(), Vec::new(), 0); while !x.done() { let (ff, ww) = x.key()?; match (ff, ww) { (1, 2) => a = x.len()?.to_vec(), (2, 2) => s = x.len()?.to_vec(), (3, 0) => k = x.varint()? as u32, _ => x.skip(ww)? } } Message::PublicKey { asym: a, sym: s, kx_version: k } }
                6 => Message::VideoFrame(VideoFrame::decode(body)?),
                10 => Message::MouseEvent(MouseEvent::decode(body)?),
                13 => { let mut x = R::new(body); let (mut px, mut py) = (0, 0); while !x.done() { let (ff, ww) = x.key()?; match (ff, ww) { (1, 0) => px = zigzag_dec(x.varint()?), (2, 0) => py = zigzag_dec(x.varint()?), _ => x.skip(ww)? } } Message::CursorPosition(px, py) }
                15 => Message::KeyEvent(KeyEvent::decode(body)?),
                16 => Message::Clipboard(Clipboard::decode(body)?),
                19 => Message::Misc(Misc::decode(body)?),
                _ => continue,
            });
        }
        out.ok_or_else(|| "Message 中没有已支持的消息类型".into())
    }
    pub fn to_frame(&self) -> Vec<u8> { encode_frame(&self.encode()) }
    pub fn from_frame(frame: &[u8]) -> Result<Self, String> { Self::decode(frame) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_header_matches_bytes_codec() {
        // 小长度：1 字节头，低 2 位为 0，长度左移 2
        let p = vec![0xABu8; 10];
        let f = encode_frame(&p);
        assert_eq!(f[0], (10u8 << 2));
        assert_eq!(decode_frame(&f).unwrap().0, &p[..]);
        // 边界值
        for n in [0usize, 1, 63, 64, 16383, 16384, 1 << 20] {
            let p = vec![7u8; n];
            let f = encode_frame(&p);
            let (body, used) = decode_frame(&f).unwrap();
            assert_eq!(body.len(), n);
            assert_eq!(used, f.len());
        }
        // 截断必须返回 None
        let f = encode_frame(&[1, 2, 3, 4, 5]);
        assert!(decode_frame(&f[..f.len() - 1]).is_none());
    }

    #[test]
    fn key_event_roundtrip_matches_proto_fields() {
        let k = KeyEvent { down: true, press: false, union: KeyUnion::ControlKey(control_key::RETURN), modifiers: vec![control_key::SHIFT, control_key::CONTROL], mode: 1 };
        let raw = k.encode();
        // field 1 varint 1 => 0x08 0x01；field 3 varint 27 => 0x18 0x1b；
        assert_eq!(&raw[..4], &[0x08, 0x01, 0x18, 27]);
        // field 8 是 packed（wire=2），tag=0x42
        assert!(raw.windows(2).any(|w| w == [0x42, 0x02] || w == [0x42, 0x03]));
        assert_eq!(KeyEvent::decode(&raw).unwrap(), k);
        // 文本 Unicode 字段 5
        let u = KeyEvent { press: true, union: KeyUnion::Unicode('中' as u32), ..Default::default() };
        assert_eq!(KeyEvent::decode(&u.encode()).unwrap(), u);
    }

    #[test]
    fn mouse_event_roundtrip() {
        let m = MouseEvent { mask: (mouse_type::BUTTON_LEFT << 3) | mouse_type::DOWN, x: -1234, y: 567, modifiers: vec![control_key::ALT] };
        assert_eq!(MouseEvent::decode(&m.encode()).unwrap(), m);
        let rel = MouseEvent { mask: mouse_type::MOVE_RELATIVE, x: -5, y: 9, modifiers: vec![] };
        assert_eq!(MouseEvent::decode(&rel.encode()).unwrap(), rel);
    }

    #[test]
    fn video_and_envelope_roundtrip() {
        let vf = VideoFrame { codec: VideoCodec::H264(vec![EncodedVideoFrame { data: vec![0, 0, 0, 1, 0x65], key: true, pts: 123456 }]), display: 0 };
        let msg = Message::VideoFrame(vf);
        let frame = msg.to_frame();
        let (payload, _) = decode_frame(&frame).unwrap();
        assert_eq!(Message::decode(payload).unwrap(), msg);
        let me = Message::MouseEvent(MouseEvent { mask: 1, x: 10, y: 20, modifiers: vec![] });
        assert_eq!(Message::decode(&me.encode()).unwrap(), me);
        let kp = Message::KeyEvent(KeyEvent { press: true, union: KeyUnion::Seq("hello".into()), ..Default::default() });
        assert_eq!(Message::decode(&kp.encode()).unwrap(), kp);
        let misc = Message::Misc(Misc::RefreshVideo(true));
        assert_eq!(Message::decode(&misc.encode()).unwrap(), misc);
        let pk = Message::PublicKey { asym: vec![1, 2, 3], sym: vec![4, 5], kx_version: 2 };
        assert_eq!(Message::decode(&pk.encode()).unwrap(), pk);
        let cb = Message::Clipboard(Clipboard::text("中文剪贴板 😀"));
        let raw = cb.encode();
        // Message.clipboard = field 16 (tag 0x82 0x01)，Clipboard.content = field 2 (tag 0x12)
        assert_eq!(&raw[..3], &[0x82, 0x01, raw[2]]);
        assert_eq!(Message::decode(&raw).unwrap(), cb);
        if let Message::Clipboard(c) = Message::decode(&raw).unwrap() { assert_eq!(c.text_content(), Some("中文剪贴板 😀")); }
    }
}
