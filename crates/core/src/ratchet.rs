//! 简化版会话棘轮（借鉴 Signal/Session 的前向保密思路）：
//! 单聊双方用各自静态 X448 包裹私钥与对方公钥做 ECDH 得到共享根密钥（双方算出的相同），
//! 再按会话 ID 绑定派生一条单向哈希链：
//!   chain_0 = SHA256("fxqe-ratchet-v1" || shared || conv)
//!   chain_{i+1} = SHA256(chain_i || "next")
//!   msg_key_i = SHA256(chain_i || "enc")
//! 每条消息用自己的 msg_key_i 做 ChaCha20-Poly1305；拿到某条消息的密钥推不出前面消息的密钥，
//! 单条密钥泄露不影响历史消息。密文格式： "qr1:" + hex(nonce12) + ":" + hex(ct)
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand::RngCore;
use sha2::{Digest, Sha256};

pub const PREFIX: &str = "qr1:";

/// 规范会话标识：双方 peer_id 排序后拼接，收发两端算出的一致
pub fn channel(a: &str, b: &str) -> String {
    if a <= b { format!("{a}:{b}") } else { format!("{b}:{a}") }
}

fn chain_step(chain: &[u8; 32], tag: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"fxqe-ratchet-v1");
    h.update(b"|");
    h.update(tag);
    h.update(b"|");
    h.update(chain);
    h.finalize().into()
}

fn msg_key(shared: &[u8; 32], conv: &str, index: u64) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"fxqe-ratchet-v1");
    h.update(shared);
    h.update(conv.as_bytes());
    let mut chain: [u8; 32] = h.finalize().into();
    for _ in 0..index {
        chain = chain_step(&chain, b"next");
    }
    chain_step(&chain, b"enc")
}

pub fn encrypt(shared: &[u8; 32], conv: &str, index: u64, text: &str) -> String {
    if text.starts_with(PREFIX) {
        return text.to_string();
    }
    let key = msg_key(shared, conv, index);
    let Ok(c) = ChaCha20Poly1305::new_from_slice(&key) else { return text.to_string() };
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce);
    let aad = format!("{conv}|{index}");
    let Ok(ct) = c.encrypt(Nonce::from_slice(&nonce), Payload { msg: text.as_bytes(), aad: aad.as_bytes() }) else {
        return text.to_string();
    };
    format!("{PREFIX}{}:{}", hex::encode(nonce), hex::encode(ct))
}

pub fn decrypt(shared: &[u8; 32], conv: &str, index: u64, text: &str) -> Option<String> {
    let Some(rest) = text.strip_prefix(PREFIX) else { return Some(text.to_string()) };
    let (nh, ch) = rest.split_once(':')?;
    let nonce = hex::decode(nh).ok()?;
    let ct = hex::decode(ch).ok()?;
    if nonce.len() != 12 { return None; }
    let key = msg_key(shared, conv, index);
    let c = ChaCha20Poly1305::new_from_slice(&key).ok()?;
    let aad = format!("{conv}|{index}");
    let pt = c.decrypt(Nonce::from_slice(&nonce), Payload { msg: &ct, aad: aad.as_bytes() }).ok()?;
    String::from_utf8(pt).ok()
}
