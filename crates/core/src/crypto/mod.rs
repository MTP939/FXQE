//! 基础密码学原语：规范化序列化、哈希、HKDF、X448、ChaCha20-Poly1305。


//! 密码学独立模块（便于单独审计）：AEAD/KDF/X448（本文件）、身份签名 `identity`、
//! 单聊 Double Ratchet `doubleratchet`、群密钥/密钥包裹 `simplex`。
pub mod doubleratchet;
pub mod identity;
pub mod simplex;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use x448::{PublicKey, Secret};

pub const AEAD_TAG: usize = 16;

/// 规范化序列化：serde_json 默认使用 BTreeMap，键按字典序输出，保证同语义同字节。
pub fn canonical<T: serde::Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec())
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().into()
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(sha256(data))
}

pub fn hkdf_expand(ikm: &[u8], salt: &[u8], info: &[u8], out: &mut [u8]) {
    let hk = Hkdf::<Sha256>::new(Some(salt), ikm);
    if hk.expand(info, out).is_err() { out.fill(0); }
}

/// X448 密钥对。私钥用 56 字节原始随机数构造，避开 rand_core 版本差异。
pub fn x448_keypair() -> (Secret, PublicKey) {
    use rand::RngCore;
    let mut raw = [0u8; 56];
    rand::thread_rng().fill_bytes(&mut raw);
    let secret = Secret::from(raw);
    let public = PublicKey::from(&secret);
    (secret, public)
}

pub fn x448_shared(secret: &Secret, peer: &PublicKey) -> [u8; 32] {
    let mut out = [0u8; 32];
    let Some(shared) = secret.as_diffie_hellman(peer) else { return out };
    hkdf_expand(shared.as_bytes(), b"fxqe-x448-salt", b"fxqe/v1/shared", &mut out);
    out
}

#[derive(Clone)]
pub struct AeadKey([u8; 32]);

impl AeadKey {
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn from_parts(ikm: &[u8], salt: &[u8], info: &[u8]) -> Self {
        let mut k = [0u8; 32];
        hkdf_expand(ikm, salt, info, &mut k);
        Self(k)
    }

    pub fn seal(&self, nonce: &[u8; 12], aad: &[u8], plain: &[u8]) -> Vec<u8> {
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.0));
        cipher
            .encrypt(Nonce::from_slice(nonce), Payload { msg: plain, aad })
            .unwrap_or_default()
    }

    pub fn open(&self, nonce: &[u8; 12], aad: &[u8], cipher_text: &[u8]) -> Option<Vec<u8>> {
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.0));
        cipher
            .decrypt(Nonce::from_slice(nonce), Payload { msg: cipher_text, aad })
            .ok()
    }
}

/// 12 字节 nonce = 4 字节会话前缀 + 8 字节方向计数器
pub fn make_nonce(prefix: [u8; 4], counter: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..4].copy_from_slice(&prefix);
    n[4..].copy_from_slice(&counter.to_be_bytes());
    n
}
