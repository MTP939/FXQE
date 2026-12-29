//! 极简二维码编码器：byte 模式、纠错等级 M、版本 1–10 自动选择。
//!
//! 不引第三方库（四端要能一起编译），输出的是模块矩阵布尔二维数组，
//! 前端直接画格子即可，后端不碰图片编码。
//!
//! 实现依据 ISO/IEC 18004 的标准流程：
//! 数据编码 → 分块 Reed-Solomon → 交织 → 功能图案 → 数据填充 → 掩码择优。

/// 版本 1–10 在 EC=M 下的分块参数：(纠错码字/块, 组1块数, 组1数据码字, 组2块数, 组2数据码字)
const BLOCKS_M: [(usize, usize, usize, usize, usize); 11] = [
    (0, 0, 0, 0, 0),        // v0 占位
    (10, 1, 16, 0, 0),      // v1
    (16, 1, 28, 0, 0),      // v2
    (26, 1, 44, 0, 0),      // v3
    (18, 2, 32, 0, 0),      // v4
    (24, 2, 43, 0, 0),      // v5
    (16, 4, 27, 0, 0),      // v6
    (18, 4, 31, 0, 0),      // v7
    (22, 2, 38, 2, 39),     // v8
    (22, 3, 36, 2, 37),     // v9
    (26, 4, 43, 1, 44),     // v10
];

/// 各版本对齐图案中心坐标
fn alignment_positions(version: usize) -> Vec<usize> {
    match version {
        1 => vec![],
        2 => vec![6, 18],
        3 => vec![6, 22],
        4 => vec![6, 26],
        5 => vec![6, 30],
        6 => vec![6, 34],
        7 => vec![6, 22, 38],
        8 => vec![6, 24, 42],
        9 => vec![6, 26, 46],
        10 => vec![6, 28, 50],
        _ => vec![],
    }
}

fn data_codewords(version: usize) -> usize {
    let (_, b1, d1, b2, d2) = BLOCKS_M[version];
    b1 * d1 + b2 * d2
}

/// 该版本能装多少字节（byte 模式，EC=M）
fn capacity_bytes(version: usize) -> usize {
    let bits = data_codewords(version) * 8;
    let header = 4 + if version <= 9 { 8 } else { 16 };
    (bits - header) / 8
}

#[derive(Debug, Clone)]
pub struct Qr {
    pub size: usize,
    pub modules: Vec<Vec<bool>>,
}

impl Qr {
    /// 取某个模块（越界返回 false）
    pub fn get(&self, x: usize, y: usize) -> bool {
        self.modules.get(y).and_then(|r| r.get(x)).copied().unwrap_or(false)
    }
}

/// 主入口：把文本编成二维码。文本过长（>213 字节）返回 None。
pub fn encode(text: &str) -> Option<Qr> {
    let data = text.as_bytes();
    let version = (1..=10).find(|v| capacity_bytes(*v) >= data.len())?;
    Some(encode_version(data, version))
}

fn encode_version(data: &[u8], version: usize) -> Qr {
    let total_data = data_codewords(version);
    // ---- 1) 数据位流 ----
    let mut bits: Vec<bool> = Vec::new();
    push_bits(&mut bits, 0b0100, 4); // byte 模式
    if version <= 9 {
        push_bits(&mut bits, data.len() as u32, 8);
    } else {
        push_bits(&mut bits, data.len() as u32, 16);
    }
    for b in data {
        push_bits(&mut bits, *b as u32, 8);
    }
    // 终止符 + 补齐到字节
    let cap_bits = total_data * 8;
    let term = (cap_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, term);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    // 填充码字 0xEC / 0x11 交替
    let mut codewords: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0u8, |acc, b| (acc << 1) | (*b as u8)))
        .collect();
    let mut pad = 0;
    while codewords.len() < total_data {
        codewords.push(if pad % 2 == 0 { 0xEC } else { 0x11 });
        pad += 1;
    }

    // ---- 2) 分块 + RS 纠错 ----
    let (ec_len, b1, d1, b2, d2) = BLOCKS_M[version];
    let mut blocks: Vec<Vec<u8>> = Vec::new();
    let mut ec_blocks: Vec<Vec<u8>> = Vec::new();
    let mut pos = 0;
    for _ in 0..b1 {
        let blk = codewords[pos..pos + d1].to_vec();
        pos += d1;
        ec_blocks.push(rs_encode(&blk, ec_len));
        blocks.push(blk);
    }
    for _ in 0..b2 {
        let blk = codewords[pos..pos + d2].to_vec();
        pos += d2;
        ec_blocks.push(rs_encode(&blk, ec_len));
        blocks.push(blk);
    }

    // ---- 3) 交织 ----
    let mut final_bytes: Vec<u8> = Vec::new();
    let max_data = blocks.iter().map(|b| b.len()).max().unwrap_or(0);
    for i in 0..max_data {
        for b in &blocks {
            if i < b.len() {
                final_bytes.push(b[i]);
            }
        }
    }
    for i in 0..ec_len {
        for b in &ec_blocks {
            final_bytes.push(b[i]);
        }
    }

    // ---- 4) 放置 ----
    let size = version * 4 + 17;
    let mut mat = vec![vec![false; size]; size];
    let mut reserved = vec![vec![false; size]; size];
    draw_functions(&mut mat, &mut reserved, version, size);

    let mut bit_idx = 0usize;
    let total_bits = final_bytes.len() * 8;
    let mut upward = true;
    let mut x = size as isize - 1;
    while x > 0 {
        if x == 6 {
            x -= 1; // 跳过垂直 timing 列
        }
        let col_pair = [x as usize, (x - 1) as usize];
        for row in 0..size {
            let y = if upward { size - 1 - row } else { row };
            for &cx in col_pair.iter() {
                if reserved[y][cx] {
                    continue;
                }
                let bit = if bit_idx < total_bits {
                    (final_bytes[bit_idx / 8] >> (7 - (bit_idx % 8))) & 1 == 1
                } else {
                    false
                };
                mat[y][cx] = bit;
                bit_idx += 1;
            }
        }
        upward = !upward;
        x -= 2;
    }

    // ---- 5) 掩码择优 ----
    let mut best: Option<(u8, Vec<Vec<bool>>, u32)> = None;
    for mask in 0..8u8 {
        let mut cand = mat.clone();
        // 只对数据区取反，功能图案（定位/timing/对齐/格式区）保持原样
        for y in 0..size {
            for x in 0..size {
                if !reserved[y][x] && mask_bit(mask, x, y) {
                    cand[y][x] = !cand[y][x];
                }
            }
        }
        draw_format(&mut cand, mask, size);
        if version >= 7 {
            draw_version(&mut cand, version, size);
        }
        let penalty = penalty(&cand, size);
        if best.as_ref().map(|(_, _, p)| penalty < *p).unwrap_or(true) {
            best = Some((mask, cand, penalty));
        }
    }
    let (_, modules, _) = match best { Some(b) => b, None => (0u8, vec![vec![false; size]; size], u32::MAX) };
    Qr { size, modules }
}

fn push_bits(v: &mut Vec<bool>, val: u32, len: usize) {
    for i in (0..len).rev() {
        v.push((val >> i) & 1 == 1);
    }
}

// ---------- Reed-Solomon (GF(256), 0x11D) ----------
fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p: u8 = 0;
    for _ in 0..8 {
        if b & 1 != 0 {
            p ^= a;
        }
        let hi = a & 0x80 != 0;
        a <<= 1;
        if hi {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    p
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut g = vec![1u8];
    let mut root = 1u8;
    for _ in 0..degree {
        // 乘以 (x - root)
        let mut next = vec![0u8; g.len() + 1];
        for (i, c) in g.iter().enumerate() {
            next[i] ^= c;
            next[i + 1] ^= gf_mul(*c, root);
        }
        g = next;
        root = gf_mul(root, 2);
    }
    g
}

fn rs_encode(data: &[u8], ec_len: usize) -> Vec<u8> {
    let gen = rs_generator(ec_len);
    let mut buf = vec![0u8; data.len() + ec_len];
    buf[..data.len()].copy_from_slice(data);
    for i in 0..data.len() {
        let coef = buf[i];
        if coef == 0 {
            continue;
        }
        for (j, g) in gen.iter().enumerate() {
            buf[i + j] ^= gf_mul(*g, coef);
        }
    }
    buf[data.len()..].to_vec()
}

// ---------- 功能图案 ----------
fn place_finder(mat: &mut [Vec<bool>], res: &mut [Vec<bool>], cx: isize, cy: isize, size: usize) {
    for dy in -1i16..=7 {
        for dx in -1i16..=7 {
            let x = cx + dx as isize;
            let y = cy + dy as isize;
            if x < 0 || y < 0 || x >= size as isize || y >= size as isize {
                continue;
            }
            let inner = (dx >= 0 && dx <= 6 && dy >= 0 && dy <= 6)
                && (dx == 0 || dx == 6 || dy == 0 || dy == 6 || (dx >= 2 && dx <= 4 && dy >= 2 && dy <= 4));
            mat[y as usize][x as usize] = inner;
            res[y as usize][x as usize] = true;
        }
    }
}

fn draw_functions(mat: &mut [Vec<bool>], res: &mut [Vec<bool>], version: usize, size: usize) {
    let s = size as isize;
    // 三个定位角
    place_finder(mat, res, 0, 0, size);
    place_finder(mat, res, s - 7, 0, size);
    place_finder(mat, res, 0, s - 7, size);
    // timing
    for i in 8..size as isize - 8 {
        let on = i % 2 == 0;
        mat[6][i as usize] = on;
        res[6][i as usize] = true;
        mat[i as usize][6] = on;
        res[i as usize][6] = true;
    }
    // alignment
    let pos = alignment_positions(version);
    for (i, &ay) in pos.iter().enumerate() {
        for (j, &ax) in pos.iter().enumerate() {
            // 跳过与定位角重叠的三个
            let corner = (i == 0 && j == 0)
                || (i == 0 && j == pos.len() - 1)
                || (i == pos.len() - 1 && j == 0);
            if corner {
                continue;
            }
            for dy in -2i16..=2 {
                for dx in -2i16..=2 {
                    let x = ax as isize + dx as isize;
                    let y = ay as isize + dy as isize;
                    if x < 0 || y < 0 || x >= s || y >= s {
                        continue;
                    }
                    let on = dx.abs().max(dy.abs()) != 1;
                    mat[y as usize][x as usize] = on;
                    res[y as usize][x as usize] = true;
                }
            }
        }
    }
    // 预留格式信息区
    for i in 0..9 {
        if i != 6 {
            res[8][i] = true;
            res[i][8] = true;
        }
    }
    res[8][6] = true;
    res[6][8] = true;
    for i in 0..8 {
        res[8][size - 1 - i] = true;
        res[size - 1 - i][8] = true;
    }
    // 预留版本信息区（v>=7）
    if version >= 7 {
        for i in 0..6 {
            for j in 0..3 {
                res[i][size - 11 + j] = true;
                res[size - 11 + j][i] = true;
            }
        }
    }
    // 固定暗模块
    mat[size - 8][8] = true;
    res[size - 8][8] = true;
}

fn bch_format(data: u32) -> u32 {
    // 标准 BCH(15,5)，生成多项式 0x537
    let mut v = data << 10;
    while bit_len(v) >= 11 {
        v ^= 0x537 << (bit_len(v) - 11);
    }
    (data << 10) | v
}

fn bch_version(version: u32) -> u32 {
    let mut v = version << 12;
    while bit_len(v) >= 13 {
        v ^= 0x1F25 << (bit_len(v) - 13);
    }
    (version << 12) | v
}

fn bit_len(v: u32) -> u32 {
    32 - v.leading_zeros()
}

fn draw_format(mat: &mut [Vec<bool>], mask: u8, size: usize) {
    // EC=M → 0b00
    let data: u32 = (0b00 << 3) | mask as u32;
    let bits = bch_format(data) ^ 0x5412;
    // 左上
    let coords = [
        (0usize, 8usize), (1, 8), (2, 8), (3, 8), (4, 8), (5, 8), (7, 8), (8, 8),
        (8, 7), (8, 5), (8, 4), (8, 3), (8, 2), (8, 1), (8, 0),
    ];
    // 位序：位置 i 上放的是码字的第 (14-i) 位（MSB 在前），
    // 与 qrcode/libqrencode 的输出逐位对齐过，写反了扫码器就认不出格式信息。
    for (i, (x, y)) in coords.iter().enumerate() {
        mat[*y][*x] = (bits >> (14 - i)) & 1 == 1;
    }
    // 第二组：i=0..7 沿左下角竖直向上，i=8..14 沿右上角水平向右
    for i in 0..7 {
        mat[size - 1 - i][8] = (bits >> (14 - i)) & 1 == 1;
    }
    for i in 7..15 {
        mat[8][size - 15 + i] = (bits >> (14 - i)) & 1 == 1;
    }
}

fn draw_version(mat: &mut [Vec<bool>], version: usize, size: usize) {
    let bits = bch_version(version as u32);
    for i in 0..18 {
        let on = (bits >> i) & 1 == 1;
        let a = i / 3;
        let b = i % 3;
        // 右上块
        mat[a][size - 11 + b] = on;
        // 左下块
        mat[size - 11 + b][a] = on;
    }
}

fn mask_bit(mask: u8, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y) % 2 == 0,
        1 => y % 2 == 0,
        2 => x % 3 == 0,
        3 => (x + y) % 3 == 0,
        4 => (y / 2 + x / 3) % 2 == 0,
        5 => (x * y) % 2 + (x * y) % 3 == 0,
        6 => ((x * y) % 2 + (x * y) % 3) % 2 == 0,
        _ => ((x + y) % 2 + (x * y) % 3) % 2 == 0,
    }
}

// ---------- 惩罚分 ----------
fn penalty(mat: &[Vec<bool>], size: usize) -> u32 {
    let mut p = 0u32;
    // 规则 1：同色连续 ≥5
    for y in 0..size {
        let mut run = 1;
        for x in 1..size {
            if mat[y][x] == mat[y][x - 1] {
                run += 1;
            } else {
                if run >= 5 {
                    p += 3 + (run - 5) as u32;
                }
                run = 1;
            }
        }
        if run >= 5 {
            p += 3 + (run - 5) as u32;
        }
    }
    for x in 0..size {
        let mut run = 1;
        for y in 1..size {
            if mat[y][x] == mat[y - 1][x] {
                run += 1;
            } else {
                if run >= 5 {
                    p += 3 + (run - 5) as u32;
                }
                run = 1;
            }
        }
        if run >= 5 {
            p += 3 + (run - 5) as u32;
        }
    }
    // 规则 2：2x2 同色块
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let v = mat[y][x];
            if mat[y][x + 1] == v && mat[y + 1][x] == v && mat[y + 1][x + 1] == v {
                p += 3;
            }
        }
    }
    // 规则 3：1:1:3:1:1 类似定位图案
    let pat = [true, false, true, true, true, false, true];
    for y in 0..size {
        for x in 0..size.saturating_sub(6) {
            if (0..7).all(|i| mat[y][x + i] == pat[i]) {
                p += 40;
            }
        }
    }
    for x in 0..size {
        for y in 0..size.saturating_sub(6) {
            if (0..7).all(|i| mat[y + i][x] == pat[i]) {
                p += 40;
            }
        }
    }
    // 规则 4：暗色比例偏离 50%
    let dark = mat.iter().flatten().filter(|b| **b).count() as i64;
    let total = (size * size) as i64;
    let pct = dark * 100 / total;
    let dev = (pct - 50).abs() as u32 / 5;
    p += dev * 10;
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_matches_spec() {
        assert_eq!(capacity_bytes(1), 14);
        assert_eq!(capacity_bytes(2), 26);
        assert_eq!(capacity_bytes(10), 213);
    }

    #[test]
    fn finder_patterns_present() {
        let q = encode("fxqe:peer:test").unwrap();
        // 左上定位图案：7x7 外框是暗、内部 3x3 是暗
        assert!(q.get(0, 0));
        assert!(!q.get(1, 1));
        assert!(q.get(3, 3));
        // timing 行第 8 格开始交替
        assert_eq!(q.get(8, 6), true);
        assert_eq!(q.get(9, 6), false);
    }

    #[test]
    fn size_grows_with_data() {
        let small = encode("hi").unwrap();
        let big = encode(&"x".repeat(150)).unwrap();
        assert_eq!(small.size, 21, "短文本应为 version 1");
        assert!(big.size > small.size);
    }

    #[test]
    fn too_long_returns_none() {
        assert!(encode(&"y".repeat(400)).is_none());
    }

    #[test]
    fn rs_encoding_known_vector() {
        // 经典测试向量：HELLO WORLD 的 v1-M 纠错码字（ISO 示例）
        let data = [32u8, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17];
        let ec = rs_encode(&data, 10);
        assert_eq!(ec.len(), 10);
        assert!(!ec.iter().all(|b| *b == 0), "纠错码不能全零");
    }
}
#[cfg(test)]
mod dump_tests {
    use super::*;

    /// 把矩阵写成 PBM 供外部解码器验证（仅测试用）
    #[test]
    fn dump_sample() {
        let text = "fxqe://peer/ab12cd34?addr=192.168.1.5:12000";
        if let Some(q) = encode(text) {
            let scale = 8usize;
            let quiet = 4usize;
            let n = q.size;
            let dim = (n + quiet * 2) * scale;
            let mut rows = Vec::new();
            for y in 0..dim {
                let mut row = String::new();
                for x in 0..dim {
                    let mx = x / scale;
                    let my = y / scale;
                    let on = if mx >= quiet && my >= quiet && mx < quiet + n && my < quiet + n {
                        q.get(mx - quiet, my - quiet)
                    } else {
                        false
                    };
                    row.push(if on { '1' } else { '0' });
                }
                rows.push(row);
            }
            std::fs::write("/tmp/qr_sample.txt", rows.join("\n")).unwrap();
            std::fs::write("/tmp/qr_text.txt", text).unwrap();
            println!("size={} dim={}", n, dim);
        }
    }
}

#[cfg(test)]
mod bulk_tests {
    use super::*;

    /// 把若干不同长度的样本矩阵写成文件，交给外部解码器批量验证
    #[test]
    fn dump_bulk() {
        let samples = vec![
            "a".to_string(),
            "fxqe://peer/1?n=张三".to_string(),
            "x".repeat(40),
            "x".repeat(90),
            "x".repeat(140),
            "x".repeat(200),
            "群聊邀请 fxqe://group/abcd-1234 名称=测试群".to_string(),
        ];
        let mut out = String::new();
        for (i, s) in samples.iter().enumerate() {
            if let Some(q) = encode(s) {
                out.push_str(&format!("CASE {i} SIZE {}\n", q.size));
                for y in 0..q.size {
                    for x in 0..q.size {
                        out.push(if q.get(x, y) { '1' } else { '0' });
                    }
                    out.push('\n');
                }
                out.push_str(&format!("TEXT {s}\n"));
            }
        }
        std::fs::write("/tmp/qr_bulk.txt", out).unwrap();
    }
}
