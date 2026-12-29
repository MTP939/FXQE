//! 借鉴 SimpleX 的「群密钥 + 按名册逐成员包裹」：
//! 每个群有一条随机 32 字节 content_key；群主把这把钥匙用 X448 密封盒
//! 逐个成员各包一份（只有对应成员的静态 X448 私钥能解开），存进 group_key_wraps。
//! 成员加群时顺带把自己的包裹取走解开，得到同一把群钥匙。
use crate::crypto::identity::Identity;
use crate::store::Store;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use rand::RngCore;
use sha2::{Digest, Sha256};
use x448::{PublicKey, Secret};

pub fn wrap_secret(id: &Identity) -> Secret { x448_secret(id) }

fn x448_secret(id: &Identity) -> Secret {
    let mut h = Sha256::new();
    h.update(b"fxqe-x448-wrap-v1");
    h.update(id.secret_bytes());
    let a = h.finalize();
    let mut h2 = Sha256::new();
    h2.update(b"fxqe-x448-wrap-v1");
    h2.update(id.secret_bytes());
    h2.update([1u8]);
    let b = h2.finalize();
    let mut out = [0u8; 56];
    out[..32].copy_from_slice(&a);
    out[32..].copy_from_slice(&b[..24]);
    // 清掉 clamping 冲突位
    out[0] &= 252;
    out[55] |= 128;
    Secret::from(out)
}

/// 本机的静态 X448 公钥（hex）——可以公开，给对方包群钥匙用
pub fn wrap_public_hex(id: &Identity) -> String {
    let s = x448_secret(id);
    let pk = PublicKey::from(&s);
    hex::encode(pk.as_bytes())
}

fn seal_key(shared: &[u8]) -> ChaCha20Poly1305 {
    let d = Sha256::digest(shared);
    { let mut k = [0u8; 32]; k.copy_from_slice(&d); ChaCha20Poly1305::new(Key::from_slice(&k)) }
}

/// 把 32 字节群钥匙包给某个 X448 公钥持有者：ephemeral_pub(56) || nonce(12) || ct
pub fn wrap_for(recipient_wrap_pub_hex: &str, key: &[u8; 32]) -> Option<String> {
    let pk_bytes = hex::decode(recipient_wrap_pub_hex).ok()?;
    let pk = PublicKey::from_bytes(&pk_bytes)?;
    let mut eph = [0u8; 56];
    rand::thread_rng().fill_bytes(&mut eph);
    eph[0] &= 252;
    eph[55] |= 128;
    let eph_secret = Secret::from_bytes(&eph)?;
    let shared = eph_secret.as_diffie_hellman(&pk)?;
    let eph_pub = PublicKey::from(&eph_secret);
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce);
    let ct = seal_key(shared.as_bytes()).encrypt(Nonce::from_slice(&nonce), &key[..]).ok()?;
    let mut out = Vec::with_capacity(56 + 12 + ct.len());
    out.extend_from_slice(eph_pub.as_bytes());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Some(hex::encode(out))
}

/// 用自己的静态私钥解开别人包给我的群钥匙
pub fn unwrap_with(id: &Identity, wrapped_hex: &str) -> Option<[u8; 32]> {
    let raw = hex::decode(wrapped_hex).ok()?;
    if raw.len() < 56 + 12 + 16 {
        return None;
    }
    let eph_pub = PublicKey::from_bytes(&raw[..56])?;
    let nonce = &raw[56..68];
    let ct = &raw[68..];
    let secret = x448_secret(id);
    let shared = secret.as_diffie_hellman(&eph_pub)?;
    let pt = seal_key(shared.as_bytes()).decrypt(Nonce::from_slice(nonce), ct).ok()?;
    if pt.len() != 32 {
        return None;
    }
    let mut k = [0u8; 32];
    k.copy_from_slice(&pt);
    Some(k)
}

pub fn new_group_key_hex() -> String {
    let mut k = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut k);
    hex::encode(k)
}

/// 群主给当前名册里每个拿得到 X448 公钥的成员各包一份群钥匙
pub fn distribute_group_key(store: &Store, id: &Identity, gid: &str) -> usize {
    let key_hex = store.group_content_key(gid);
    if key_hex.len() != 64 {
        return 0;
    }
    let mut key = [0u8; 32];
    if hex::decode_to_slice(&key_hex, &mut key).is_err() {
        return 0;
    }
    let me = id.peer_id();
    let mut n = 0;
    for m in store.members(gid) {
        if m.peer_id == me {
            continue;
        }
        let wp = store.contact_wrap_pub(&m.peer_id);
        if wp.len() < 100 {
            continue; // 还没交换过 X448 公钥
        }
        if let Some(wrapped) = wrap_for(&wp, &key) {
            store.put_group_wrap(gid, &m.peer_id, &wrapped);
            n += 1;
        }
    }
    if n > 0 {
        store.log("info", "group_key_wrapped", &format!("{gid} wraps={n}"));
    }
    n
}


// ---------------------------------------------------------------------------
// 群消息正文端到端加密：用群的 32 字节 content_key（ChaCha20-Poly1305），AAD 绑定群 ID
// 密文格式： "qe1:" + hex(nonce12) + ":" + hex(ct)
// 老消息（无 qe1: 前缀）按明文原样返回，保持向后兼容。
// ---------------------------------------------------------------------------

pub const GROUP_TEXT_PREFIX: &str = "qe1:";

fn group_cipher(key_hex: &str) -> Option<ChaCha20Poly1305> {
    let kb = hex::decode(key_hex).ok()?;
    if kb.len() != 32 {
        return None;
    }
    ChaCha20Poly1305::new_from_slice(&kb).ok()
}

/// 加密群正文：绝不明文退回。没有合法群密钥或加密失败一律返回 Err，由调用方终止发送。
pub fn encrypt_group_text(key_hex: &str, gid: &str, text: &str) -> Result<String, String> {
    let c = group_cipher(key_hex).ok_or_else(|| "群会话密钥缺失或无效，无法加密发送".to_string())?;
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce);
    let ct = c
        .encrypt(Nonce::from_slice(&nonce), chacha20poly1305::aead::Payload { msg: text.as_bytes(), aad: gid.as_bytes() })
        .map_err(|_| "群消息加密失败".to_string())?;
    Ok(format!("{GROUP_TEXT_PREFIX}{}:{}", hex::encode(nonce), hex::encode(ct)))
}

/// 解密群正文（严格）：必须带 qe1: 版本头且 AEAD 校验通过，否则返回 None（调用方应丢弃）。
pub fn decrypt_group_text(key_hex: &str, gid: &str, text: &str) -> Option<String> {
    let rest = text.strip_prefix(GROUP_TEXT_PREFIX)?;
    let c = group_cipher(key_hex)?;
    let (nh, ch) = rest.split_once(':')?;
    let nonce = hex::decode(nh).ok()?;
    let ct = hex::decode(ch).ok()?;
    if nonce.len() != 12 {
        return None;
    }
    let pt = c.decrypt(Nonce::from_slice(&nonce), chacha20poly1305::aead::Payload { msg: &ct, aad: gid.as_bytes() }).ok()?;
    String::from_utf8(pt).ok()
}

/// 给 UI 展示用：只读展示本地历史；无前缀的旧本地明文原样展示，解不开给占位提示
pub fn display_group_text(key_hex: &str, gid: &str, text: &str) -> String {
    if !text.starts_with(GROUP_TEXT_PREFIX) {
        return text.to_string();
    }
    decrypt_group_text(key_hex, gid, text).unwrap_or_else(|| "[加密消息：缺少群密钥或内容被篡改]".into())
}


/// 与会话对方的 X448 包裹公钥做 ECDH，得到双方一致的共享密钥（棘轮根密钥用）
pub fn shared_secret(id: &Identity, peer_wrap_pub_hex: &str) -> Option<[u8; 32]> {
    let raw = hex::decode(peer_wrap_pub_hex).ok()?;
    let pk = PublicKey::from_bytes(&raw)?;
    let shared = x448_secret(id).as_diffie_hellman(&pk)?;
    let mut out = [0u8; 32];
    out.copy_from_slice(&Sha256::digest(shared.as_bytes()));
    Some(out)
}


#[cfg(test)]
mod group_text_tests {
    use super::*;
    #[test]
    fn group_encrypt_requires_valid_key() {
        assert!(encrypt_group_text("", "g-1", "hi").is_err());
        assert!(encrypt_group_text("abcd", "g-1", "hi").is_err());
    }
    #[test]
    fn group_roundtrip_and_tamper_rejected() {
        let key = "11".repeat(32);
        let ct = encrypt_group_text(&key, "g-1", "你好群聊").expect("enc ok");
        assert!(ct.starts_with(GROUP_TEXT_PREFIX));
        assert_eq!(decrypt_group_text(&key, "g-1", &ct).as_deref(), Some("你好群聊"));
        // 篡改一个字节 → 必须解密失败
        let mut bad = ct.clone().into_bytes();
        let n = bad.len();
        bad[n - 1] = if bad[n - 1] == b'0' { b'1' } else { b'0' };
        let bad = String::from_utf8(bad).unwrap();
        assert!(decrypt_group_text(&key, "g-1", &bad).is_none());
        // 无版本头 / 旧明文 → 拒绝（不再是「原样放行」）
        assert!(decrypt_group_text(&key, "g-1", "plain text").is_none());
        // 换一个群 id（AAD 不同）→ 拒绝
        assert!(decrypt_group_text(&key, "g-2", &ct).is_none());
        // 前缀绕过不再生效：以 qe1: 开头的正文也能正常加密
        let ct2 = encrypt_group_text(&key, "g-1", "qe1:fake").expect("enc2");
        assert_ne!(ct2, "qe1:fake");
        assert_eq!(decrypt_group_text(&key, "g-1", &ct2).as_deref(), Some("qe1:fake"));
    }
    #[test]
    fn fuzz_smoke_group_decrypt() {
        use rand::RngCore;
        let mut rng = rand::thread_rng();
        let key = new_group_key_hex();
        let mut bad = vec![0u8; 64];
        for _ in 0..3000 {
            rng.fill_bytes(&mut bad);
            let len = (rng.next_u32() as usize) % bad.len();
            let s = format!("qe1:{}:{}", hex::encode(&bad[..len.min(12)]), hex::encode(&bad[..len]));
            assert!(decrypt_group_text(&key, "g1", &s).is_none() || len == 0);
            let raw = String::from_utf8_lossy(&bad[..len]).into_owned();
            let _ = decrypt_group_text(&key, "g1", &raw);
            let _ = decrypt_group_text(&raw, &raw, &format!("qe1:{raw}:{raw}"));
        }
    }

}
