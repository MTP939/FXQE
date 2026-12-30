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

/// 流式计算文件 SHA-256（大文件不整块读入内存）；读取失败返回 None
pub fn sha256_file(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 { break; }
        h.update(&buf[..n]);
    }
    Some(hex::encode(h.finalize()))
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

#[cfg(test)]
mod kats {
    use super::*;
    fn h(s: &str) -> Vec<u8> { hex::decode(s.replace(['\n',' ','\r'], "")).expect("hex") }

    /// RFC 7748 §6.2 X448 官方测试向量（Alice/Bob 公钥与共享密钥）
    #[test]
    fn kat_rfc7748_x448() {
        let a = Secret::from_bytes(&h("9a8f4925d1519f5775cf46b04b5800d4ee9ee8bae8bc5565d498c28dd9c9baf574a9419744897391006382a6f127ab1d9ac2d8c0a598726b")).expect("a");
        let b = Secret::from_bytes(&h("1c306a7ac2a0e2e0990b294470cba339e6453772b075811d8fad0d1d6927c120bb5ee8972b0d3e21374c9c921b09d1b0366f10b65173992d")).expect("b");
        assert_eq!(PublicKey::from(&a).as_bytes().as_slice(), h("9b08f7cc31b7e3e67d22d5aea121074a273bd2b83de09c63faa73d2c22c5d9bbc836647241d953d40c5b12da88120d53177f80e532c41fa0").as_slice());
        assert_eq!(PublicKey::from(&b).as_bytes().as_slice(), h("3eb7a829b0cd20f5bcfc0b599b6feccf6da4627107bdb0d4f345b43027d8b972fc3e34fb4232a13ca706dcb57aec3dae07bdc1c67bf33609").as_slice());
        let sa = a.as_diffie_hellman(&PublicKey::from(&b)).expect("shared").as_bytes().to_vec();
        assert_eq!(sa.as_slice(), h("07fff4181ac6cc95ec1c16a94a0f74d12da232ce40a77552281d282bb60c0b56fd2464c335543936521c24403085d59a449a5037514a879d").as_slice());
    }

    /// RFC 8439 §2.8.2 AEAD_CHACHA20_POLY1305 官方测试向量（密文 + 16 字节 tag）
    #[test]
    fn kat_rfc8439_chacha20poly1305() {
        let key = AeadKey::new(h("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f").try_into().unwrap());
        let nonce: [u8; 12] = h("070000004041424344454647").try_into().unwrap();
        let aad = h("50515253c0c1c2c3c4c5c6c7");
        let pt = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let out = key.seal(&nonce, &aad, pt);
        let expect = h("d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d63dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b3692ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc3ff4def08e4b7a9de576d26586cec64b61161ae10b594f09e26a7e902ecbd0600691");
        assert_eq!(out, expect, "ChaCha20-Poly1305 与 RFC 8439 向量不一致");
        assert_eq!(key.open(&nonce, &aad, &out).as_deref(), Some(&pt[..]));
        // 篡改密文/标签/AAD 必须拒绝
        let mut bad = out.clone(); bad[0] ^= 1;
        assert!(key.open(&nonce, &aad, &bad).is_none());
        assert!(key.open(&nonce, &aad[..aad.len()-1], &out).is_none());
    }

    /// RFC 5869 Appendix A.1 HKDF-SHA256 测试向量
    #[test]
    fn kat_rfc5869_hkdf() {
        let ikm = vec![0x0bu8; 22];
        let salt = h("000102030405060708090a0b0c");
        let info = h("f0f1f2f3f4f5f6f7f8f9");
        let mut out = [0u8; 42];
        hkdf_expand(&ikm, &salt, &info, &mut out);
        assert_eq!(out.as_slice(), h("3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865").as_slice());
    }

    /// SHA-256 标准向量
    #[test]
    fn kat_sha256_abc() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let mut hdr = [0u8; 12]; hdr[..4].copy_from_slice(&[1,2,3,4]); hdr[4..].copy_from_slice(&7u64.to_be_bytes());
        assert_eq!(make_nonce([1,2,3,4], 7), hdr);
    }

    /// 确定性 fuzz 冒烟：随机/变异密文输入不得 panic
    #[test]
    fn fuzz_smoke_aead_open() {
        use rand::RngCore;
        let mut rng = rand::thread_rng();
        let key = AeadKey::new([7u8; 32]);
        let nonce = [0u8; 12];
        for _ in 0..4000 {
            let len = (rng.next_u32() % 256) as usize;
            let mut buf = vec![0u8; len];
            rng.fill_bytes(&mut buf);
            let _ = key.open(&nonce, b"", &buf);
        }
        // 变异合法密文
        let good = key.seal(&nonce, b"aad", b"hello fuzz");
        for i in 0..good.len() {
            let mut m = good.clone();
            m[i] ^= 0x80;
            assert!(key.open(&nonce, b"aad", &m).is_none(), "bit flip at {i} must fail");
        }
    }
}
