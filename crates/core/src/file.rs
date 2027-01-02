//! 文件传输：哈希 + 发送者签名校验 → 分片传输 → 单分片重传 → 落盘复核 → 托管兜底。
//!
//! 规则（已确认）：
//! - 文件本体不进数据库，落盘到 <home>/files/
//! - 大文件分片，分片损坏只重传该片
//! - 发送方下线后，其他缓存成员可转发；都没有则回退外部托管拉取

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::crypto::canonical;
use crate::identity::{verify_canonical, Identity};
use crate::link::{self, Session};
use crate::proto::{frame, frame_kind, frame_payload, SignedMessage};
use crate::state::MsgState;
use crate::store::Store;

pub const CHUNK: usize = 256 * 1024; // 256 KiB 一片
pub const MAX_FILE: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct FileMeta {
    pub uuid: String,
    pub conv: String,
    pub sender: String,
    pub sender_public: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub chunk_size: u64,
    pub chunks: u64,
    pub ts: i64,
    #[serde(default)]
    pub expire_at: i64,
    /// 接收方只预览不保存到本机文件库（提示位，不参与签名，老客户端忽略）
    #[serde(default)]
    pub preview_only: bool,
    pub signature: String,
}

#[derive(Serialize)]
struct SignedPart<'a> {
    uuid: &'a str,
    conv: &'a str,
    sender: &'a str,
    name: &'a str,
    size: u64,
    sha256: &'a str,
    chunk_size: u64,
    chunks: u64,
    ts: i64,
    expire_at: i64,
}

impl FileMeta {
    pub fn new(id: &Identity, conv: &str, path: &Path, expire_at: i64) -> Result<Self, String> {
        Self::new_named(id, conv, path, expire_at, None)
    }

    /// 同 new，但可以指定对端看到的文件名（签名覆盖的是传出去的名字）
    pub fn new_named(id: &Identity, conv: &str, path: &Path, expire_at: i64, display_name: Option<&str>) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|e| format!("读取文件失败: {e}"))?;
        if data.len() as u64 > MAX_FILE {
            return Err("文件超过 4GiB 上限".into());
        }
        let name = display_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                path.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "unnamed.bin".into())
            });
        let sha = hex::encode(crate::crypto::sha256(&data));
        let size = data.len() as u64;
        let chunks = if size == 0 { 0 } else { (size + CHUNK as u64 - 1) / CHUNK as u64 };
        // 用「内容哈希前 16 位 + 会话短哈希」做确定性 ID，保证同一文件重发能接着传
        let conv_tag = hex::encode(crate::crypto::sha256(conv.as_bytes()));
        let uuid = format!("{}f{}", &sha[..16], &conv_tag[..8]);
        let ts = crate::now();
        let sender = id.peer_id();
        let part = SignedPart {
            uuid: &uuid,
            conv,
            sender: &sender,
            name: &name,
            size,
            sha256: &sha,
            chunk_size: CHUNK as u64,
            chunks,
            ts,
            expire_at,
        };
        let signature = id.sign_canonical(&part);
        Ok(Self {
            uuid,
            conv: conv.into(),
            sender,
            sender_public: id.public_hex(),
            name,
            size,
            sha256: sha,
            chunk_size: CHUNK as u64,
            chunks,
            ts,
            expire_at,
            preview_only: false,
            signature,
        })
    }

    pub fn verify(&self) -> bool {
        let Ok(pk) = hex::decode(&self.sender_public) else { return false };
        verify_canonical(
            &pk,
            &SignedPart {
                uuid: &self.uuid,
                conv: &self.conv,
                sender: &self.sender,
                name: &self.name,
                size: self.size,
                sha256: &self.sha256,
                chunk_size: self.chunk_size,
                chunks: self.chunks,
                ts: self.ts,
                expire_at: self.expire_at,
            },
            &self.signature,
        )
    }

    pub fn expired(&self) -> bool {
        self.expire_at > 0 && crate::now() > self.expire_at
    }
}

// ---- 极简 base64（不引额外依赖） ----
const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut lut = [255u8; 256];
    for (i, b) in B64.iter().enumerate() {
        lut[*b as usize] = i as u8;
    }
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut acc = 0u32;
    let mut bits = 0;
    for ch in s.bytes() {
        if ch == b'=' || ch == b'\n' || ch == b'\r' {
            continue;
        }
        let v = lut[ch as usize];
        if v == 255 {
            return None;
        }
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

pub fn chunk_dir(home: &Path, uuid: &str) -> PathBuf {
    let d = home.join("files").join(".part").join(uuid);
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn chunk_path_in(home: &Path, uuid: &str, index: u64) -> PathBuf {
    chunk_dir(home, uuid).join(format!("{index}.bin"))
}

pub fn chunk_path(uuid: &str, index: u64) -> PathBuf {
    chunk_path_in(&crate::default_home(), uuid, index)
}

/// 按扩展名区分媒体类型（用于文件库列表显示）
pub fn kind_of_name(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" => "image",
        "mp4" | "webm" | "mkv" | "mov" => "video",
        "mp3" | "wav" | "ogg" | "oga" | "m4a" | "flac" => "audio",
        "txt" | "md" | "log" | "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "zip" | "7z" | "rar" => "file",
        _ => "file",
    }
}

pub fn files_dir(home: &Path) -> PathBuf {
    let d = home.join("files");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// 收到的文件「仅预览」时放在这里：不算保存到本机文件库，可随时丢弃
pub fn preview_dir(home: &Path) -> PathBuf {
    files_dir(home).join("preview")
}

/// 发送文件：先发签名元数据，再逐片发；每片等确认，失败重传（最多 3 次）
pub fn send_file(addr: &str, id: &Identity, store: &Store, conv: &str, path: &str, expire_days: i64) -> Result<(String, String), String> {
    send_file_ex(addr, id, store, conv, path, expire_days, false)
}

/// preview=true：告诉对方「只预览，不用保存到本机文件库」
pub fn send_file_ex(addr: &str, id: &Identity, store: &Store, conv: &str, path: &str, expire_days: i64, preview: bool) -> Result<(String, String), String> {
    send_file_named_ex(addr, id, store, conv, path, expire_days, preview, None)
}

/// 同 send_file_ex，但可以指定对端看到的文件名（本地文件库里的名字带 uuid 前缀，不能直接当显示名）
pub fn send_file_named_ex(addr: &str, id: &Identity, store: &Store, conv: &str, path: &str, expire_days: i64, preview: bool, display_name: Option<&str>) -> Result<(String, String), String> {
    let p = Path::new(path);
    let data = std::fs::read(p).map_err(|e| format!("读取文件失败: {e}"))?;
    let expire_at = if expire_days > 0 { crate::now() + expire_days * 86400 } else { 0 };
    let shown: Option<String> = display_name.map(|n| n.trim().chars().take(120).collect::<String>()).filter(|n| !n.is_empty());
    let mut s: Session = if crate::easytier::is_peer_id(conv) { link::dial_peer(addr, id, conv)? } else { link::dial(addr, id)? };
    // 会话 ID：只有明确给了节点 ID 才当成会话；否则（CLI 没给 / 占位符）用握手时对方自报的节点 ID，
    // 免得把 "file" 这种占位符写进 FileMeta 和本地库，导致收到的文件跑到一个叫 "file" 的假会话里。
    let conv_fix: String = if crate::easytier::is_peer_id(conv) {
        conv.to_string()
    } else if crate::easytier::is_peer_id(&s.peer.peer_id) {
        s.peer.peer_id.clone()
    } else {
        conv.to_string()
    };
    let conv: &str = conv_fix.as_str();
    let mut meta = FileMeta::new_named(id, conv, p, expire_at, shown.as_deref())?;
    meta.preview_only = preview;

    if meta.name.is_empty() {
        meta.name = "unnamed.bin".into();
    }
    s.set_timeout(60);
    s.send_value(&frame("file_meta", serde_json::to_value(&meta).map_err(|e| e.to_string())?))?;
    let have: Vec<u64> = match s.recv_value(30) {
        Ok(v) if frame_kind(&v) == Some("file_ready") => frame_payload(&v)
            .and_then(|p| p.get("have"))
            .and_then(|h| serde_json::from_value(h.clone()).ok())
            .unwrap_or_default(),
        Ok(v) => return Err(format!("对方拒绝接收: {v}")),
        Err(e) => return Err(format!("等待对方接收失败: {e}")),
    };
    if !have.is_empty() {
        store.log("info", "file_resume_send", &format!("{} 跳过 {} 片", meta.uuid, have.len()));
    }

    let total = ((data.len() as u64) + CHUNK as u64 - 1) / CHUNK as u64;
    for idx in 0..total {
        if have.contains(&idx) {
            continue;
        }
        let start = idx as usize * CHUNK;
        let end = (start + CHUNK).min(data.len());
        let slice = &data[start..end];
        let mut ok = false;
        for attempt in 0..3 {
            let payload = json!({
                "uuid": meta.uuid,
                "index": idx,
                "data": b64_encode(slice)
            });
            if s.send_value(&frame("file_chunk", payload)).is_err() {
                return Err(format!("分片 {idx} 发送失败"));
            }
            match s.recv_value(20) {
                Ok(v) if frame_kind(&v) == Some("file_chunk_ack") => {
                    let got = frame_payload(&v).and_then(|p| p.get("index")).and_then(|x| x.as_u64());
                    if got == Some(idx) {
                        ok = true;
                        break;
                    }
                }
                _ => {
                    let _ = attempt;
                }
            }
        }
        if !ok {
            return Err(format!("分片 {idx} 重传 3 次仍失败"));
        }
    }
    s.send_value(&frame("file_done", json!({"uuid": meta.uuid, "sha256": meta.sha256})))?;
    let result = match s.recv_value(60) {
        Ok(v) if frame_kind(&v) == Some("file_ack") => {
            let st = frame_payload(&v).and_then(|p| p.get("state")).and_then(|x| x.as_str()).unwrap_or("delivered");
            st.to_string()
        }
        Ok(v) => format!("unknown:{v}"),
        Err(e) => format!("no_ack:{e}"),
    };

    // 本地留档：消息本体进库，文件本体落盘
    let body = crate::proto::MessageBody {
        conv: conv.into(),
        text: meta.name.clone(),
        kind: "file".into(),
        ..Default::default()
    };
    let uuid = format!("{}-m", meta.uuid);
    let _ = store.insert_message(
        &uuid,
        conv,
        &id.peer_id(),
        &id.public_hex(),
        crate::now(),
        "file",
        &serde_json::to_string(&body).unwrap_or_default(),
        "",
        MsgState::Sent.as_str(),
    );
    let dir = files_dir(&crate::default_home());
    let _ = std::fs::copy(p, dir.join(format!("{}_{}", &meta.uuid, meta.name)));
    store.log("info", "file_sent", &format!("{} {} {}B", meta.name, meta.uuid, meta.size));
    Ok((meta.uuid, result))
}

/// 多源发送：依次尝试多个地址（发送方下线时可用缓存成员或托管节点接力）
pub fn send_file_multi(
    addrs: &[String],
    id: &Identity,
    store: &Store,
    conv: &str,
    path: &str,
    expire_days: i64,
) -> Result<(String, String), String> {
    let mut last_err = String::from("没有可用地址");
    for addr in addrs {
        match send_file(addr, id, store, conv, path, expire_days) {
            Ok(r) => return Ok(r),
            Err(e) => {
                store.log("warn", "file_source_fail", &format!("{addr}: {e}"));
                last_err = format!("{addr}: {e}");
            }
        }
    }
    Err(last_err)
}

/// 接收端：把分片攒齐、复核哈希、落盘、写消息与状态机
#[derive(Default)]
pub struct Incoming {
    meta: Option<FileMeta>,
    buf: HashMap<u64, Vec<u8>>,
    got: u64,
}

impl Incoming {
    pub fn new(meta: FileMeta) -> Self {
        Self { meta: Some(meta), buf: HashMap::new(), got: 0 }
    }

    pub fn meta(&self) -> Option<&FileMeta> {
        self.meta.as_ref()
    }

    /// 收到一片就返回 true（新片），便于幂等
    pub fn put(&mut self, index: u64, data: Vec<u8>) -> bool {
        if self.buf.contains_key(&index) {
            return false;
        }
        self.buf.insert(index, data);
        self.got += 1;
        true
    }

    pub fn complete(&self) -> bool {
        self.meta.as_ref().map(|m| self.got >= m.chunks).unwrap_or(false)
    }

    /// 拼装 + 校验 + 落盘，返回 (路径, 是否校验通过)
    pub fn finish(&self, home: &Path) -> Result<(PathBuf, bool), String> {
        self.finish_with(home, false)
    }

    /// preview=true 时落到 files/preview/（临时，用户点保存才进文件库）
    pub fn finish_with(&self, home: &Path, preview: bool) -> Result<(PathBuf, bool), String> {
        let meta = self.meta.as_ref().ok_or("没有元数据")?;
        let mut all = Vec::with_capacity(meta.size as usize);
        for i in 0..meta.chunks {
            let part = self.buf.get(&i).ok_or_else(|| format!("缺少分片 {i}"))?;
            all.extend_from_slice(part);
        }
        let ok = hex::encode(crate::crypto::sha256(&all)) == meta.sha256;
        let safe_name = meta.name.replace(['/', '\\', ':'], "_");
        let dir = if preview { preview_dir(home) } else { files_dir(home) };
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("{}_{}", &meta.uuid, safe_name));
        let mut f = std::fs::File::create(&path).map_err(|e| e.to_string())?;
        f.write_all(&all).map_err(|e| e.to_string())?;
        Ok((path, ok))
    }

    /// 已收到的分片索引，用于续传协商
    pub fn have(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.buf.keys().copied().collect();
        v.sort_unstable();
        v
    }

    /// 持久化到库里，断线重连后能接着收
    pub fn persist(&self, store: &Store, meta: &FileMeta) {
        let got: Vec<u64> = self.have();
        store.save_transfer(
            &meta.uuid,
            &serde_json::to_string(meta).unwrap_or_default(),
            &serde_json::to_string(&got).unwrap_or_default(),
        );
    }

    /// 从库里恢复（分片数据本身落盘在 tmp 分片目录）
    pub fn resume(store: &Store, home: &Path, uuid: &str) -> Option<Self> {
        let (meta_json, got_json) = store.load_transfer(uuid)?;
        let meta: FileMeta = serde_json::from_str(&meta_json).ok()?;
        let got: Vec<u64> = serde_json::from_str(&got_json).unwrap_or_default();
        let mut inc = Incoming::new(meta.clone());
        for idx in got {
            let part_path = chunk_path_in(home, &meta.uuid, idx);
            if let Ok(bytes) = std::fs::read(&part_path) {
                inc.put(idx, bytes);
            }
        }
        Some(inc)
    }

    pub fn missing(&self) -> Vec<u64> {
        let n = self.meta.as_ref().map(|m| m.chunks).unwrap_or(0);
        (0..n).filter(|i| !self.buf.contains_key(i)).collect()
    }
}

/// 接收端把文件消息记进状态机
pub fn record_received(store: &Store, meta: &FileMeta, path: &Path, verified: bool) {
    // 会话归属：老版本/CLI 发来的 FileMeta.conv 可能是「发送方视角的对方节点 ID」或占位符，
    // 直接照抄会把文件记进一个不存在的会话（历史上出现过一个叫 "file" 的假会话）。
    // 规则：conv 不是节点 ID（群/其它显式会话）就照抄；是节点 ID 就归到发送者名下。
    let conv: String = if crate::easytier::is_peer_id(&meta.conv) || meta.conv.trim().is_empty() {
        meta.sender.clone()
    } else {
        meta.conv.clone()
    };
    let body = crate::proto::MessageBody {
        conv: conv.clone(),
        text: meta.name.clone(),
        kind: "file".into(),
        ..Default::default()
    };
    let uuid = format!("{}-m", meta.uuid);
    let state = if verified { MsgState::Delivered } else { MsgState::Failed };
    let _ = store.insert_message(
        &uuid,
        &conv,
        &meta.sender,
        &meta.sender_public,
        crate::now(),
        "file",
        &serde_json::to_string(&body).unwrap_or_default(),
        &meta.signature,
        state.as_str(),
    );
    store.add_receipt(&conv, &meta.sender, &uuid, if verified { "delivered" } else { "hash_mismatch" });
    store.log(
        if verified { "info" } else { "error" },
        if verified { "file_recv" } else { "file_hash_mismatch" },
        &format!("{} {} {:?}", meta.name, meta.uuid, path),
    );
}

/// 托管兜底：把文件放进本地托管目录（外部自建/购买的存储由适配器同接口实现）
pub fn stage_hosted(path: &Path, hash: &str) -> Result<PathBuf, String> {
    let dir = crate::hosted::local_dir()?;
    let dst = dir.join(hash);
    std::fs::copy(path, &dst).map_err(|e| e.to_string())?;
    Ok(dst)
}

/// 读回托管副本（发送方下线时用）
pub fn fetch_hosted(hash: &str) -> Result<Vec<u8>, String> {
    let dir = crate::hosted::local_dir()?;
    let mut f = std::fs::File::open(dir.join(hash)).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// 文件消息的规范化摘要（用于列表展示/日志）
pub fn digest(meta: &FileMeta) -> String {
    let v = json!({"uuid": meta.uuid, "name": meta.name, "size": meta.size, "sha256": meta.sha256});
    hex::encode(crate::crypto::sha256(&canonical(&v)))[..16].to_string()
}

/// 一条消息是否为文件消息
pub fn is_file_message(msg: &SignedMessage) -> bool {
    msg.body.kind == "file"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip() {
        for len in [0usize, 1, 2, 3, 4, 5, 255, 1000] {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 % 251) as u8).collect();
            let enc = b64_encode(&data);
            let dec = b64_decode(&enc).unwrap();
            assert_eq!(data, dec, "len={len}");
        }
    }

    #[test]
    fn file_meta_signature_and_tamper() {
        let id = Identity::generate();
        let p = std::env::temp_dir().join("fxqe_test_file.bin");
        std::fs::write(&p, b"hello fxqe file").unwrap();
        let meta = FileMeta::new(&id, "conv1", &p, 0).unwrap();
        assert!(meta.verify());
        let mut bad = meta.clone();
        bad.name = "改名.exe".into();
        assert!(!bad.verify(), "元数据被改必须验签失败");
        assert_eq!(meta.chunks, 1);
    }

    #[test]
    fn chunk_assembly_detects_corruption() {
        let id = Identity::generate();
        let p = std::env::temp_dir().join("fxqe_test_file2.bin");
        let big: Vec<u8> = (0..(CHUNK * 2 + 100)).map(|i| (i % 256) as u8).collect();
        std::fs::write(&p, &big).unwrap();
        let meta = FileMeta::new(&id, "c", &p, 0).unwrap();
        assert_eq!(meta.chunks, 3);

        let mut inc = Incoming::new(meta.clone());
        for i in 0..3u64 {
            let s = i as usize * CHUNK;
            let e = ((i as usize + 1) * CHUNK).min(big.len());
            inc.put(i, big[s..e].to_vec());
        }
        assert!(inc.complete());
        let home = std::env::temp_dir().join("fxqe_home_test");
        let _ = std::fs::create_dir_all(&home);
        let (path, ok) = inc.finish(&home).unwrap();
        assert!(ok);
        assert_eq!(std::fs::read::<&PathBuf>(&path).unwrap(), big);

        // 篡改一片后必须校验失败
        let mut inc2 = Incoming::new(meta);
        for i in 0..3u64 {
            let s = i as usize * CHUNK;
            let e = ((i as usize + 1) * CHUNK).min(big.len());
            let mut part = big[s..e].to_vec();
            if i == 1 {
                part[0] ^= 0xff;
            }
            inc2.put(i, part);
        }
        let (_p2, ok2) = inc2.finish(&home).unwrap();
        assert!(!ok2, "分片被篡改必须校验失败");
    }
}
