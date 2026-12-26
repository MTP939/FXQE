//! 托管适配器：把文件 / 群配置包放到外部存储。此处给出本地目录实现，
//! 远端（S3 / WebDAV / 自建 HTTP）只需实现同一 trait。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::crypto::sha256_hex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostedObject {
    pub hash: String,
    pub size: u64,
    pub expires_at: Option<i64>,
    pub location: String,
}

pub trait HostedStore {
    fn put(&self, src: &Path, expires_at: Option<i64>) -> std::io::Result<HostedObject>;
    fn fetch(&self, hash: &str, dest: &Path) -> std::io::Result<()>;
    fn invalidate(&self, hash: &str) -> std::io::Result<()>;
}

/// 本地目录托管（可指向 U 盘 / 移动硬盘 / 自建目录），用于免费额度与离线备份
pub struct LocalHosted {
    root: PathBuf,
}

impl LocalHosted {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn manifest_path(&self, hash: &str) -> PathBuf {
        self.root.join(format!("{hash}.meta.json"))
    }
}

impl HostedStore for LocalHosted {
    fn put(&self, src: &Path, expires_at: Option<i64>) -> std::io::Result<HostedObject> {
        std::fs::create_dir_all(&self.root)?;
        let data = std::fs::read(src)?;
        let hash = sha256_hex(&data);
        let dest = self.root.join(&hash);
        std::fs::write(&dest, &data)?;
        let obj = HostedObject {
            hash: hash.clone(),
            size: data.len() as u64,
            expires_at,
            location: dest.to_string_lossy().to_string(),
        };
        std::fs::write(self.manifest_path(&hash), serde_json::to_vec_pretty(&obj)?)?;
        Ok(obj)
    }

    fn fetch(&self, hash: &str, dest: &Path) -> std::io::Result<()> {
        let obj: HostedObject = serde_json::from_slice(&std::fs::read(self.manifest_path(hash))?)?;
        if let Some(exp) = obj.expires_at {
            if crate::now() > exp {
                return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "托管副本已过期"));
            }
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(self.root.join(hash), dest)?;
        Ok(())
    }

    fn invalidate(&self, hash: &str) -> std::io::Result<()> {
        let _ = std::fs::remove_file(self.root.join(hash));
        let _ = std::fs::remove_file(self.manifest_path(hash));
        Ok(())
    }
}

/// 本地托管目录（<home>/hosted），未配置外部存储时的免费兜底
pub fn local_dir() -> Result<PathBuf, String> {
    let d = crate::default_home().join("hosted");
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

/// 校验托管回来的文件是否与发送方签名中的哈希一致
pub fn verify_hash(path: &Path, expected_hash: &str) -> std::io::Result<bool> {
    let data = std::fs::read(path)?;
    Ok(sha256_hex(&data) == expected_hash)
}
