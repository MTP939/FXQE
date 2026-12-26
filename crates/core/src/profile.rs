//! 个人资料：头像（小尺寸 BMP，本地保存；随好友握手 / profile_update 加密同步）。
//!
//! 头像统一用 24/32 位未压缩 BMP（64×64），浏览器上传前用 canvas 缩放并编码；
//! Windows 原生 GUI 直接用 GDI `StretchDIBits` 绘制并生成窗口/任务栏图标，不需要任何图片解码库。

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AvatarInfo {
    pub width: u32,
    pub height: u32,
    pub bpp: u16,
    pub data_offset: u32,
}

fn u16le(b: &[u8], i: usize) -> u32 {
    if i + 2 > b.len() { return 0; }
    (b[i] as u32) | ((b[i + 1] as u32) << 8)
}

fn u32le(b: &[u8], i: usize) -> u32 {
    if i + 4 > b.len() { return 0; }
    (b[i] as u32) | ((b[i + 1] as u32) << 8) | ((b[i + 2] as u32) << 16) | ((b[i + 3] as u32) << 24)
}

pub fn validate_avatar_bmp(bytes: &[u8]) -> Result<AvatarInfo, String> {
    if bytes.len() < 54 { return Err("头像文件太小，不是有效 BMP".into()); }
    if &bytes[0..2] != b"BM" { return Err("头像必须是 BMP 图片".into()); }
    if bytes.len() > 256 * 1024 { return Err("头像文件过大（最多 256KB，建议 64×64）".into()); }
    let data_offset = u32le(bytes, 10);
    let dib_size = u32le(bytes, 14);
    if dib_size < 40 { return Err("只支持标准 BMP（BITMAPINFOHEADER）".into()); }
    let w = u32le(bytes, 18) as i32;
    let h_raw = u32le(bytes, 22) as i32;
    let h = h_raw.unsigned_abs();
    let wu = w.unsigned_abs();
    let planes = u16le(bytes, 26);
    let bpp = u16le(bytes, 28) as u16;
    let compression = u32le(bytes, 30);
    if planes != 1 { return Err("BMP 通道数不正确".into()); }
    if !(1..=256).contains(&wu) || !(1..=256).contains(&h) {
        return Err("头像尺寸需在 1×1 到 256×256 之间".into());
    }
    if bpp != 24 && bpp != 32 { return Err("只支持 24 位或 32 位 BMP".into()); }
    if compression != 0 { return Err("只支持未压缩 BMP".into()); }
    let stride = ((wu * bpp as u32 + 31) / 32) * 4;
    let need = data_offset as usize + stride as usize * h as usize;
    if (data_offset as usize) >= bytes.len() || need > bytes.len() {
        return Err("BMP 像素数据不完整".into());
    }
    Ok(AvatarInfo { width: wu, height: h, bpp, data_offset })
}

fn safe_peer(peer: &str) -> String {
    peer.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').take(64).collect()
}

/// 自己的头像：<home>/avatar.bmp；好友头像：<home>/avatars/<peer_id>.bmp
pub fn avatar_path(home: &Path, peer: Option<&str>) -> PathBuf {
    match peer {
        None | Some("") | Some("me") => home.join("avatar.bmp"),
        Some(p) => home.join("avatars").join(format!("{}.bmp", safe_peer(p))),
    }
}

pub fn save_avatar(home: &Path, peer: Option<&str>, bytes: &[u8]) -> Result<AvatarInfo, String> {
    let info = validate_avatar_bmp(bytes)?;
    let path = avatar_path(home, peer);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建头像目录失败：{e}"))?;
    }
    let tmp = path.with_extension(format!("bmp.tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("保存头像失败：{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("保存头像失败：{e}"))?;
    // 限制只有本机用户可读写（Windows 上忽略权限错误）
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(info)
}

pub fn load_avatar(home: &Path, peer: Option<&str>) -> Option<Vec<u8>> {
    let bytes = std::fs::read(avatar_path(home, peer)).ok()?;
    validate_avatar_bmp(&bytes).ok()?;
    Some(bytes)
}

pub fn avatar_b64(home: &Path, peer: Option<&str>) -> Option<String> {
    load_avatar(home, peer).map(|b| crate::file::b64_encode(&b))
}

pub fn save_remote_avatar_b64(home: &Path, peer_id: &str, b64: &str) -> bool {
    if peer_id.is_empty() || b64.is_empty() || b64.len() > 400_000 { return false; }
    let Some(bytes) = crate::file::b64_decode(b64) else { return false };
    save_avatar(home, Some(peer_id), &bytes).is_ok()
}

pub fn delete_remote_avatar(home: &Path, peer_id: &str) {
    let _ = std::fs::remove_file(avatar_path(home, Some(peer_id)));
}

pub fn hash_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

/// 好友头像解码、校验、落盘，并记录短哈希（用于界面缓存刷新与判断是否存在）
pub fn store_remote_avatar(store: &crate::store::Store, home: &Path, peer_id: &str, b64: &str) -> bool {
    if peer_id.is_empty() || b64.is_empty() || b64.len() > 400_000 { return false; }
    let Some(bytes) = crate::file::b64_decode(b64) else { return false };
    if save_avatar(home, Some(peer_id), &bytes).is_err() { return false; }
    store.config_set(&format!("avatar_hash:{peer_id}"), &hash_hex(&bytes)[..16]).ok();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_bmp(w: u32, h: u32) -> Vec<u8> {
        let stride = ((w * 3 + 3) / 4) * 4;
        let size = 54 + stride * h;
        let mut b = vec![0u8; size as usize];
        b[0] = b'B'; b[1] = b'M';
        b[2..6].copy_from_slice(&size.to_le_bytes());
        b[10..14].copy_from_slice(&54u32.to_le_bytes());
        b[14..18].copy_from_slice(&40u32.to_le_bytes());
        b[18..22].copy_from_slice(&(w as i32).to_le_bytes());
        b[22..26].copy_from_slice(&(h as i32).to_le_bytes());
        b[26..28].copy_from_slice(&1u16.to_le_bytes());
        b[28..30].copy_from_slice(&24u16.to_le_bytes());
        b
    }

    #[test]
    fn validate_and_roundtrip() {
        let b = tiny_bmp(64, 64);
        let info = validate_avatar_bmp(&b).unwrap();
        assert_eq!((info.width, info.height, info.bpp), (64, 64, 24));
        assert!(validate_avatar_bmp(b"not bmp").is_err());
        assert!(validate_avatar_bmp(&tiny_bmp(512, 64)).is_err());
        let home = std::env::temp_dir().join(format!("fxqe_avatar_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        save_avatar(&home, None, &b).unwrap();
        assert_eq!(load_avatar(&home, None).unwrap(), b);
        let b64 = avatar_b64(&home, None).unwrap();
        assert!(save_remote_avatar_b64(&home, "peer123", &b64));
        assert!(load_avatar(&home, Some("peer123")).is_some());
        delete_remote_avatar(&home, "peer123");
        assert!(load_avatar(&home, Some("peer123")).is_none());
        let _ = std::fs::remove_dir_all(&home);
    }
}