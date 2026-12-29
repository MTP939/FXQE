//! 扩展能力：本地备份、敏感词过滤、待发重试、节点测速、日志导出、表情包、文件清理。

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde::{Deserialize, Serialize};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::identity::Identity;
use crate::link;
use crate::store::Store;

// ---------------- 敏感词过滤 ----------------

/// 命中就返回那个词，用于发送前拦截（本地运算，词表不上传）
pub fn hit_sensitive(text: &str, words: &[String]) -> Option<String> {
    let lower = text.to_lowercase();
    for w in words {
        if w.trim().is_empty() {
            continue;
        }
        if lower.contains(&w.to_lowercase()) {
            return Some(w.clone());
        }
    }
    None
}

// ---------------- 备份 / 恢复 ----------------

#[derive(Serialize, Deserialize)]
struct BackupBlob {
    version: u8,
    created_at: i64,
    peer_id: String,
    db_b64: String,
    keystore_b64: String,
}

fn argon_key(password: &str, salt: &[u8]) -> [u8; 32] {
    use argon2::Argon2;
    let mut key = [0u8; 32];
    if Argon2::default()
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .is_err()
    {
        key.fill(0);
    }
    key
}

/// 导出：数据库 + 身份密钥打包成一个密码加密的单文件
pub fn backup(home: &Path, id: &Identity, password: &str) -> Result<(PathBuf, u64), String> {
    let db = std::fs::read(home.join("fxqe.db")).map_err(|e| format!("读数据库失败: {e}"))?;
    let ks = std::fs::read(home.join("identity.keystore.json")).map_err(|e| format!("读密钥失败: {e}"))?;
    let blob = BackupBlob {
        version: 1,
        created_at: crate::now(),
        peer_id: id.peer_id(),
        db_b64: crate::file::b64_encode(&db),
        keystore_b64: crate::file::b64_encode(&ks),
    };
    let plain = serde_json::to_vec(&blob).map_err(|e| e.to_string())?;

    let salt: [u8; 16] = rand::random();
    let nonce_bytes: [u8; 12] = rand::random();
    let key = argon_key(password, &salt);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plain.as_slice())
        .map_err(|_| "加密失败".to_string())?;

    let mut out = Vec::new();
    out.extend_from_slice(b"QLKBK1\0\0");
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);

    let path = home.join(format!("backup-{}.qlkbk", crate::now()));
    std::fs::write(&path, &out).map_err(|e| e.to_string())?;
    Ok((path, out.len() as u64))
}

/// 恢复：覆盖当前数据库与密钥文件（调用方需先停掉服务）
pub fn restore(home: &Path, file: &Path, password: &str) -> Result<String, String> {
    let raw = std::fs::read(file).map_err(|e| format!("读备份失败: {e}"))?;
    if raw.len() < 8 + 16 + 12 || &raw[..8] != b"QLKBK1\0\0" {
        return Err("不是 fxqe 备份文件".into());
    }
    let salt = &raw[8..24];
    let nonce_bytes = &raw[24..36];
    let ct = &raw[36..];
    let key = argon_key(password, salt);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ct)
        .map_err(|_| "密码错误或备份损坏".to_string())?;
    let blob: BackupBlob = serde_json::from_slice(&plain).map_err(|e| e.to_string())?;
    let db = crate::file::b64_decode(&blob.db_b64).ok_or("数据库段损坏")?;
    let ks = crate::file::b64_decode(&blob.keystore_b64).ok_or("密钥段损坏")?;

    std::fs::create_dir_all(home).map_err(|e| e.to_string())?;
    std::fs::write(home.join("fxqe.db"), db).map_err(|e| e.to_string())?;
    std::fs::write(home.join("identity.keystore.json"), ks).map_err(|e| e.to_string())?;
    Ok(blob.peer_id)
}

// ---------------- 待发队列重试 ----------------

/// 一次重试扫描：成功就出队，失败计数，超过 6 次留在表里等人工处理
pub fn retry_once(id: &Identity, store: &Store) -> (usize, usize) {
    let batch = store.pending_batch(20);
    let mut ok = 0;
    let mut fail = 0;
    for (uuid, conv, to_peer, payload, _attempts) in batch {
        let Some(addr) = store
            .contacts()
            .unwrap_or_default()
            .into_iter()
            .find(|c| c.peer_id == to_peer)
            .and_then(|c| c.addr)
        else {
            store.bump_attempt(&uuid);
            fail += 1;
            continue;
        };
        let v: serde_json::Value = match serde_json::from_str(&payload) {
            Ok(v) => v,
            Err(_) => {
                store.drop_pending(&uuid);
                continue;
            }
        };
        match link::dial(&addr, id) {
            Ok(mut s) => {
                if s.send_value(&v).is_ok() {
                    store.drop_pending(&uuid);
                    store.set_state(&uuid, crate::state::MsgState::Sent.as_str()).ok();
                    store.log("info", "retry_ok", &format!("{uuid} {conv}"));
                    ok += 1;
                } else {
                    store.bump_attempt(&uuid);
                    fail += 1;
                }
            }
            Err(_) => {
                store.bump_attempt(&uuid);
                fail += 1;
            }
        }
    }
    (ok, fail)
}

// ---------------- 节点测速 ----------------

/// 单个地址的 TCP 连接耗时（毫秒），不通返回 None
pub fn rtt_ms(addr: &str) -> Option<u128> {
    let sa: SocketAddr = addr.to_socket_addrs().ok()?.next()?;
    let t = Instant::now();
    let stream = TcpStream::connect_timeout(&sa, Duration::from_millis(3000)).ok()?;
    let _ = stream.set_nodelay(true);
    Some(t.elapsed().as_millis())
}

/// 按 RTT 从快到慢排序；不通的排最后（组网时可以跳过）
pub fn rank_addrs(addrs: &[String]) -> Vec<(String, Option<u128>)> {
    let mut list: Vec<(String, Option<u128>)> = addrs.iter().map(|a| (a.clone(), rtt_ms(a))).collect();
    list.sort_by_key(|(_, ms)| ms.unwrap_or(u128::MAX));
    list
}

// ---------------- 日志导出 ----------------

/// 诊断包：把 event_log 导成 CSV，便于对方排查
pub fn export_logs(store: &Store, home: &Path) -> Result<(PathBuf, usize), String> {
    let rows = store.recent_events(5000);
    let mut out = String::from("level,kind,ts\n");
    for (level, kind, ts) in &rows {
        out.push_str(&format!("{},{},{}\n", level.replace(',', " "), kind.replace(',', " "), ts));
    }
    let path = home.join(format!("fxqe-log-{}.csv", crate::now()));
    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok((path, rows.len()))
}

// ---------------- 表情包 ----------------

pub fn import_emoji(home: &Path, store: &Store, src: &Path, group_name: &str) -> Result<String, String> {
    let data = std::fs::read(src).map_err(|e| format!("读文件失败: {e}"))?;
    if data.len() > 8 * 1024 * 1024 {
        return Err("单个表情包不得超过 8MB".into());
    }
    let hash = crate::crypto::sha256_hex(&data);
    let dir = home.join("emojis");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("png");
    let dst = dir.join(format!("{hash}.{ext}"));
    std::fs::write(&dst, &data).map_err(|e| e.to_string())?;
    store.emoji_add(&hash, &dst.to_string_lossy(), group_name);
    Ok(hash)
}

// ---------------- 文件过期清理 ----------------

/// 删除 files/ 下超过 days 天没被访问的文件；返回删除数量
pub fn clean_old_files(home: &Path, days: i64) -> usize {
    let dir = home.join("files");
    let Ok(rd) = std::fs::read_dir(&dir) else { return 0 };
    let cutoff = crate::now() - days * 86400;
    let mut n = 0;
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let Ok(meta) = p.metadata() else { continue };
        let t = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if t < cutoff && std::fs::remove_file(&p).is_ok() {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::MessageBody;
    use crate::state::MsgState;

    fn tmp_home(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fxqe_feat_{tag}_{}", crate::now()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn sensitive_words_block_local_send() {
        let words = vec!["代开发票".to_string(), "赌博".to_string()];
        assert_eq!(hit_sensitive("想找人代开发票", &words).as_deref(), Some("代开发票"));
        assert_eq!(hit_sensitive("正常聊天", &words), None);
        // 大小写不敏感
        assert!(hit_sensitive("GAMBLING 赌博", &vec!["gambling".to_string()]).is_some());
    }

    #[test]
    fn backup_roundtrip_and_wrong_password() {
        let home = tmp_home("bk");
        let store = Store::open(&home.join("fxqe.db")).unwrap();
        let id = Identity::generate();
        id.save_encrypted(&home, "login").unwrap();
        store
            .insert_message("u1", "c1", "me", "pk", 1, "text", "{\"text\":\"hi\"}", "sig", "sent")
            .unwrap();

        let (path, size) = backup(&home, &id, "backup-pass").unwrap();
        assert!(size > 1000 && path.exists());

        // 错密码必须失败
        assert!(restore(&home, &path, "wrong").is_err());

        // 清空后恢复
        std::fs::remove_file(home.join("fxqe.db")).unwrap();
        let peer = restore(&home, &path, "backup-pass").unwrap();
        assert_eq!(peer, id.peer_id());
        let s2 = Store::open(&home.join("fxqe.db")).unwrap();
        assert!(s2.message_count() >= 1);
    }

    #[test]
    fn unread_search_and_delete() {
        let home = tmp_home("msg");
        let store = Store::open(&home.join("fxqe.db")).unwrap();
        let me = "me";
        for (u, sender, seq, text) in [
            ("a", "peer", 1, "第一条消息"),
            ("b", "peer", 2, "第二条：报价 300"),
            ("c", me, 3, "我自己发的"),
        ] {
            let body = serde_json::to_string(&MessageBody { conv: "c1".into(), text: text.into(), kind: "text".into(), ..Default::default() }).unwrap();
            store.insert_message(u, "c1", sender, "pk", seq, "text", &body, "sig", MsgState::Delivered.as_str()).unwrap();
        }
        assert_eq!(store.unread_count("c1", me), 2);
        store.mark_read("c1");
        assert_eq!(store.unread_count("c1", me), 0);

        let hits = store.search("报价", None, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].uuid, "b");

        assert!(store.delete_local("b"));
        assert!(store.search("报价", None, 10).is_empty(), "已本地删除的消息不应被搜到");
    }

    #[test]
    fn emoji_import_and_gc() {
        let home = tmp_home("emoji");
        let store = Store::open(&home.join("fxqe.db")).unwrap();
        let p = home.join("cat.png");
        std::fs::write(&p, b"not-really-a-png").unwrap();
        let hash = import_emoji(&home, &store, &p, "默认").unwrap();
        assert_eq!(store.emojis().len(), 1);
        std::fs::remove_file(home.join("emojis").join(format!("{hash}.png"))).unwrap();
        assert_eq!(store.emoji_gc(), 1);
        assert!(store.emojis().is_empty());
    }

    #[test]
    fn addr_ranking_puts_unreachable_last() {
        let list = rank_addrs(&["127.0.0.1:1".into(), "127.0.0.1:9".into()]);
        assert_eq!(list.len(), 2);
        // 不通的地址 RTT 为 None，排序不能 panic
        assert!(list.iter().all(|(_, ms)| ms.is_none() || ms.unwrap() < 10000));
    }
}

// ---------------- 会话级设置：置顶 / 静音 / 草稿 / 黑名单 ----------------

fn flag_key(kind: &str, id: &str) -> String {
    format!("{kind}:{id}")
}

pub fn set_flag(store: &Store, kind: &str, id: &str, on: bool) {
    store.config_set(&flag_key(kind, id), if on { "1" } else { "0" }).ok();
}

pub fn get_flag(store: &Store, kind: &str, id: &str) -> bool {
    store.config_get(&flag_key(kind, id)).map(|v| v == "1").unwrap_or(false)
}

pub fn save_draft(store: &Store, conv: &str, text: &str) {
    store.config_set(&flag_key("draft", conv), text).ok();
}

pub fn load_draft(store: &Store, conv: &str) -> Option<String> {
    store.config_get(&flag_key("draft", conv)).filter(|v| !v.is_empty())
}

pub fn is_blocked(store: &Store, peer: &str) -> bool {
    get_flag(store, "block", peer)
}

/// 定时销毁：给会话设 TTL（天），到期消息直接物理删除（本地与对方各自独立生效）
pub fn sweep_ttl(store: &Store, conv: &str) -> usize {
    let Some(days) = store.config_get(&flag_key("ttl", conv)).and_then(|v| v.parse::<i64>().ok()) else {
        return 0;
    };
    if days <= 0 {
        return 0;
    }
    let cutoff = crate::now() - days * 86400;
    store.purge_before(conv, cutoff)
}

// ---------------- HTML 导出 ----------------

pub fn export_html(store: &Store, home: &Path, conv: &str) -> Result<(PathBuf, usize), String> {
    let msgs = store.conv_messages(conv, 100000);
    let mut html = String::from(
        "<!doctype html><meta charset=utf-8><title>FXQE 会话导出</title>\
         <style>body{font:14px/1.6 system-ui;background:#111;color:#ddd;max-width:760px;margin:24px auto;padding:0 16px}\
         .m{margin:10px 0;padding:8px 12px;background:#1b1b1b;border-radius:8px}.s{color:#888;font-size:12px}</style>",
    );
    html.push_str(&format!("<h2>会话 {}</h2>", conv));
    for m in &msgs {
        let text = serde_json::from_str::<crate::proto::MessageBody>(&m.body)
            .map(|b| b.text)
            .unwrap_or_else(|_| m.body.clone());
        html.push_str(&format!(
            "<div class=m><div class=s>{} · {}</div>{}</div>",
            m.sender,
            m.ts,
            html_escape(&text)
        ));
    }
    let path = home.join(format!("export-{conv}-{}.html", crate::now()));
    std::fs::write(&path, html).map_err(|e| e.to_string())?;
    Ok((path, msgs.len()))
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
