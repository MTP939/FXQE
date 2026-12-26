//! 共享文件夹挂载到本地（3.1.2）：
//! 把好友共享出来的文件夹「挂载」为本机的一个目录（Windows 下额外用 subst 映射成盘符，如 X:），
//! 由后台同步器把远端共享内容镜像到本地目录；可读写的共享还会把本地新增/修改的文件回传到远端。
//!
//! 说明：这是「镜像式挂载」（不需要管理员权限、不需要装驱动），所有文件真实落盘在本地挂载目录，
//! 本地程序能像普通文件夹一样直接打开。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::identity::Identity;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Mount {
    pub id: String,
    /// 好友节点 ID（用于在联系人里重新解析地址）
    pub conv: String,
    /// 最近一次解析到的地址（host:port），联系人里找不到时兜底
    pub addr: String,
    /// 好友昵称
    pub peer_name: String,
    pub share: String,
    pub share_name: String,
    /// 本地挂载目录
    pub local_dir: String,
    /// Windows 下映射到的盘符（如 "X"），其它系统为空
    pub letter: String,
    /// 共享是否可读写（远端设置），为真时才把本地新增/修改回传
    pub rw: bool,
    pub auto_sync: bool,
    pub last_sync: i64,
    pub last_result: String,
    pub file_count: u64,
    pub total_bytes: u64,
}

static OP_LOCK: Mutex<()> = Mutex::new(());

pub fn mounts_file(home: &Path) -> PathBuf {
    home.join("mounts.json")
}

pub fn load(home: &Path) -> Vec<Mount> {
    let p = mounts_file(home);
    std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(home: &Path, list: &[Mount]) -> Result<(), String> {
    let _ = std::fs::create_dir_all(home);
    let p = mounts_file(home);
    let tmp = home.join("mounts.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(list).unwrap_or_else(|_| "[]".into())).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

/// 默认挂载根目录：个人数据目录下的「FXQE挂载」
pub fn default_root(home: &Path) -> PathBuf {
    home.join("FXQE挂载")
}

fn safe_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if "/\\:*?\"<>|\0".contains(c) { '_' } else { c }).collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() { "共享文件夹".into() } else { s }
}

// ---------------------------------------------------------------------------
// Windows 盘符映射（subst）；其它平台为空操作
// ---------------------------------------------------------------------------
#[cfg(windows)]
fn pick_letter(taken: &[String]) -> Option<String> {
    // 从 X 往前找空闲盘符（跳过系统常用的 A-G）
    for c in ('H'..='Z').rev() {
        let l = c.to_string();
        if taken.iter().any(|t| t.eq_ignore_ascii_case(&l)) { continue; }
        let p = format!("{c}:\\");
        if !Path::new(&p).exists() { return Some(l); }
    }
    None
}

#[cfg(not(windows))]
fn pick_letter(_taken: &[String]) -> Option<String> { None }

#[cfg(windows)]
fn subst_map(letter: &str, dir: &str) -> Result<(), String> {
    if letter.is_empty() { return Ok(()); }
    let drive = format!("{}:", letter.trim_end_matches(':'));
    let out = std::process::Command::new("subst").args([&drive, dir]).output().map_err(|e| format!("subst 启动失败: {e}"))?;
    if out.status.success() { Ok(()) } else {
        Err(format!("映射盘符 {} 失败：{}", drive, String::from_utf8_lossy(&out.stderr).trim()))
    }
}

#[cfg(windows)]
fn subst_unmap(letter: &str) {
    if letter.is_empty() { return; }
    let drive = format!("{}:", letter.trim_end_matches(':'));
    let _ = std::process::Command::new("subst").args([&drive, "/D"]).output();
}

#[cfg(not(windows))]
fn subst_map(_letter: &str, _dir: &str) -> Result<(), String> { Ok(()) }

#[cfg(not(windows))]
fn subst_unmap(_letter: &str) {}

/// 程序启动时重新把已有挂载的盘符映射上（Windows 重启后 subst 会失效）
pub fn ensure_drives(home: &Path) {
    let list = load(home);
    for m in &list {
        if !m.letter.is_empty() && Path::new(&m.local_dir).is_dir() {
            let _ = subst_map(&m.letter, &m.local_dir);
        }
    }
}

/// 给界面显示的挂载信息（本地路径、Windows 盘符展示等）
pub fn view(m: &Mount) -> serde_json::Value {
    let display = if cfg!(windows) && !m.letter.is_empty() {
        format!("{}:\\", m.letter)
    } else {
        m.local_dir.clone()
    };
    serde_json::json!({
        "id": m.id, "conv": m.conv, "addr": m.addr, "peer_name": m.peer_name,
        "share": m.share, "share_name": m.share_name, "local_dir": m.local_dir,
        "letter": m.letter, "display": display, "rw": m.rw, "auto_sync": m.auto_sync,
        "last_sync": m.last_sync, "last_result": m.last_result,
        "file_count": m.file_count, "total_bytes": m.total_bytes,
    })
}

fn resolve_addr(home: &Path, m: &Mount) -> String {
    if let Ok(st) = crate::store::Store::open(&home.join("fxqe.db")) {
        if let Ok(cs) = st.contacts() {
            if let Some(c) = cs.iter().find(|c| c.peer_id == m.conv) {
                if let Some(a) = c.addr.as_deref().filter(|a| !a.is_empty()) { return a.to_string(); }
            }
        }
    }
    m.addr.clone()
}

/// 新建挂载：本地建目录（Windows 再映射一个盘符），并立刻做一次同步
pub fn create(home: &Path, id: &Identity, conv: &str, addr: &str, peer_name: &str, share: &str, share_name: &str, rw: bool) -> Result<Mount, String> {
    let _g = OP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = load(home);
    // 同一个共享重复挂载：直接返回已有的那次
    if let Some(ex) = list.iter().find(|m| m.share == share && m.conv == conv && Path::new(&m.local_dir).is_dir()) {
        return Ok(ex.clone());
    }
    if addr.trim().is_empty() { return Err("找不到对方地址（请先选中好友并保持在线探测）".into()); }
    let root = default_root(home);
    std::fs::create_dir_all(&root).map_err(|e| format!("创建挂载根目录失败: {e}"))?;
    let base = safe_name(share_name);
    let mut dir = root.join(&base);
    let mut n = 2;
    while dir.exists() {
        dir = root.join(format!("{base} ({n})"));
        n += 1;
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建挂载目录失败: {e}"))?;
    let taken: Vec<String> = list.iter().map(|m| m.letter.clone()).collect();
    let letter = pick_letter(&taken).unwrap_or_default();
    let dir_s = dir.to_string_lossy().to_string();
    let mut map_err = String::new();
    let letter_eff = if !letter.is_empty() {
        match subst_map(&letter, &dir_s) {
            Ok(()) => letter,
            Err(e) => { map_err = e; String::new() }
        }
    } else { String::new() };
    let m = Mount {
        id: format!("mt-{:08x}", (crate::now() as u32) ^ std::process::id().wrapping_mul(2654435761)),
        conv: conv.to_string(), addr: addr.to_string(), peer_name: peer_name.to_string(),
        share: share.to_string(), share_name: share_name.to_string(),
        local_dir: dir_s, letter: letter_eff.clone(), rw, auto_sync: true,
        last_sync: 0, last_result: map_err, file_count: 0, total_bytes: 0,
    };
    list.push(m.clone());
    save(home, &list)?;
    let _ = id;
    drop(_g);
    Ok(m)
}

fn join_rel(base: &str, name: &str) -> String {
    if base.is_empty() { name.to_string() } else { format!("{base}/{name}") }
}

fn local_path(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    for part in rel.split('/') { if !part.is_empty() { p.push(part); } }
    p
}

struct Stats { files: u64, bytes: u64, down: u64, up: u64, del: u64 }

fn walk_remote(addr: &str, id: &Identity, share: &str, rel: &str, out: &mut Vec<(String, bool, u64, i64)>) -> Result<(), String> {
    let v = crate::folder::list_dir(addr, id, share, rel)?;
    let ents = v.get("entries").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    for e in ents {
        let name = e.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if name.is_empty() { continue; }
        let dir = e.get("dir").and_then(|x| x.as_bool()).unwrap_or(false);
        let size = e.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
        let mtime = e.get("mtime").and_then(|x| x.as_i64()).unwrap_or(0);
        let r = join_rel(rel, &name);
        out.push((r.clone(), dir, size, mtime));
        if dir {
            walk_remote(addr, id, share, &r, out)?;
        }
    }
    Ok(())
}

fn mtime_of(p: &Path) -> i64 {
    std::fs::metadata(p).ok().and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 同步一次：远端 → 本地镜像；可读写共享再把本地新增/变更的文件回传
fn sync_mount(home: &Path, id: &Identity, m: &mut Mount) -> Result<Stats, String> {
    let addr = resolve_addr(home, m);
    if addr.is_empty() { return Err("找不到对方地址".into()); }
    let root = PathBuf::from(&m.local_dir);
    std::fs::create_dir_all(&root).map_err(|e| format!("挂载目录不可用: {e}"))?;
    let mut entries = Vec::new();
    walk_remote(&addr, id, &m.share, "", &mut entries)?;
    let mut st = Stats { files: 0, bytes: 0, down: 0, up: 0, del: 0 };
    let mut remote_files: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut remote_dirs: std::collections::HashSet<String> = std::collections::HashSet::new();

    for (rel, dir, size, mtime) in entries.clone() {
        let lp = local_path(&root, &rel);
        if dir {
            remote_dirs.insert(rel.clone());
            let _ = std::fs::create_dir_all(&lp);
            continue;
        }
        remote_files.insert(rel.clone());
        let local_meta = std::fs::metadata(&lp).ok();
        let mut did_download = false;
        match &local_meta {
            None => {
                crate::folder::download_to(&addr, id, &m.share, &rel, &lp)?;
                did_download = true;
            }
            Some(md) => {
                let lmt = mtime_of(&lp);
                let lsz = md.len();
                let local_newer = lmt > mtime + 1;
                let remote_newer = lmt < mtime - 1;
                if m.rw {
                    if local_newer && lsz != size {
                        // 本地改过：回传远端
                        let data = std::fs::read(&lp).map_err(|e| e.to_string())?;
                        crate::folder::upload(&addr, id, &m.share, &rel, &data)?;
                        st.up += 1;
                    } else if remote_newer || lsz != size {
                        crate::folder::download_to(&addr, id, &m.share, &rel, &lp)?;
                        did_download = true;
                    }
                } else if remote_newer || lsz != size {
                    crate::folder::download_to(&addr, id, &m.share, &rel, &lp)?;
                    did_download = true;
                }
            }
        }
        if did_download {
            st.down += 1;
            // 把本地文件时间对齐远端，避免下一轮把它误判成「本地新改」再回传
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&lp) {
                if mtime > 0 {
                    let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime as u64));
                }
            }
        }
        st.files += 1;
        st.bytes += size;
    }

    // 本地扫描：删除远端已不存在的旧镜像文件；可读写共享把本地新增文件上传
    let mut local_files: Vec<(String, PathBuf)> = Vec::new();
    fn scan_local(root: &Path, dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if name.ends_with(".fxqe-part") || name == "mounts.json" { continue; }
            let r = join_rel(rel, &name);
            let p = ent.path();
            if p.is_dir() { scan_local(root, &p, &r, out); } else { out.push((r, p)); }
        }
    }
    scan_local(&root, &root, "", &mut local_files);
    for (rel, lp) in local_files {
        if remote_files.contains(&rel) { continue; }
        if m.rw {
            let data = std::fs::read(&lp).map_err(|e| e.to_string())?;
            match crate::folder::upload(&addr, id, &m.share, &rel, &data) {
                Ok(_) => { st.up += 1; }
                Err(_) => { /* 远端拒绝/失败：保留本地文件，下次再试 */ }
            }
        } else {
            let _ = std::fs::remove_file(&lp);
            st.del += 1;
        }
    }
    let _ = remote_dirs;
    Ok(st)
}

/// 按 id 同步一个挂载，并把结果写回 mounts.json
pub fn sync_by_id(home: &Path, id: &Identity, mount_id: &str) -> Result<serde_json::Value, String> {
    let _g = OP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = load(home);
    let Some(idx) = list.iter().position(|m| m.id == mount_id) else { return Err("没有这个挂载".into()); };
    let mut m = list[idx].clone();
    let res = sync_mount(home, id, &mut m);
    match res {
        Ok(st) => {
            m.last_sync = crate::now();
            m.last_result = format!("同步完成：远端 {} 个文件（{} KB），拉取 {}，回传 {}，清理 {}", st.files, st.bytes / 1024, st.down, st.up, st.del);
            m.file_count = st.files;
            m.total_bytes = st.bytes;
            list[idx] = m.clone();
            let _ = save(home, &list);
            Ok(serde_json::json!({"ok": true, "pulled": st.down, "pushed": st.up, "removed": st.del, "files": st.files, "bytes": st.bytes, "mount": view(&m)}))
        }
        Err(e) => {
            m.last_sync = crate::now();
            m.last_result = format!("同步失败：{e}");
            list[idx] = m.clone();
            let _ = save(home, &list);
            Err(e)
        }
    }
}

/// 取消挂载：Windows 取消盘符映射；本地目录保留（不删用户拿到的文件）
pub fn unmount(home: &Path, mount_id: &str, remove_record: bool) -> Result<(), String> {
    let _g = OP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = load(home);
    let Some(idx) = list.iter().position(|m| m.id == mount_id) else { return Err("没有这个挂载".into()); };
    if !list[idx].letter.is_empty() { subst_unmap(&list[idx].letter); }
    if remove_record {
        list.remove(idx);
        save(home, &list)?;
    } else {
        list[idx].letter.clear();
        save(home, &list)?;
    }
    Ok(())
}

/// 给界面/测试用：手动改自动同步开关
pub fn set_auto_sync(home: &Path, mount_id: &str, on: bool) -> Result<(), String> {
    let _g = OP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = load(home);
    if let Some(m) = list.iter_mut().find(|m| m.id == mount_id) { m.auto_sync = on; }
    save(home, &list)
}

/// 后台自动同步线程：每 15 秒看一圈，对开启自动同步且距上次同步超过 30 秒的挂载做增量同步
pub fn spawn_syncer(home: PathBuf, id: Identity) {
    let _ = std::thread::Builder::new().name("fxqe-mount-sync".into()).stack_size(16 * 1024 * 1024).spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(20));
        loop {
            let list = load(&home);
            let now = crate::now();
            for m in list {
                if !m.auto_sync { continue; }
                if now - m.last_sync < 30 { continue; }
                let _ = sync_by_id(&home, &id, &m.id);
            }
            std::thread::sleep(std::time::Duration::from_secs(15));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_name_filters_separators() {
        assert_eq!(safe_name("a/b\\c:d"), "a_b_c_d");
        assert_eq!(safe_name("  .. "), "共享文件夹");
        assert_eq!(safe_name(""), "共享文件夹");
    }

    #[test]
    fn mount_record_roundtrip() {
        let dir = std::env::temp_dir().join(format!("fxqe-mount-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = Mount { id: "mt-1".into(), share: "sh-1".into(), share_name: "文档".into(), local_dir: "/tmp/x".into(), rw: true, auto_sync: true, ..Default::default() };
        save(&dir, &[m.clone()]).unwrap();
        let got = load(&dir);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].share_name, "文档");
        assert!(got[0].rw);
        let _ = std::fs::remove_dir_all(&dir);
    }
}