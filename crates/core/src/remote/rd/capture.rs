//! 内置屏幕抓屏（RustDesk 抓屏思路的纯 Rust 原生实现，替代看屏链路里的外部 ffmpeg 进程）：
//! - Windows：GDI BitBlt + CreateDIBSection（对应 RustDesk scrap 的 GDI 兜底路径，支持多屏虚拟桌面）
//! - Linux：X11 XGetImage（ZPixmap，按 red/green/blue_mask 通用转换）
//! - Android：需 MediaProjection 授权（RustDesk 通过 JNI 桥），本阶段返回明确错误，后续接入。
//! 输出统一为 RGB 24bpp 紧排像素；附带 BMP 编码与 base64，用于远控单帧截图与后续视频帧源。

#[derive(Debug, Clone)]
pub struct RgbFrame {
    pub width: u32,
    pub height: u32,
    /// width*height*3，RGB 顺序
    pub rgb: Vec<u8>,
}

impl RgbFrame {
    /// 等比例缩小到最长边不超过 max_side（最近邻，足够截图预览用，不引入图像库）
    pub fn fit_max(&self, max_side: u32) -> RgbFrame {
        let longest = self.width.max(self.height);
        if longest <= max_side || longest == 0 { return self.clone(); }
        let nw = ((self.width as u64 * max_side as u64 + longest as u64 / 2) / longest as u64).max(1) as u32;
        let nh = ((self.height as u64 * max_side as u64 + longest as u64 / 2) / longest as u64).max(1) as u32;
        let mut rgb = vec![0u8; nw as usize * nh as usize * 3];
        for y in 0..nh {
            let sy = (y as u64 * self.height as u64 / nh as u64) as u32;
            for x in 0..nw {
                let sx = (x as u64 * self.width as u64 / nw as u64) as u32;
                let si = ((sy * self.width + sx) * 3) as usize;
                let di = ((y * nw + x) * 3) as usize;
                rgb[di..di + 3].copy_from_slice(&self.rgb[si..si + 3]);
            }
        }
        RgbFrame { width: nw, height: nh, rgb }
    }

    /// 缩放到精确宽高（最近邻；编码器要求固定尺寸）
    pub fn scale_to(&self, nw: u32, nh: u32) -> RgbFrame {
        if nw == self.width && nh == self.height { return self.clone(); }
        let mut rgb = vec![0u8; nw as usize * nh as usize * 3];
        for y in 0..nh {
            let sy = (y as u64 * self.height as u64 / nh.max(1) as u64).min(self.height.saturating_sub(1) as u64) as u32;
            for x in 0..nw {
                let sx = (x as u64 * self.width as u64 / nw.max(1) as u64).min(self.width.saturating_sub(1) as u64) as u32;
                let si = ((sy * self.width + sx) * 3) as usize;
                let di = ((y * nw + x) * 3) as usize;
                rgb[di..di + 3].copy_from_slice(&self.rgb[si..si + 3]);
            }
        }
        RgbFrame { width: nw, height: nh, rgb }
    }

}

/// 24 位 BMP（bottom-up），浏览器 `<img src="data:image/bmp;base64,...">` 可直接显示
pub fn encode_bmp(f: &RgbFrame) -> Vec<u8> {
    let w = f.width as usize; let h = f.height as usize;
    let row = (w * 3 + 3) & !3;
    let img_size = row * h;
    let file_size = 54 + img_size;
    let mut out = Vec::with_capacity(file_size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(img_size as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    let mut line = vec![0u8; row];
    for y in (0..h).rev() {
        line.fill(0);
        for x in 0..w {
            let si = (y * w + x) * 3;
            let di = x * 3;
            line[di] = f.rgb[si + 2];
            line[di + 1] = f.rgb[si + 1];
            line[di + 2] = f.rgb[si];
        }
        out.extend_from_slice(&line);
    }
    out
}

/// 标准 Base64 解码（用于 RustDesk protobuf 消息的文本通道）
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut buf = 0u32; let mut bits = 0u32;
    for c in s.bytes() {
        if c == b'=' || c.is_ascii_whitespace() { continue; }
        let v = match c {
            b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52, b'+' => 62, b'/' => 63, _ => return None,
        } as u32;
        buf = (buf << 6) | v; bits += 6;
        if bits >= 8 { bits -= 8; out.push((buf >> bits) as u8); buf &= (1 << bits) - 1; }
    }
    Some(out)
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

#[cfg(windows)]
mod imp {
    use super::RgbFrame;
    use std::ffi::c_void;
    #[link(name = "gdi32")]
    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn CreateDIBSection(hdc: *mut c_void, bmi: *const BITMAPINFO, usage: u32, bits: *mut *mut c_void, section: *mut c_void, offset: u32) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
        fn DeleteObject(obj: *mut c_void) -> i32;
        fn BitBlt(dst: *mut c_void, x: i32, y: i32, w: i32, h: i32, src: *mut c_void, sx: i32, sy: i32, rop: u32) -> i32;
    }
    #[repr(C)]
    struct BITMAPINFOHEADER {
        size: u32, width: i32, height: i32, planes: u16, bit_count: u16, compression: u32,
        size_image: u32, xppm: i32, yppm: i32, clr_used: u32, clr_important: u32,
    }
    #[repr(C)]
    struct BITMAPINFO { header: BITMAPINFOHEADER, colors: [u32; 1] }

    pub fn capture_screen() -> Result<RgbFrame, String> {
        unsafe {
            // SM_XVIRTUALSCREEN=76 ... SM_CYVIRTUALSCREEN=79：抓全部显示器组成的虚拟桌面
            let vx = GetSystemMetrics(76);
            let vy = GetSystemMetrics(77);
            let w = GetSystemMetrics(78);
            let h = GetSystemMetrics(79);
            let (w, h) = if w > 0 && h > 0 { (w, h) } else { (GetSystemMetrics(0), GetSystemMetrics(1)) };
            if w <= 0 || h <= 0 { return Err("拿不到屏幕尺寸".into()); }
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() { return Err("GetDC 失败".into()); }
            let mem = CreateCompatibleDC(screen);
            if mem.is_null() { ReleaseDC(std::ptr::null_mut(), screen); return Err("CreateCompatibleDC 失败".into()); }
            let mut bi = BITMAPINFO {
                header: BITMAPINFOHEADER { size: std::mem::size_of::<BITMAPINFOHEADER>() as u32, width: w, height: -h, planes: 1, bit_count: 32, compression: 0, size_image: 0, xppm: 0, yppm: 0, clr_used: 0, clr_important: 0 },
                colors: [0],
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(mem, &bi, 0, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(mem); ReleaseDC(std::ptr::null_mut(), screen);
                return Err("CreateDIBSection 失败".into());
            }
            let old = SelectObject(mem, bmp);
            let ok = BitBlt(mem, 0, 0, w, h, screen, vx, vy, 0x00CC_0020 | 0x4000_0000); // SRCCOPY | CAPTUREBLT
            SelectObject(mem, old);
            if ok == 0 {
                DeleteObject(bmp); DeleteDC(mem); ReleaseDC(std::ptr::null_mut(), screen);
                return Err("BitBlt 抓屏失败".into());
            }
            let src = std::slice::from_raw_parts(bits as *const u8, (w as usize) * (h as usize) * 4);
            let mut rgb = vec![0u8; (w as usize) * (h as usize) * 3];
            for i in 0..(w as usize * h as usize) {
                rgb[i * 3] = src[i * 4 + 2];
                rgb[i * 3 + 1] = src[i * 4 + 1];
                rgb[i * 3 + 2] = src[i * 4];
            }
            DeleteObject(bmp); DeleteDC(mem); ReleaseDC(std::ptr::null_mut(), screen);
            Ok(RgbFrame { width: w as u32, height: h as u32, rgb })
        }
    }
}

#[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
mod imp {
    use super::RgbFrame;
    use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
    #[link(name = "X11")]
    extern "C" {
        fn XOpenDisplay(name: *const c_char) -> *mut c_void;
        fn XCloseDisplay(dpy: *mut c_void) -> c_int;
        fn XDefaultRootWindow(dpy: *mut c_void) -> c_ulong;
        fn XDisplayWidth(dpy: *mut c_void, screen: c_int) -> c_int;
        fn XDisplayHeight(dpy: *mut c_void, screen: c_int) -> c_int;
        fn XGetImage(dpy: *mut c_void, drawable: c_ulong, x: c_int, y: c_int, w: c_uint, h: c_uint, plane_mask: c_ulong, format: c_int) -> *mut XImage;
        fn XDestroyImage(img: *mut XImage) -> c_int;
    }
    /// Xlib XImage 头部布局（Xutil.h；只读到 blue_mask，其后是函数指针）
    #[repr(C)]
    struct XImage {
        width: c_int, height: c_int, xoffset: c_int, format: c_int,
        data: *mut u8, byte_order: c_int, bitmap_unit: c_int, bitmap_bit_order: c_int,
        bitmap_pad: c_int, depth: c_int, bytes_per_line: c_int, bits_per_pixel: c_int,
        red_mask: c_ulong, green_mask: c_ulong, blue_mask: c_ulong,
    }
    fn extract(v: u32, mask: c_ulong) -> u8 {
        let m = mask as u32;
        if m == 0 { return 0; }
        let shift = m.trailing_zeros();
        let max = m >> shift;
        let val = (v >> shift) & max;
        ((val as u64 * 255 + (max as u64) / 2) / max as u64) as u8
    }
    pub fn capture_screen() -> Result<RgbFrame, String> {
        unsafe {
            let dpy = XOpenDisplay(std::ptr::null());
            if dpy.is_null() { return Err("XOpenDisplay 失败（需要 X11 图形会话，DISPLAY 未设置？）".into()); }
            let root = XDefaultRootWindow(dpy);
            let w = XDisplayWidth(dpy, 0);
            let h = XDisplayHeight(dpy, 0);
            if w <= 0 || h <= 0 { XCloseDisplay(dpy); return Err("拿不到 X11 屏幕尺寸".into()); }
            let img = XGetImage(dpy, root, 0, 0, w as c_uint, h as c_uint, !0 as c_ulong, 2 /* ZPixmap */);
            if img.is_null() { XCloseDisplay(dpy); return Err("XGetImage 抓屏失败".into()); }
            let (iw, ih) = ((*img).width as usize, (*img).height as usize);
            let bpp = (*img).bits_per_pixel;
            let bpl = (*img).bytes_per_line as usize;
            let lsb = (*img).byte_order == 0;
            let masks = ((*img).red_mask, (*img).green_mask, (*img).blue_mask);
            let data = std::slice::from_raw_parts((*img).data, bpl * ih);
            let bytes = (bpp / 8) as usize;
            if bytes == 0 || bytes > 4 || !(lsb || bytes == 1) {
                XDestroyImage(img); XCloseDisplay(dpy);
                return Err(format!("不支持的 X11 像素格式（{bpp}bpp）"));
            }
            let mut rgb = vec![0u8; iw * ih * 3];
            for y in 0..ih {
                for x in 0..iw {
                    let off = y * bpl + x * bytes;
                    let mut v: u32 = 0;
                    for k in 0..bytes { v |= (data[off + k] as u32) << (8 * k); }
                    let di = (y * iw + x) * 3;
                    rgb[di] = extract(v, masks.0);
                    rgb[di + 1] = extract(v, masks.1);
                    rgb[di + 2] = extract(v, masks.2);
                }
            }
            XDestroyImage(img);
            XCloseDisplay(dpy);
            Ok(RgbFrame { width: iw as u32, height: ih as u32, rgb })
        }
    }
}

#[cfg(target_os = "android")]
mod imp {
    use super::RgbFrame;
    pub fn capture_screen() -> Result<RgbFrame, String> {
        super::super::android_bridge::latest_rgb_frame()
    }
}

#[cfg(any(target_os = "macos", not(any(unix, windows))))]
mod imp {
    use super::RgbFrame;
    pub fn capture_screen() -> Result<RgbFrame, String> {
        Err("当前平台尚未接入内置抓屏".into())
    }
}

pub fn capture_screen() -> Result<RgbFrame, String> { imp::capture_screen() }

/// 截图并编码为 base64 BMP（供远程截图接口使用；最长边限制 1280 控制传输体积）
pub fn screenshot_bmp_base64(max_side: u32) -> Result<(u32, u32, String), String> {
    let f = capture_screen()?;
    let f = if max_side > 0 { f.fit_max(max_side) } else { f };
    let bmp = encode_bmp(&f);
    Ok((f.width, f.height, base64(&bmp)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bmp_header_and_pixels() {
        let f = RgbFrame { width: 2, height: 2, rgb: vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255] };
        let b = encode_bmp(&f);
        assert_eq!(&b[..2], b"BM");
        assert_eq!(u32::from_le_bytes([b[2], b[3], b[4], b[5]]), 54 + 16);
        assert_eq!(u32::from_le_bytes([b[18], b[19], b[20], b[21]]), 2);
        assert_eq!(u16::from_le_bytes([b[28], b[29]]), 24);
        // bottom-up：第一行是原图底行（蓝、白），BGR 排列
        assert_eq!(&b[54..60], &[255, 0, 0, 255, 255, 255]);
        assert_eq!(&b[60..62], &[0, 0]);
        let s = f.fit_max(1);
        assert_eq!((s.width, s.height), (1, 1));
    }

    #[test]
    fn base64_basic() {
        assert_eq!(base64(b"hi"), "aGk=");
        assert_eq!(base64(b"\x00\xff"), "AP8=");
        assert_eq!(base64(b"abc"), "YWJj");
    }
}
