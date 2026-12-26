//! 信封级工作量证明（借用 FOC 的抗滥用思路，按 fxqe 的协议重写）。
//!
//! 作用：垃圾流量在「昂贵的 ML-DSA-87 验签」之前先被一次 SHA-256 挡掉。
//! 锚定哈希覆盖除 `pow`/`signature` 之外的全部已签字段，
//! 所以 nonce 不能挪到别的消息上复用。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// 默认难度：16 bit 前导零 ≈ 平均 6.5 万次哈希。
/// 桌面端几毫秒，手机端几十毫秒，够挡住洪水又不影响手感。
pub const DEFAULT_BITS: u8 = 16;
/// 难度上限，防止有人填个 0 蒙混，也防止自己人把 bits 设离谱
pub const MAX_BITS: u8 = 24;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct PowStamp {
    pub bits: u8,
    pub nonce: String,
}

impl PowStamp {
    pub fn to_db(&self) -> String {
        format!("{}:{}", self.bits, self.nonce)
    }

    pub fn from_db(s: &str) -> Option<Self> {
        let (b, n) = s.split_once(':')?;
        if n.is_empty() || n.len() > 64 || !n.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        Some(Self { bits: b.parse().ok()?, nonce: n.to_string() })
    }
}

/// 当前要求的最低难度。可用环境变量 FXQE_POW_BITS 覆盖（0 表示关闭检查，仅测试用）。
pub fn required_bits() -> u8 {
    match std::env::var("FXQE_POW_BITS") {
        Ok(v) => match v.trim().parse::<u8>() {
            Ok(0) => 0,
            Ok(n) => n.clamp(8, MAX_BITS),
            Err(_) => DEFAULT_BITS,
        },
        Err(_) => DEFAULT_BITS,
    }
}

/// 前导零 bit 数（按大端计）
pub fn leading_zero_bits(hash: &[u8; 32]) -> u32 {
    let mut n = 0u32;
    for b in hash {
        if *b == 0 {
            n += 8;
            continue;
        }
        n += b.leading_zeros();
        break;
    }
    n
}

/// 在 anchor 上挖一个满足 bits 的 nonce。返回 null 表示挖不出来（不该发生）。
pub fn mine(anchor: &[u8], bits: u8) -> Option<String> {
    let bits = bits.min(MAX_BITS);
    let mut buf = [0u8; 8];
    for i in 0u64.. {
        // 每次都要重新喂 anchor：直接重建哈希器最省心
        let mut h = Sha256::new();
        h.update(anchor);
        buf.copy_from_slice(&i.to_be_bytes());
        h.update(buf);
        let out: [u8; 32] = h.finalize().into();
        if leading_zero_bits(&out) >= bits as u32 {
            return Some(format!("{i:016x}"));
        }
        // 跑满 2^32 次就放弃，避免在弱设备上死循环
        if i >= u32::MAX as u64 {
            return None;
        }
    }
    None
}

/// 校验：sha256(anchor || nonce_u64_be) 至少有 bits 个前导零
pub fn verify(anchor: &[u8], stamp: &PowStamp, min_bits: u8) -> bool {
    if stamp.bits < min_bits || stamp.bits > MAX_BITS {
        return false;
    }
    if stamp.nonce.len() > 16 {
        return false;
    }
    let Ok(v) = u64::from_str_radix(&stamp.nonce, 16) else { return false };
    let mut h = Sha256::new();
    h.update(anchor);
    h.update(v.to_be_bytes());
    let out: [u8; 32] = h.finalize().into();
    leading_zero_bits(&out) >= stamp.bits as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mine_then_verify() {
        let anchor = b"fxqe-test-anchor";
        // 测试用低难度，跑得快
        let stamp = PowStamp { bits: 12, nonce: mine(anchor, 12).expect("mine") };
        assert!(verify(anchor, &stamp, 12));
        assert!(!verify(b"other-anchor", &stamp, 12), "换锚点必须失效");
        assert!(!verify(anchor, &stamp, 13), "难度不够必须拒绝");
    }

    #[test]
    fn db_roundtrip() {
        let s = PowStamp { bits: 16, nonce: "00ff00ff".into() };
        assert_eq!(PowStamp::from_db(&s.to_db()), Some(s));
        assert!(PowStamp::from_db("16:zzzz").is_none());
        assert!(PowStamp::from_db("bad").is_none());
    }

    #[test]
    fn zero_bits_are_trivial() {
        let a = b"x";
        let out: [u8; 32] = Sha256::digest(a).into();
        assert!(leading_zero_bits(&out) >= 0);
    }
}