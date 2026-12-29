//! 身份密钥：ML-DSA-87（FIPS 204 Level 5），密码加密本地保存，撤销声明。

use argon2::Argon2;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use ml_dsa::signature::{Keypair, Signer, Verifier};
use ml_dsa::{EncodedSignature, EncodedVerifyingKey, ExpandedSigningKey, ExpandedSigningKeyBytes, MlDsa87, Seed, Signature, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::crypto::{canonical, sha256_hex, AeadKey};

pub type Vk = VerifyingKey<MlDsa87>;

#[derive(Clone)]
enum SignKey {
    Seeded(SigningKey<MlDsa87>),
    /// 兼容 b3.4.0 及更早版本落盘的 expanded 私钥格式（无 seed）
    Expanded(ExpandedSigningKey<MlDsa87>),
}

#[derive(Clone)]
pub struct Identity {
    signing: SignKey,
    verify_key: Vec<u8>,
}

impl Identity {
    pub fn generate() -> Self {
        let seed_bytes: [u8; 32] = rand::random();
        let seed = Seed::from(seed_bytes);
        let signing = SigningKey::<MlDsa87>::from_seed(&seed);
        let verify_key = signing.verifying_key().encode().to_vec();
        Self { signing: SignKey::Seeded(signing), verify_key }
    }

    /// 公钥字节（ML-DSA-87 固定 2592 字节）
    pub fn public_bytes(&self) -> Vec<u8> {
        self.verify_key.clone()
    }

    pub fn public_hex(&self) -> String {
        hex::encode(self.public_bytes())
    }

    /// 指纹式节点 ID：公钥 SHA-256 前 16 字节
    pub fn peer_id(&self) -> String {
        sha256_hex(&self.public_bytes())[..32].to_string()
    }

    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        match &self.signing {
            SignKey::Seeded(k) => k.sign(message).encode().to_vec(),
            SignKey::Expanded(k) => k.sign(message).encode().to_vec(),
        }
    }

    pub fn sign_canonical<T: Serialize>(&self, value: &T) -> String {
        hex::encode(self.sign(&canonical(value)))
    }

    /// 始终导出 FIPS 204 expanded 私钥字节（4896 字节），与旧版本 self_seal 派生密钥保持兼容
    #[allow(deprecated)]
    pub fn secret_bytes(&self) -> Vec<u8> {
        match &self.signing {
            SignKey::Seeded(k) => k.expanded_key().to_expanded().to_vec(),
            SignKey::Expanded(k) => k.to_expanded().to_vec(),
        }
    }

    pub fn from_secret_bytes(bytes: &[u8], verify_key: Vec<u8>) -> Option<Self> {
        if bytes.len() == 32 {
            let seed = Seed::try_from(bytes).ok()?;
            let signing = SigningKey::<MlDsa87>::from_seed(&seed);
            if signing.verifying_key().encode().as_slice() != verify_key.as_slice() {
                return None;
            }
            return Some(Self { signing: SignKey::Seeded(signing), verify_key });
        }
        let enc = ExpandedSigningKeyBytes::<MlDsa87>::try_from(bytes).ok()?;
        #[allow(deprecated)]
        let signing = ExpandedSigningKey::<MlDsa87>::from_expanded(&enc);
        if signing.verifying_key().encode().as_slice() != verify_key.as_slice() {
            return None;
        }
        Some(Self { signing: SignKey::Expanded(signing), verify_key })
    }

    /// 用「自己的私钥」派生出的对称密钥把一段本地数据封起来（本地落盘用）
    pub fn self_seal(&self, plaintext: &str) -> String {
        let mut h = sha2::Sha256::new();
        h.update(b"fxqe-self-seal-v1");
        h.update(self.secret_bytes());
        let d = h.finalize();
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&d));
        let nonce_bytes: [u8; 12] = rand::random();
        match cipher.encrypt(Nonce::from_slice(&nonce_bytes), plaintext.as_bytes()) {
            Ok(ct) => {
                let mut out = Vec::with_capacity(12 + ct.len());
                out.extend_from_slice(&nonce_bytes);
                out.extend_from_slice(&ct);
                hex::encode(out)
            }
            Err(_) => String::new(),
        }
    }

    /// 解开 self_seal 封起来的数据（必须持有同一把私钥）
    pub fn self_open(&self, sealed_hex: &str) -> Option<String> {
        let raw = hex::decode(sealed_hex).ok()?;
        if raw.len() < 12 + 16 {
            return None;
        }
        let mut h = sha2::Sha256::new();
        h.update(b"fxqe-self-seal-v1");
        h.update(self.secret_bytes());
        let d = h.finalize();
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&d));
        let pt = cipher.decrypt(Nonce::from_slice(&raw[..12]), &raw[12..]).ok()?;
        String::from_utf8(pt).ok()
    }

    /// 用密码 + 随机盐加密保存（Argon2id 派生）
    pub fn save_encrypted(&self, dir: &std::path::Path, password: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let salt: [u8; 16] = rand::random();
        let nonce_bytes: [u8; 12] = rand::random();
        let mut key = [0u8; 32];
        Argon2::default()
            .hash_password_into(password.as_bytes(), &salt, &mut key)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("argon2: {e}")))?;
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
        let ct = cipher
            .encrypt(Nonce::from_slice(&nonce_bytes), self.secret_bytes().as_slice())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::Other, "encrypt failed"))?;
        let ks = KeystoreFile {
            version: 1,
            kdf: "argon2id".into(),
            salt: hex::encode(salt),
            nonce: hex::encode(nonce_bytes),
            ciphertext: hex::encode(ct),
            public_key: self.public_hex(),
        };
        let json = serde_json::to_vec_pretty(&ks)?;
        let kp = dir.join("identity.keystore.json");
        std::fs::write(&kp, json)?;
        // 安全整改：私钥文件仅当前用户可读写（0600）
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&kp, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn load_encrypted(dir: &std::path::Path, password: &str) -> Result<Self, String> {
        let raw = std::fs::read(dir.join("identity.keystore.json")).map_err(|e| e.to_string())?;
        let ks: KeystoreFile = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        let salt = hex::decode(ks.salt).map_err(|e| e.to_string())?;
        let nonce = hex::decode(ks.nonce).map_err(|e| e.to_string())?;
        let ct = hex::decode(ks.ciphertext).map_err(|e| e.to_string())?;
        let mut key = [0u8; 32];
        Argon2::default()
            .hash_password_into(password.as_bytes(), &salt, &mut key)
            .map_err(|e| e.to_string())?;
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
        let pt = cipher
            .decrypt(Nonce::from_slice(&nonce), ct.as_slice())
            .map_err(|_| "密码错误或密钥文件损坏".to_string())?;
        let vk = hex::decode(&ks.public_key).map_err(|e| e.to_string())?;
        Self::from_secret_bytes(&pt, vk).ok_or_else(|| "密钥格式不合法".to_string())
    }
}

#[derive(Serialize, Deserialize)]
struct KeystoreFile {
    version: u8,
    kdf: String,
    salt: String,
    nonce: String,
    ciphertext: String,
    public_key: String,
}

pub fn verify_bytes(public: &[u8], message: &[u8], sig: &[u8]) -> bool {
    let Ok(vk_enc) = EncodedVerifyingKey::<MlDsa87>::try_from(public) else {
        return false;
    };
    let vk = Vk::decode(&vk_enc);
    let Ok(sig_enc) = EncodedSignature::<MlDsa87>::try_from(sig) else {
        return false;
    };
    let Ok(sig) = Signature::<MlDsa87>::decode(&sig_enc).ok_or(()) else {
        return false;
    };
    vk.verify(message, &sig).is_ok()
}

pub fn verify_canonical<T: Serialize>(public: &[u8], value: &T, sig_hex: &str) -> bool {
    let Ok(sig) = hex::decode(sig_hex) else {
        return false;
    };
    verify_bytes(public, &canonical(value), &sig)
}

/// 密钥撤销声明（删私钥前生成，手动分发）
#[derive(Serialize, Deserialize, Clone)]
pub struct RevocationStatement {
    pub public_key: String,
    pub peer_id: String,
    pub issued_at: i64,
    pub reason: String,
    pub signature: String,
}

impl Identity {
    pub fn revoke(&self, reason: &str) -> RevocationStatement {
        let body = RevocationBody {
            public_key: self.public_hex(),
            peer_id: self.peer_id(),
            issued_at: crate::now(),
            reason: reason.to_string(),
        };
        let signature = self.sign_canonical(&body);
        RevocationStatement {
            public_key: body.public_key,
            peer_id: body.peer_id,
            issued_at: body.issued_at,
            reason: body.reason,
            signature,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct RevocationBody {
    public_key: String,
    peer_id: String,
    issued_at: i64,
    reason: String,
}

pub fn verify_revocation(stmt: &RevocationStatement) -> bool {
    let Ok(pk) = hex::decode(&stmt.public_key) else {
        return false;
    };
    let body = RevocationBody {
        public_key: stmt.public_key.clone(),
        peer_id: stmt.peer_id.clone(),
        issued_at: stmt.issued_at,
        reason: stmt.reason.clone(),
    };
    verify_canonical(&pk, &body, &stmt.signature)
}

/// 会话密钥包装，便于上层统一引用
#[allow(dead_code)]
pub fn session_key(shared: &[u8], salt: &[u8], info: &[u8]) -> AeadKey {
    AeadKey::from_parts(shared, salt, info)
}

// ============ 私钥备份 / 恢复 ============
// 设计要点：
// 1. 备份文件本身仍然是 Argon2id + ChaCha20-Poly1305 加密的，落地不落明文私钥；
// 2. 文件里写死 peer_id 与公钥指纹，恢复时先核对，避免「恢复成另一个身份」；
// 3. 支持导出成一行 base64 文本，方便存密码管理器或打印成恢复卡。

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct BackupInfo {
    pub version: u8,
    pub kind: String,
    pub peer_id: String,
    pub public_key: String,
    pub fingerprint: String,
    pub created_at: i64,
    #[serde(default)]
    pub note: String,
}

#[derive(Serialize, Deserialize)]
struct BackupFile {
    info: BackupInfo,
    kdf: String,
    salt: String,
    nonce: String,
    ciphertext: String,
}

/// 公钥指纹：SHA-256 前 16 字节，按 4 字符分组，方便人眼比对
pub fn fingerprint_of(public_hex: &str) -> String {
    let h = sha256_hex(public_hex.as_bytes());
    let short: String = h.chars().take(32).collect();
    short
        .as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("-")
        .to_uppercase()
}

impl Identity {
    pub fn fingerprint(&self) -> String {
        fingerprint_of(&self.public_hex())
    }

    fn encrypt_secret(&self, password: &str) -> Result<(String, String, String), String> {
        let salt: [u8; 16] = rand::random();
        let nonce_bytes: [u8; 12] = rand::random();
        let mut key = [0u8; 32];
        Argon2::default()
            .hash_password_into(password.as_bytes(), &salt, &mut key)
            .map_err(|e| format!("argon2: {e}"))?;
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
        let ct = cipher
            .encrypt(Nonce::from_slice(&nonce_bytes), self.secret_bytes().as_slice())
            .map_err(|_| "加密失败".to_string())?;
        Ok((hex::encode(salt), hex::encode(nonce_bytes), hex::encode(ct)))
    }

    /// 导出加密备份到指定路径，返回备份信息（含指纹，供用户抄下来核对）
    pub fn export_backup(&self, path: &std::path::Path, password: &str, note: &str) -> Result<BackupInfo, String> {
        if password.chars().count() < 8 {
            return Err("备份密码至少 8 位，这是唯一能解开私钥的东西".into());
        }
        let (salt, nonce, ct) = self.encrypt_secret(password)?;
        let info = BackupInfo {
            version: 1,
            kind: "fxqe-identity-backup".into(),
            peer_id: self.peer_id(),
            public_key: self.public_hex(),
            fingerprint: self.fingerprint(),
            created_at: crate::now(),
            note: note.to_string(),
        };
        let file = BackupFile { info: info.clone(), kdf: "argon2id".into(), salt, nonce, ciphertext: ct };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let json = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())?;
        Ok(info)
    }

    /// 导出成可抄写的一行文本（.qkey 全量 base64）
    pub fn export_backup_text(&self, path: &std::path::Path, password: &str, note: &str) -> Result<(BackupInfo, String), String> {
        let info = self.export_backup(path, password, note)?;
        let raw = std::fs::read(path).map_err(|e| e.to_string())?;
        let b64 = crate::file::b64_encode(&raw);
        Ok((info, b64))
    }

    /// 不解密，只读备份文件头：确认「这是谁的备份」，恢复前先核对指纹
    pub fn inspect_backup(path: &std::path::Path) -> Result<BackupInfo, String> {
        let raw = std::fs::read(path).map_err(|e| e.to_string())?;
        let f: BackupFile = serde_json::from_slice(&raw).map_err(|_| "这不是 fxqe 的密钥备份文件".to_string())?;
        if f.info.kind != "fxqe-identity-backup" {
            return Err("文件类型不对".into());
        }
        Ok(f.info)
    }

    /// 从备份恢复：解密 + 校验身份一致性（防止版本被替换或文件被拼凑）
    pub fn import_backup(path: &std::path::Path, password: &str) -> Result<(Identity, BackupInfo), String> {
        let raw = std::fs::read(path).map_err(|e| e.to_string())?;
        let f: BackupFile = serde_json::from_slice(&raw).map_err(|_| "备份文件损坏".to_string())?;
        let salt = hex::decode(&f.salt).map_err(|e| e.to_string())?;
        let nonce = hex::decode(&f.nonce).map_err(|e| e.to_string())?;
        let ct = hex::decode(&f.ciphertext).map_err(|e| e.to_string())?;
        let mut key = [0u8; 32];
        Argon2::default()
            .hash_password_into(password.as_bytes(), &salt, &mut key)
            .map_err(|e| e.to_string())?;
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
        let pt = cipher
            .decrypt(Nonce::from_slice(&nonce), ct.as_slice())
            .map_err(|_| "密码错误或文件被改过".to_string())?;
        let vk = hex::decode(&f.info.public_key).map_err(|e| e.to_string())?;
        let id = Self::from_secret_bytes(&pt, vk).ok_or_else(|| "私钥格式不合法".to_string())?;
        // 三重校验：公钥能对上私钥、peer_id 能对上公钥、指纹能对上
        if id.public_hex() != f.info.public_key {
            return Err("公私钥不匹配，备份被篡改".into());
        }
        if id.peer_id() != f.info.peer_id {
            return Err("peer_id 与私钥不符，备份被篡改".into());
        }
        if id.fingerprint() != f.info.fingerprint {
            return Err("指纹不符，备份被篡改".into());
        }
        Ok((id, f.info))
    }

    /// 恢复后写回工作目录（覆盖前先备份旧 keystore）
    pub fn restore_to_home(&self, dir: &std::path::Path, password: &str) -> std::io::Result<()> {
        let ks = dir.join("identity.keystore.json");
        if ks.exists() {
            let stamp = crate::time_stamp().replace([' ', ':'], "-");
            let _ = std::fs::rename(&ks, dir.join(format!("identity.keystore.bak-{stamp}.json")));
        }
        self.save_encrypted(dir, password)
    }
}

#[cfg(test)]
mod backup_tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("fxqe_bak_{tag}_{}", crate::now()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn export_import_roundtrip() {
        let dir = tmp("rt");
        let id = Identity::generate();
        let p = dir.join("me.qkey");
        let info = id.export_backup(&p, "correct horse", "日常机").unwrap();
        assert_eq!(info.peer_id, id.peer_id());
        assert!(info.fingerprint.contains('-'));

        let (back, info2) = Identity::import_backup(&p, "correct horse").unwrap();
        assert_eq!(back.peer_id(), id.peer_id());
        assert_eq!(info2.fingerprint, id.fingerprint());
        // 恢复出来的身份能签出原身份公钥能验的签名
        let sig = back.sign(b"hello");
        assert!(verify_bytes(&id.public_bytes(), b"hello", &sig));
    }


    #[test]
    fn expanded_secret_compat_with_b350() {
        // b3.5.0 起落盘仍为 4896 字节 FIPS 204 expanded 私钥；验证可重新载入并保持 self_seal 兼容
        let id = Identity::generate();
        let sec = id.secret_bytes();
        assert_eq!(sec.len(), 4896, "FIPS 204 ML-DSA-87 expanded secret key is 4896 bytes");
        let back = Identity::from_secret_bytes(&sec, id.public_bytes()).expect("legacy expanded key must load");
        let sig = back.sign(b"compat");
        assert!(verify_bytes(&id.public_bytes(), b"compat", &sig));
        let sealed = id.self_seal("legacy-state");
        assert_eq!(back.self_open(&sealed).as_deref(), Some("legacy-state"));
    }

    #[test]
    fn wrong_password_fails() {
        let dir = tmp("wrong");
        let id = Identity::generate();
        let p = dir.join("me.qkey");
        id.export_backup(&p, "right-password", "").unwrap();
        assert!(Identity::import_backup(&p, "wrong-password").is_err());
    }

    #[test]
    fn tampered_backup_rejected() {
        let dir = tmp("tamper");
        let id = Identity::generate();
        let other = Identity::generate();
        let p = dir.join("me.qkey");
        id.export_backup(&p, "pw12345678", "").unwrap();
        // 把公钥换成另一个身份的，私钥不动 → 必须被拒
        let raw = std::fs::read_to_string(&p).unwrap();
        let patched = raw.replace(&id.public_hex(), &other.public_hex());
        std::fs::write(&p, patched).unwrap();
        let r = Identity::import_backup(&p, "pw12345678");
        assert!(r.is_err(), "公钥被换掉后必须恢复失败");
    }

    #[test]
    fn short_password_rejected() {
        let dir = tmp("short");
        let id = Identity::generate();
        assert!(id.export_backup(&dir.join("x.qkey"), "123", "").is_err());
    }

    #[test]
    fn inspect_without_password() {
        let dir = tmp("inspect");
        let id = Identity::generate();
        let p = dir.join("me.qkey");
        id.export_backup(&p, "pw12345678", "").unwrap();
        let info = Identity::inspect_backup(&p).unwrap();
        assert_eq!(info.peer_id, id.peer_id());
    }
}
