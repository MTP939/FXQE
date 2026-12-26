//! 内置远控的「分块增量帧」通道（纯 Rust，不依赖 ffmpeg / VP8）：
//! 被控端抓屏 → 转 RGB565 → 按 32×32 分块与上一帧比较，只把变化的块发给主控端。
//! 给 Windows 原生窗口的全屏观看用（浏览器端仍可用更高画质的 VP8 通道）。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub const TILE: u32 = 32;

struct FrameState {
    w: u32,
    h: u32,
    prev: Vec<u16>,
    seq: u64,
}

fn states() -> &'static Mutex<HashMap<String, FrameState>> {
    static S: OnceLock<Mutex<HashMap<String, FrameState>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

fn to565(rgb: &[u8], n: usize) -> Vec<u16> {
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i + 2 < rgb.len() {
        let r = rgb[i] as u16 >> 3;
        let g = rgb[i + 1] as u16 >> 2;
        let b = rgb[i + 2] as u16 >> 3;
        out.push((r << 11) | (g << 5) | b);
        i += 3;
    }
    while out.len() < n { out.push(0); }
    out
}

pub struct DeltaOut {
    pub w: u32,
    pub h: u32,
    pub full: bool,
    pub seq: u64,
    /// (块列号, 块行号, RGB565 小端字节)
    pub tiles: Vec<(u32, u32, Vec<u8>)>,
}

/// 生成一帧增量：与同 session 上一帧对比，只回变化的 32×32 块；首帧或分辨率变化则发全部块
pub fn delta(session: &str, max_side: u32, force_full: bool) -> Result<DeltaOut, String> {
    let frame = crate::rd::capture::capture_screen()?.fit_max(max_side.clamp(320, 1920));
    let (w, h) = (frame.width, frame.height);
    let cur = to565(&frame.rgb, (w * h) as usize);
    let mut map = states().lock().unwrap_or_else(|e| e.into_inner());
    let st = map.entry(session.to_string()).or_insert_with(|| FrameState { w, h, prev: Vec::new(), seq: 0 });
    let dims_changed = st.w != w || st.h != h || st.prev.len() != cur.len();
    let full = dims_changed || force_full || st.prev.is_empty();
    st.seq += 1;
    let seq = st.seq;
    let cols = (w + TILE - 1) / TILE;
    let rows = (h + TILE - 1) / TILE;
    let mut tiles = Vec::new();
    for ty in 0..rows {
        for tx in 0..cols {
            let x0 = tx * TILE; let y0 = ty * TILE;
            let tw = TILE.min(w - x0) as usize;
            let th = TILE.min(h - y0) as usize;
            // 先看这块是否有变化
            let mut changed = full;
            if !changed {
                'cmp: for yy in 0..th {
                    let base = ((y0 as usize + yy) * w as usize) + x0 as usize;
                    if st.prev[base..base + tw] != cur[base..base + tw] { changed = true; break 'cmp; }
                }
            }
            if !changed { continue; }
            let mut bytes = Vec::with_capacity(tw * th * 2);
            for yy in 0..th {
                let base = ((y0 as usize + yy) * w as usize) + x0 as usize;
                for xx in 0..tw {
                    bytes.extend_from_slice(&cur[base + xx].to_le_bytes());
                }
            }
            tiles.push((tx, ty, bytes));
        }
    }
    st.w = w; st.h = h; st.prev = cur;
    Ok(DeltaOut { w, h, full, seq, tiles })
}

/// 会话结束时清掉缓存的上一帧
pub fn reset(session: &str) {
    states().lock().unwrap_or_else(|e| e.into_inner()).remove(session);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rgb565_pack() {
        let v = to565(&[255, 0, 0], 1);
        assert_eq!(v[0], 0xF800);
        let v = to565(&[0, 255, 0], 1);
        assert_eq!(v[0], 0x07E0);
        let v = to565(&[0, 0, 255], 1);
        assert_eq!(v[0], 0x001F);
    }
}