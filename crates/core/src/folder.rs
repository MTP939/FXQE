//! 文件夹共享（2.3.1）：把自己的某个本地文件夹按「只读 / 可读写」共享给好友，
//! 对方可远程浏览、下载、上传、新建文件夹、改名、删除。传输走已有的加密 link 会话，
//! 全部路径限制在共享根目录内（拒绝 ..、绝对路径、盘符与穿越符号链接）。

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use crate::file::{b64_decode, b64_encode};
use crate::identity::Identity;
use crate::link::{self, Session};
use crate::proto::{frame, frame_kind, frame_payload};
use crate::store::Store;

pub const SHARE_CHUNK: usize = 128 * 1024;
const MAX_SHARE_FILE: u64 = 1024 * 1024 * 1024;

fn rid() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let pid = std::process::id() as u64;
    format!("s{:08x}{:08x}{:04x}", (t as u32) ^ (pid as u32) << 8, (t >> 32) as u32, (n as u16) ^ (pid as u16))
}

fn clean_rel(rel: &str) -> Result<String, String> {
    let rel = rel.trim().replace('\\', "/");
    let rel = rel.trim_start_matches('/');
    if rel.is_empty() {
        return Ok(String::new());
    }
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') || part.contains('\0') {
            return Err("路径不合法".into());
        }
    }
    Ok(rel.split('/').filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/"))
}

fn safe_path(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let clean = clean_rel(rel)?;
    let root_c = std::fs::canonicalize(root).map_err(|e| format!("共享根目录不可用: {e}"))?;
    if !root_c.is_dir() {
        return Err("共享路径不是文件夹".into());
    }
    let mut p = root_c.clone();
    for c in Path::new(&clean).components() {
        match c {
            Component::Normal(x) => p.push(x),
            _ => return Err("路径不合法".into()),
        }
    }
    // 已存在的目标（或父目录）做一次规范化的前缀检查，防符号链接逃逸
    let mut probe = p.clone();
    while !probe.exists() {
        match probe.parent() {
            Some(par) if par.starts_with(&root_c) => probe = par.to_path_buf(),
            _ => break,
        }
    }
    if probe.exists() {
        let real = std::fs::canonicalize(&probe).map_err(|e| e.to_string())?;
        if !real.starts_with(&root_c) {
            return Err("路径越界".into());
        }
    }
    Ok(p)
}

fn allowed_for(row: &(String, String, String, String, String, i64), peer_id: &str) -> bool {
    let allowed: Vec<String> = serde_json::from_str(&row.4).unwrap_or_default();
    allowed.is_empty() || allowed.iter().any(|a| a == peer_id)
}

fn share_meta(row: &(String, String, String, String, String, i64), peer_id: &str) -> Value {
    let root_name = Path::new(&row.1)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| row.2.clone());
    json!({"id": row.0, "name": row.2, "mode": row.3, "root_name": root_name, "allowed_me": allowed_for(row, peer_id)})
}

fn answer(session: &mut Session, req: &str, body: Value) {
    let _ = session.send_value(&frame("share_resp", body));
    let _ = req;
}

/// 被控端一次性上传状态
pub struct PutState {
    pub share: String,
    pub rel: String,
    pub tmp: PathBuf,
    pub size: u64,
    pub sha256: String,
    pub written: u64,
    pub pw: std::fs::File,
}

#[derive(Default)]
pub struct ShareServer {
    puts: HashMap<String, PutState>,
    files: HashMap<String, (String, String, u64, u64)>, // req -> (share, rel, offset, size) 供 get 流式发送
}

/// 被控端处理 share_req / share_chunk / share_done；返回是否已处理
pub fn handle_server_frame(session: &mut Session, store: &Store, home: &Path, peer_id: &str, v: &Value, srv: &mut ShareServer) -> bool {
    let Some(kind) = frame_kind(v) else { return false };
    if kind != "share_req" && kind != "share_chunk" && kind != "share_done" {
        return false;
    }
    let Some(p) = frame_payload(v) else { return false };
    let req = p.get("req").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let action = p.get("action").and_then(|x| x.as_str()).unwrap_or("");
    match kind {
        "share_chunk" => {
            if let Some(st) = srv.puts.get_mut(&req) {
                let idx = p.get("index").and_then(|x| x.as_u64()).unwrap_or(0);
                let data = p.get("data").and_then(|x| x.as_str()).and_then(b64_decode).unwrap_or_default();
                let expect_off = idx as usize * SHARE_CHUNK;
                if expect_off as u64 != st.written {
                    // 乱序/重复：直接忽略（客户端按顺序发送）
                } else if st.pw.write_all(&data).is_ok() {
                    st.written += data.len() as u64;
                }
            }
            true
        }
        "share_done" => {
            if let Some(st) = srv.puts.remove(&req) {
                drop(st.pw);
                let final_path = match store.share(&st.share).and_then(|row| safe_path(Path::new(&row.1), &st.rel).ok()) {
                    Some(x) => x,
                    None => { answer(session, &req, json!({"req": req, "ok": false, "error": "共享或路径不存在"})); return true; }
                };
                let ok_size = st.written == st.size;
                let ok_hash = match std::fs::read(&st.tmp) {
                    Ok(b) => hex::encode(crate::crypto::sha256(&b)) == st.sha256,
                    Err(_) => false,
                };
                if !ok_size || !ok_hash {
                    let _ = std::fs::remove_file(&st.tmp);
                    answer(session, &req, json!({"req": req, "ok": false, "error": if !ok_size { "大小不符" } else { "SHA-256 校验失败" }}));
                    return true;
                }
                if let Some(par) = final_path.parent() { let _ = std::fs::create_dir_all(par); }
                match std::fs::rename(&st.tmp, &final_path) {
                    Ok(_) => answer(session, &req, json!({"req": req, "ok": true, "path": st.rel, "size": st.size})),
                    Err(e) => { let _ = std::fs::remove_file(&st.tmp); answer(session, &req, json!({"req": req, "ok": false, "error": format!("落盘失败: {e}")})); }
                }
            } else {
                answer(session, &req, json!({"req": req, "ok": false, "error": "没有进行中的上传"}));
            }
            true
        }
        _ => {
            // share_req
            if action == "shares_brief" {
                let list: Vec<Value> = store.shares().into_iter().filter(|r| allowed_for(r, peer_id)).map(|r| share_meta(&r, peer_id)).collect();
                answer(session, &req, json!({"req": req, "ok": true, "shares": list}));
                return true;
            }
            let share_id = p.get("share").and_then(|x| x.as_str()).unwrap_or("");
            let row = store.share(share_id);
            let need_write = matches!(action, "put_begin" | "mkdir" | "delete" | "rename");
            let Some(row) = row.filter(|r| allowed_for(r, peer_id)) else {
                answer(session, &req, json!({"req": req, "ok": false, "error": "没有这个共享，或对方未授权给你"}));
                return true;
            };
            if need_write && row.3 != "rw" {
                answer(session, &req, json!({"req": req, "ok": false, "error": "该共享是只读，不能修改"}));
                return true;
            }
            let root = PathBuf::from(&row.1);
            let rel = p.get("path").and_then(|x| x.as_str()).unwrap_or("");
            match action {
                "shares" => {
                    // 上层已经拿到 row；这个分支其实由 list_shares 直接 action=shares 不走这里
                    answer(session, &req, json!({"req": req, "ok": true, "share": share_meta(&row, peer_id)}));
                }
                "list" => match safe_path(&root, rel).and_then(|pp| {
                    let mut out = Vec::new();
                    for ent in std::fs::read_dir(&pp).map_err(|e| format!("读取目录失败: {e}"))? {
                        let Ok(ent) = ent else { continue };
                        let Ok(md) = ent.metadata() else { continue };
                        let name = ent.file_name().to_string_lossy().to_string();
                        out.push(json!({"name": name, "dir": md.is_dir(), "size": md.len(),
                            "mtime": md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)}));
                    }
                    out.sort_by(|a, b| {
                        let ad = a["dir"].as_bool().unwrap_or(false); let bd = b["dir"].as_bool().unwrap_or(false);
                        bd.cmp(&ad).then(a["name"].as_str().unwrap_or("").to_lowercase().cmp(&b["name"].as_str().unwrap_or("").to_lowercase()))
                    });
                    Ok(out)
                }) {
                    Ok(ents) => answer(session, &req, json!({"req": req, "ok": true, "path": clean_rel(rel).unwrap_or_default(), "entries": ents})),
                    Err(e) => answer(session, &req, json!({"req": req, "ok": false, "error": e})),
                },
                "get" => match safe_path(&root, rel) {
                    Ok(pp) if pp.is_file() => match std::fs::metadata(&pp) {
                        Ok(md) if md.len() <= MAX_SHARE_FILE => {
                            let relc = clean_rel(rel).unwrap_or_default();
                            answer(session, &req, json!({"req": req, "ok": true, "size": md.len(), "name": pp.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()}));
                            let total = (md.len() + SHARE_CHUNK as u64 - 1) / SHARE_CHUNK as u64;
                            if let Ok(mut f) = std::fs::File::open(&pp) {
                                let mut buf = vec![0u8; SHARE_CHUNK];
                                let mut idx = 0u64;
                                loop {
                                    let mut got = 0usize;
                                    while got < buf.len() {
                                        use std::io::Read;
                                        match f.read(&mut buf[got..]) { Ok(0) => break, Ok(n) => got += n, Err(_) => break }
                                    }
                                    if got == 0 && idx >= total { break; }
                                    if session.send_value(&frame("share_chunk", json!({"req": req, "index": idx, "data": b64_encode(&buf[..got])}))).is_err() { break; }
                                    idx += 1;
                                    if idx >= total { break; }
                                }
                            }
                            let _ = session.send_value(&frame("share_end", json!({"req": req, "chunks": total, "path": relc})));
                        }
                        Ok(_) => answer(session, &req, json!({"req": req, "ok": false, "error": "文件超过 1GiB 上限"})),
                        Err(e) => answer(session, &req, json!({"req": req, "ok": false, "error": e.to_string()})),
                    },
                    Ok(_) => answer(session, &req, json!({"req": req, "ok": false, "error": "不是文件"})),
                    Err(e) => answer(session, &req, json!({"req": req, "ok": false, "error": e})),
                },
                "put_begin" => {
                    let size = p.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
                    let sha = p.get("sha256").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    if size > MAX_SHARE_FILE { answer(session, &req, json!({"req": req, "ok": false, "error": "文件超过 1GiB 上限"})); return true; }
                    match safe_path(&root, rel) {
                        Ok(pp) if pp.is_dir() => answer(session, &req, json!({"req": req, "ok": false, "error": "目标是已有文件夹"})),
                        Ok(pp) => {
                            let relc = clean_rel(rel).unwrap_or_default();
                            let tmpdir = home.join("share_tmp"); let _ = std::fs::create_dir_all(&tmpdir);
                            let tmp = tmpdir.join(format!("{req}.part"));
                            match std::fs::File::create(&tmp) {
                                Ok(pw) => {
                                    srv.puts.insert(req.clone(), PutState { share: share_id.to_string(), rel: relc, tmp, size, sha256: sha, written: 0, pw });
                                    answer(session, &req, json!({"req": req, "ok": true}));
                                }
                                Err(e) => answer(session, &req, json!({"req": req, "ok": false, "error": format!("创建临时文件失败: {e}")})),
                            }
                            let _ = pp;
                        }
                        Err(e) => answer(session, &req, json!({"req": req, "ok": false, "error": e})),
                    }
                }
                "mkdir" => {
                    let out = safe_path(&root, rel).and_then(|pp| {
                        if pp.exists() { Err("已存在同名文件或文件夹".to_string()) } else { std::fs::create_dir_all(&pp).map_err(|e| e.to_string())?; Ok(clean_rel(rel).unwrap_or_default()) }
                    });
                    answer(session, &req, match out { Ok(x) => json!({"req": req, "ok": true, "path": x}), Err(e) => json!({"req": req, "ok": false, "error": e}) });
                }
                "delete" => {
                    let out = safe_path(&root, rel).and_then(|pp| {
                        if clean_rel(rel).unwrap_or_default().is_empty() { return Err("不能删除共享根目录".to_string()); }
                        if pp.is_dir() { std::fs::remove_dir_all(&pp) } else { std::fs::remove_file(&pp) }.map_err(|e| e.to_string())
                    });
                    answer(session, &req, match out { Ok(_) => json!({"req": req, "ok": true}), Err(e) => json!({"req": req, "ok": false, "error": e}) });
                }
                "rename" => {
                    let to = p.get("to").and_then(|x| x.as_str()).unwrap_or("");
                    let out = safe_path(&root, rel).and_then(|from| {
                        if clean_rel(rel).unwrap_or_default().is_empty() { return Err("不能重命名共享根目录".to_string()); }
                        let topp = safe_path(&root, to)?;
                        if topp.exists() { return Err("目标已存在".into()); }
                        std::fs::rename(&from, &topp).map_err(|e| e.to_string())?;
                        Ok(clean_rel(to).unwrap_or_default())
                    });
                    answer(session, &req, match out { Ok(x) => json!({"req": req, "ok": true, "path": x}), Err(e) => json!({"req": req, "ok": false, "error": e}) });
                }
                _ => answer(session, &req, json!({"req": req, "ok": false, "error": "未知操作"})),
            }
            true
        }
    }
}

fn connect(addr: &str, id: &Identity) -> Result<Session, String> {
    let mut s = link::dial(addr, id)?;
    s.set_timeout(60);
    Ok(s)
}

fn wait_resp(s: &mut Session, req: &str) -> Result<Value, String> {
    loop {
        let v = s.recv_value(60).map_err(|e| format!("等待共享响应失败: {e}"))?;
        if frame_kind(&v) == Some("share_resp") {
            let Some(p) = frame_payload(&v) else { continue };
            if p.get("req").and_then(|x| x.as_str()) == Some(req) {
                if p.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) { return Ok(p.clone()); }
                return Err(p.get("error").and_then(|x| x.as_str()).unwrap_or("共享操作失败").to_string());
            }
        }
    }
}

fn simple(addr: &str, id: &Identity, action: &str, share: &str, path: &str, extra: Value) -> Result<Value, String> {
    let mut s = connect(addr, id)?;
    let req = rid();
    let mut payload = json!({"req": req, "action": action, "share": share, "path": path});
    if let Some(o) = payload.as_object_mut() {
        if let Some(ex) = extra.as_object() { for (k, v) in ex { o.insert(k.clone(), v.clone()); } }
    }
    s.send_value(&frame("share_req", payload)).map_err(|e| e.to_string())?;
    wait_resp(&mut s, &req)
}

pub fn list_shares(addr: &str, id: &Identity) -> Result<Vec<Value>, String> {
    let mut s = connect(addr, id)?;
    let req = rid();
    s.send_value(&frame("share_req", json!({"req": req, "action": "shares_brief"}))).map_err(|e| e.to_string())?;
    // 被控端对 shares_brief 特殊处理（不要求 share id）；见 handle_server_frame 前置分支
    let p = wait_resp(&mut s, &req)?;
    Ok(p.get("shares").and_then(|x| x.as_array()).cloned().unwrap_or_default())
}

pub fn list_dir(addr: &str, id: &Identity, share: &str, path: &str) -> Result<Value, String> {
    simple(addr, id, "list", share, path, json!({}))
}

pub fn mkdir(addr: &str, id: &Identity, share: &str, path: &str) -> Result<Value, String> {
    simple(addr, id, "mkdir", share, path, json!({}))
}

pub fn delete(addr: &str, id: &Identity, share: &str, path: &str) -> Result<Value, String> {
    simple(addr, id, "delete", share, path, json!({}))
}

pub fn rename(addr: &str, id: &Identity, share: &str, from: &str, to: &str) -> Result<Value, String> {
    simple(addr, id, "rename", share, from, json!({"to": to}))
}

/// 下载远程共享文件到本地文件库，返回 (本地文件名, 原始文件名, 大小)
pub fn download(addr: &str, id: &Identity, home: &Path, share: &str, path: &str) -> Result<(String, String, u64), String> {
    let mut s = connect(addr, id)?;
    let req = rid();
    s.send_value(&frame("share_req", json!({"req": req, "action": "get", "share": share, "path": path}))).map_err(|e| e.to_string())?;
    let first = {
        loop {
            let v = s.recv_value(60).map_err(|e| format!("等待共享响应失败: {e}"))?;
            if frame_kind(&v) == Some("share_resp") {
                if let Some(p) = frame_payload(&v) {
                    if p.get("req").and_then(|x| x.as_str()) == Some(&req) {
                        if p.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) { break p.clone(); }
                        return Err(p.get("error").and_then(|x| x.as_str()).unwrap_or("下载失败").to_string());
                    }
                }
            }
        }
    };
    let size = first.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
    let orig = first.get("name").and_then(|x| x.as_str()).unwrap_or("download.bin").to_string();
    let mut data = Vec::with_capacity(size as usize);
    loop {
        let v = s.recv_value(120).map_err(|e| format!("接收文件失败: {e}"))?;
        match frame_kind(&v) {
            Some("share_chunk") => {
                if let Some(p) = frame_payload(&v) {
                    if p.get("req").and_then(|x| x.as_str()) == Some(&req) {
                        if let Some(d) = p.get("data").and_then(|x| x.as_str()).and_then(b64_decode) { data.extend_from_slice(&d); }
                    }
                }
            }
            Some("share_end") => break,
            _ => {}
        }
    }
    if data.len() as u64 != size { return Err(format!("大小不符（收到 {} / 预期 {}）", data.len(), size)); }
    let sha = hex::encode(crate::crypto::sha256(&data));
    // 若服务端给了 sha 可校验（当前 share_end 未带，靠 size + 加密链路完整性）
    let _ = sha;
    let dir = crate::file::files_dir(home);
    let safe = orig.replace(['/', '\\', ':'], "_");
    let local = format!("{}_{}", &rid(), safe);
    std::fs::write(dir.join(&local), &data).map_err(|e| format!("保存到文件库失败: {e}"))?;
    Ok((local, orig, size))
}

/// 下载远程共享文件并直接写到本地指定路径（挂载镜像同步用；先写 .part 再原子改名）
pub fn download_to(addr: &str, id: &Identity, share: &str, path: &str, dest: &Path) -> Result<u64, String> {
    let mut s = connect(addr, id)?;
    let req = rid();
    s.send_value(&frame("share_req", json!({"req": req, "action": "get", "share": share, "path": path}))).map_err(|e| e.to_string())?;
    let size = {
        loop {
            let v = s.recv_value(60).map_err(|e| format!("等待共享响应失败: {e}"))?;
            if frame_kind(&v) == Some("share_resp") {
                if let Some(p) = frame_payload(&v) {
                    if p.get("req").and_then(|x| x.as_str()) == Some(&req) {
                        if p.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                            break p.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
                        }
                        return Err(p.get("error").and_then(|x| x.as_str()).unwrap_or("下载失败").to_string());
                    }
                }
            }
        }
    };
    if let Some(par) = dest.parent() { std::fs::create_dir_all(par).map_err(|e| format!("建目录失败: {e}"))?; }
    let tmp = dest.with_extension("fxqe-part");
    let mut f = std::fs::File::create(&tmp).map_err(|e| format!("写入本地失败: {e}"))?;
    let mut got: u64 = 0;
    loop {
        let v = s.recv_value(120).map_err(|e| format!("接收文件失败: {e}"))?;
        match frame_kind(&v) {
            Some("share_chunk") => {
                if let Some(p) = frame_payload(&v) {
                    if p.get("req").and_then(|x| x.as_str()) == Some(&req) {
                        if let Some(d) = p.get("data").and_then(|x| x.as_str()).and_then(b64_decode) {
                            f.write_all(&d).map_err(|e| format!("写入本地失败: {e}"))?;
                            got += d.len() as u64;
                        }
                    }
                }
            }
            Some("share_end") => break,
            _ => {}
        }
    }
    drop(f);
    if got != size { let _ = std::fs::remove_file(&tmp); return Err(format!("大小不符（收到 {got} / 预期 {size}）")); }
    std::fs::rename(&tmp, dest).map_err(|e| format!("落盘失败: {e}"))?;
    Ok(got)
}

/// 上传本地文件到远程共享文件夹（目标路径含文件名）
pub fn upload(addr: &str, id: &Identity, share: &str, path: &str, data: &[u8]) -> Result<Value, String> {
    if data.len() as u64 > MAX_SHARE_FILE { return Err("文件超过 1GiB 上限".into()); }
    let mut s = connect(addr, id)?;
    let req = rid();
    let sha = hex::encode(crate::crypto::sha256(data));
    s.send_value(&frame("share_req", json!({"req": req, "action": "put_begin", "share": share, "path": path, "size": data.len(), "sha256": sha}))).map_err(|e| e.to_string())?;
    wait_resp(&mut s, &req)?;
    let total = (data.len() + SHARE_CHUNK - 1) / SHARE_CHUNK;
    for idx in 0..total {
        let start = idx * SHARE_CHUNK;
        let end = (start + SHARE_CHUNK).min(data.len());
        s.send_value(&frame("share_chunk", json!({"req": req, "index": idx, "data": b64_encode(&data[start..end])}))).map_err(|e| format!("发送分片 {idx} 失败: {e}"))?;
    }
    s.send_value(&frame("share_done", json!({"req": req}))).map_err(|e| e.to_string())?;
    wait_resp(&mut s, &req)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rel_clean_and_traversal() {
        assert_eq!(clean_rel("a/b\\c.txt").unwrap(), "a/b/c.txt");
        assert!(clean_rel("../x").is_err());
        assert!(clean_rel("a/../../x").is_err());
        assert!(clean_rel("C:/x").is_err());
        let d = std::env::temp_dir().join("fxqe_share_test_root");
        let _ = std::fs::create_dir_all(&d);
        assert!(safe_path(&d, "a/../b").is_err());
        let ok = safe_path(&d, "sub/x.txt").unwrap();
        assert!(ok.starts_with(std::fs::canonicalize(&d).unwrap()));
    }
}
