//! FXQE 小程序（Mini App）注册、静态资源、键值存储与 SDK 生成。
//!
//! 小程序 = `<home>/miniapps/<id>/manifest.json` + `index.html`（及可选静态资源）。
//! 宿主界面用 sandbox iframe 打开小程序，只允许通过 postMessage 调用宿主代理的接口；
//! 权限在 manifest.permissions 声明，前端/宿主调用前校验。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const MAX_HTML: usize = 512 * 1024;
/// 单个 WASM 模块上限（二进制体积）
pub const MAX_WASM: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TabBarItem {
    #[serde(default)] pub page: String,
    #[serde(default)] pub text: String,
    #[serde(default)] pub icon: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    #[serde(default)] pub version: String,
    #[serde(default)] pub description: String,
    #[serde(default)] pub author: String,
    #[serde(default = "default_entry")] pub entry: String,
    #[serde(default)] pub permissions: Vec<String>,
    #[serde(default)] pub icon: String,
    #[serde(default)] pub builtin: bool,
    #[serde(default)] pub category: String,
    #[serde(default)] pub domains: Vec<String>,
    #[serde(default)] pub tab_bar: Vec<TabBarItem>,
}
fn default_entry() -> String { "index.html".into() }

pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn root(home: &Path) -> PathBuf { home.join("miniapps") }
pub fn app_dir(home: &Path, id: &str) -> Option<PathBuf> {
    if !valid_id(id) { return None; }
    Some(root(home).join(id))
}

pub fn load_manifest(home: &Path, id: &str) -> Option<Manifest> {
    let dir = app_dir(home, id)?;
    let raw = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
    let mut m: Manifest = serde_json::from_str(&raw).ok()?;
    if m.id.is_empty() { m.id = id.to_string(); }
    if m.entry.trim().is_empty() || m.entry.contains("..") { m.entry = default_entry(); }
    Some(m)
}

pub fn list(home: &Path) -> Vec<Manifest> {
    ensure_builtin(home);
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root(home)) {
        for e in rd.flatten() {
            if let Some(id) = e.file_name().to_str().map(|s| s.to_string()) {
                if let Some(m) = load_manifest(home, &id) { out.push(m); }
            }
        }
    }
    out.sort_by(|a, b| b.builtin.cmp(&a.builtin).then(a.name.cmp(&b.name)));
    out
}

/// 规范化权限（去重，只保留已知权限 + 自定义权限字符串）
pub fn clean_perms(perms: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for p in perms {
        let p = p.trim().to_string();
        if p.is_empty() || p.len() > 32 || out.contains(&p) { continue; }
        out.push(p);
    }
    out
}

/// 规范化网络白名单域名：只保留 host / *.host 形式，最多 10 条
pub fn clean_domains(list: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in list {
        let mut d = raw.trim().to_ascii_lowercase();
        for pre in ["https://", "http://"] { if let Some(x) = d.strip_prefix(pre) { d = x.to_string(); break; } }
        if let Some(pos) = d.find('/') { d = d[..pos].to_string(); }
        if let Some(pos) = d.find(':') { d = d[..pos].to_string(); }
        d = d.trim_start_matches("*.").to_string();
        let clean = d.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') && d.contains('.') && d.len() <= 100 && !d.starts_with('.') && !d.ends_with('.');
        let item = if clean { format!("*.{}", d) } else { String::new() };
        let raw_clean = raw.trim().to_ascii_lowercase();
        let item = if raw_clean.starts_with("*.") { item } else {
            let mut x = raw_clean.clone();
            for pre in ["https://", "http://"] { if let Some(y) = x.strip_prefix(pre) { x = y.to_string(); break; } }
            if let Some(pos) = x.find('/') { x = x[..pos].to_string(); }
            if let Some(pos) = x.find(':') { x = x[..pos].to_string(); }
            if clean && x == item.trim_start_matches("*.") { item.trim_start_matches("*.").to_string() } else { String::new() }
        };
        if !item.is_empty() && item != "*" && !item.ends_with("*") && !out.contains(&item) && out.len() < 10 {
            out.push(item);
        }
    }
    out
}

pub fn clean_tabs(tabs: &[TabBarItem]) -> Vec<TabBarItem> {
    let mut out = Vec::new();
    for t in tabs {
        if out.len() >= 5 { break; }
        let Ok(page) = safe_rel(&t.page) else { continue; };
        if !(page.ends_with(".html") || page.ends_with(".htm")) { continue; }
        let text: String = t.text.trim().chars().take(8).collect();
        let icon: String = t.icon.trim().chars().take(4).collect();
        out.push(TabBarItem { page, text: if text.is_empty() { "页面".into() } else { text }, icon });
    }
    out
}

pub fn register(home: &Path, m: Manifest, html: Option<&str>) -> Result<Manifest, String> {
    if let Some(old) = load_manifest(home, &m.id) {
        if old.builtin { return Err("内置小程序受保护，不能修改或覆盖；请复制为新 ID 再保存".into()); }
    }
    register_raw(home, m, html)
}

fn register_raw(home: &Path, mut m: Manifest, html: Option<&str>) -> Result<Manifest, String> {
    if !valid_id(&m.id) { return Err("小程序 ID 只能包含字母、数字、- 和 _，最长 32 位".into()); }
    if m.name.trim().is_empty() { return Err("小程序名称不能为空".into()); }
    m.name = m.name.trim().chars().take(40).collect();
    if m.version.trim().is_empty() { m.version = "1.0.0".into(); }
    if m.entry.trim().is_empty() || m.entry.contains("..") || m.entry.starts_with('/') { m.entry = default_entry(); }
    m.permissions = clean_perms(&m.permissions);
    m.icon = if m.icon.trim().is_empty() { "🧩".into() } else { m.icon.trim().chars().take(4).collect() };
    m.description = m.description.trim().chars().take(200).collect();
    m.category = m.category.trim().chars().take(16).collect();
    m.domains = clean_domains(&m.domains);
    m.tab_bar = clean_tabs(&m.tab_bar);
    let dir = app_dir(home, &m.id).ok_or_else(|| "非法小程序 ID".to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败：{e}"))?;
    let raw = serde_json::to_string_pretty(&m).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("manifest.json"), raw).map_err(|e| format!("写 manifest 失败：{e}"))?;
    if let Some(h) = html {
        if h.len() > MAX_HTML { return Err(format!("HTML 太大（上限 {} KB）", MAX_HTML / 1024)); }
        std::fs::write(dir.join(&m.entry), h).map_err(|e| format!("写入口文件失败：{e}"))?;
    } else if !dir.join(&m.entry).exists() {
        std::fs::write(dir.join(&m.entry), default_html(&m.name)).map_err(|e| format!("写入口文件失败：{e}"))?;
    }
    Ok(m)
}

pub fn remove(home: &Path, id: &str) -> Result<(), String> {
    let dir = app_dir(home, id).ok_or_else(|| "非法小程序 ID".to_string())?;
    if let Some(m) = load_manifest(home, id) {
        if m.builtin { return Err("内置示例小程序不能删除".into()); }
    }
    if !dir.exists() { return Err("小程序不存在".into()); }
    std::fs::remove_dir_all(&dir).map_err(|e| format!("删除失败：{e}"))
}

/// 读小程序静态文件；返回 (字节, Content-Type)
pub fn read_file(home: &Path, id: &str, rel: &str) -> Result<(Vec<u8>, &'static str), String> {
    let dir = app_dir(home, id).ok_or_else(|| "非法小程序 ID".to_string())?;
    let m = load_manifest(home, id).ok_or_else(|| "小程序不存在".to_string())?;
    let rel = rel.trim_start_matches('/');
    let rel = if rel.is_empty() { m.entry.as_str() } else { rel };
    if rel.contains("..") || rel.starts_with('/') || rel.contains('\\') { return Err("非法路径".into()); }
    let p = dir.join(rel);
    let canon_dir = dir.canonicalize().map_err(|e| e.to_string())?;
    let canon = p.canonicalize().map_err(|_| "文件不存在".to_string())?;
    if !canon.starts_with(&canon_dir) { return Err("非法路径".into()); }
    let bytes = std::fs::read(&canon).map_err(|e| e.to_string())?;
    let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
    let ct = match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "txt" | "md" => "text/plain; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    };
    Ok((bytes, ct))
}

fn storage_path(home: &Path, id: &str) -> Option<PathBuf> {
    Some(app_dir(home, id)?.join("storage.json"))
}
pub fn storage_get(home: &Path, id: &str, key: &str) -> Result<Option<serde_json::Value>, String> {
    let p = storage_path(home, id).ok_or_else(|| "非法小程序 ID".to_string())?;
    let map: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(&p).ok()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    Ok(map.get(key).cloned())
}
pub fn storage_set(home: &Path, id: &str, key: &str, value: serde_json::Value) -> Result<(), String> {
    if key.is_empty() || key.len() > 64 { return Err("key 长度 1~64".into()); }
    let dir = app_dir(home, id).ok_or_else(|| "非法小程序 ID".to_string())?;
    if load_manifest(home, id).is_none() { return Err("小程序不存在".into()); }
    let p = dir.join("storage.json");
    let mut map: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(&p).ok()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let txt = value.to_string();
    if txt.len() > 4096 { return Err("value 太大（上限 4KB）".into()); }
    if value.is_null() { map.remove(key); } else { map.insert(key.to_string(), value); }
    if map.len() > 64 { return Err("最多保存 64 个键".into()); }
    std::fs::write(&p, serde_json::to_string(&map).unwrap_or_default()).map_err(|e| e.to_string())
}

/// 小程序文件（文本 + 可选的 .wasm 二进制模块），用于多文件小程序的读写
#[derive(Debug, Clone, Serialize)]
pub struct FileInfo { pub path: String, pub size: usize }

pub const MAX_TEXT_FILE: usize = 256 * 1024;
const RESERVED: [&str; 2] = ["manifest.json", "storage.json"];

fn safe_rel(rel: &str) -> Result<String, String> {
    let rel = rel.trim().replace('\\', "/");
    let rel = rel.trim_start_matches('/').to_string();
    if rel.is_empty() || rel.len() > 160 { return Err("路径长度 1~160".into()); }
    if RESERVED.contains(&rel.as_str()) { return Err("该文件由系统保留".into()); }
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.chars().any(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')) {
            return Err("路径只能包含字母、数字、-、_、. 和 /，且不能含 ..".into());
        }
    }
    let ext = rel.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "html" | "htm" | "js" | "mjs" | "css" | "json" | "svg" | "txt" | "md" | "wasm") {
        return Err("仅支持文本文件 + .wasm：html/js/css/json/svg/txt/md/wasm".into());
    }
    Ok(rel)
}

/// 极简 Base64（避免为小程序二进制额外引入依赖）
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64[((n >> 18) & 63) as usize] as char);
        out.push(B64[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { B64[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[(n & 63) as usize] as char } else { '=' });
    }
    out
}
pub fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.len() % 4 != 0 { return Err("Base64 长度必须是 4 的倍数".into()); }
    let val = |c: u8| -> Result<u32, String> {
        match c { b'A'..=b'Z' => Ok((c - b'A') as u32), b'a'..=b'z' => Ok((c - b'a' + 26) as u32),
            b'0'..=b'9' => Ok((c - b'0' + 52) as u32), b'+' => Ok(62), b'/' => Ok(63), _ => Err("Base64 含非法字符".into()) }
    };
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for (ci, chunk) in clean.chunks(4).enumerate() {
        let last = ci + 1 == clean.len() / 4;
        let pad = chunk.iter().filter(|&&c| c == b'=').count();
        if pad > 0 && (!last || pad > 2 || chunk[0] == b'=' || chunk[1] == b'=') { return Err("Base64 填充非法".into()); }
        let n = (val(chunk[0])? << 18) | (val(chunk[1])? << 12)
            | (if chunk[2] == b'=' { 0 } else { val(chunk[2])? << 6 })
            | (if chunk[3] == b'=' { 0 } else { val(chunk[3])? });
        out.push(((n >> 16) & 255) as u8);
        if chunk[2] != b'=' { out.push(((n >> 8) & 255) as u8); }
        if chunk[3] != b'=' { out.push((n & 255) as u8); }
    }
    Ok(out)
}

fn has_wasm_magic(bytes: &[u8]) -> bool { bytes.len() >= 8 && &bytes[..4] == b"\0asm" }

/// 写入 WASM 模块的原始字节（内置示例安装用，不做内置保护）
fn write_wasm_raw(home: &Path, id: &str, rel: &str, bytes: &[u8]) -> Result<(), String> {
    let rel = safe_rel(rel)?;
    if !rel.ends_with(".wasm") { return Err("只允许写入 .wasm 二进制".into()); }
    if bytes.len() > MAX_WASM { return Err(format!("WASM 太大（上限 {} KB）", MAX_WASM / 1024)); }
    if !has_wasm_magic(bytes) { return Err("不是合法的 WASM 模块（缺少 \\0asm 魔数）".into()); }
    let dir = app_dir(home, id).ok_or_else(|| "非法小程序 ID".to_string())?;
    if load_manifest(home, id).is_none() { return Err("小程序不存在".into()); }
    let p = dir.join(&rel);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
        let canon_dir = dir.canonicalize().map_err(|e| e.to_string())?;
        let canon_parent = parent.canonicalize().map_err(|e| e.to_string())?;
        if !canon_parent.starts_with(&canon_dir) { return Err("非法路径".into()); }
    }
    std::fs::write(&p, bytes).map_err(|e| format!("写 WASM 失败：{e}"))
}

/// 上传 WASM 模块（Base64）。用户自建小程序可用；内置小程序受保护。
pub fn write_wasm_b64(home: &Path, id: &str, rel: &str, b64: &str) -> Result<usize, String> {
    let m = load_manifest(home, id).ok_or_else(|| "小程序不存在".to_string())?;
    if m.builtin { return Err("内置小程序受保护，不能修改文件".into()); }
    let bytes = b64_decode(b64)?;
    write_wasm_raw(home, id, rel, &bytes)?;
    Ok(bytes.len())
}

/// 读取 `.wasm` 原始字节（供宿主桥以 Base64 转发给沙箱 iframe，规避不透明源 fetch 的 CORS 限制）
pub fn read_wasm(home: &Path, id: &str, rel: &str) -> Result<Vec<u8>, String> {
    let rel = safe_rel(rel)?;
    if !rel.ends_with(".wasm") { return Err("只允许读取 .wasm 文件".into()); }
    let (bytes, _) = read_file(home, id, &rel)?;
    if bytes.len() > MAX_WASM { return Err("WASM 超过大小上限".into()); }
    Ok(bytes)
}

pub fn write_file(home: &Path, id: &str, rel: &str, content: &str) -> Result<(), String> {
    let m = load_manifest(home, id).ok_or_else(|| "小程序不存在".to_string())?;
    if m.builtin { return Err("内置小程序受保护，不能修改文件".into()); }
    write_file_raw(home, id, rel, content)
}

fn write_file_raw(home: &Path, id: &str, rel: &str, content: &str) -> Result<(), String> {
    let rel = safe_rel(rel)?;
    if rel.ends_with(".wasm") { return Err("WASM 是二进制文件，请用二进制上传接口".into()); }
    let dir = app_dir(home, id).ok_or_else(|| "非法小程序 ID".to_string())?;
    if load_manifest(home, id).is_none() { return Err("小程序不存在".into()); }
    if content.len() > MAX_TEXT_FILE { return Err(format!("单个文件太大（上限 {} KB）", MAX_TEXT_FILE / 1024)); }
    let p = dir.join(&rel);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
        let canon_dir = dir.canonicalize().map_err(|e| e.to_string())?;
        let canon_parent = parent.canonicalize().map_err(|e| e.to_string())?;
        if !canon_parent.starts_with(&canon_dir) { return Err("非法路径".into()); }
    }
    std::fs::write(&p, content).map_err(|e| format!("写文件失败：{e}"))
}

pub fn delete_file(home: &Path, id: &str, rel: &str) -> Result<(), String> {
    let rel = safe_rel(rel)?;
    let m = load_manifest(home, id).ok_or_else(|| "小程序不存在".to_string())?;
    if m.builtin { return Err("内置小程序受保护，不能删除文件".into()); }
    if rel == m.entry { return Err("入口文件不能删除".into()); }
    let dir = app_dir(home, id).ok_or_else(|| "非法小程序 ID".to_string())?;
    let p = dir.join(&rel);
    let canon_dir = dir.canonicalize().map_err(|e| e.to_string())?;
    let canon = p.canonicalize().map_err(|_| "文件不存在".to_string())?;
    if !canon.starts_with(&canon_dir) || !canon.is_file() { return Err("非法路径".into()); }
    std::fs::remove_file(&canon).map_err(|e| format!("删除失败：{e}"))
}

pub fn list_files(home: &Path, id: &str) -> Result<Vec<FileInfo>, String> {
    let dir = app_dir(home, id).ok_or_else(|| "非法小程序 ID".to_string())?;
    if load_manifest(home, id).is_none() { return Err("小程序不存在".into()); }
    let mut out = Vec::new();
    fn walk(base: &Path, cur: &Path, depth: usize, out: &mut Vec<FileInfo>) {
        if depth > 4 || out.len() >= 100 { return; }
        let Ok(rd) = std::fs::read_dir(cur) else { return; };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') { continue; }
            if p.is_dir() { walk(base, &p, depth + 1, out); continue; }
            let rel = p.strip_prefix(base).ok().map(|x| x.to_string_lossy().replace('\\', "/"));
            if let Some(rel) = rel {
                if RESERVED.contains(&rel.as_str()) { continue; }
                let size = e.metadata().map(|m| m.len() as usize).unwrap_or(0);
                out.push(FileInfo { path: rel, size });
            }
        }
    }
    walk(&dir, &dir, 0, &mut out);
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

pub fn storage_keys(home: &Path, id: &str) -> Result<Vec<String>, String> {
    let p = storage_path(home, id).ok_or_else(|| "非法小程序 ID".to_string())?;
    let map: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(&p).ok()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let mut keys: Vec<String> = map.keys().cloned().collect();
    keys.sort();
    Ok(keys)
}

pub fn storage_clear(home: &Path, id: &str) -> Result<(), String> {
    let dir = app_dir(home, id).ok_or_else(|| "非法小程序 ID".to_string())?;
    if load_manifest(home, id).is_none() { return Err("小程序不存在".into()); }
    let p = dir.join("storage.json");
    if p.exists() { std::fs::remove_file(&p).map_err(|e| format!("清空失败：{e}"))?; }
    Ok(())
}

/// 导出一个小程序包（manifest + 文本文件集合 + 可选 .wasm 二进制 Base64）
pub fn export_bundle(home: &Path, id: &str) -> Result<serde_json::Value, String> {
    let m = load_manifest(home, id).ok_or_else(|| "小程序不存在".to_string())?;
    let mut files = serde_json::Map::new();
    let mut binary_files = serde_json::Map::new();
    for f in list_files(home, id).unwrap_or_default() {
        if f.path.ends_with(".wasm") {
            if f.size <= MAX_WASM {
                if let Ok(bytes) = read_wasm(home, id, &f.path) { binary_files.insert(f.path, serde_json::Value::String(b64_encode(&bytes))); }
            }
            continue;
        }
        if f.size <= MAX_TEXT_FILE {
            if let Ok((bytes, ct)) = read_file(home, id, &f.path) {
                if ct.contains("charset=utf-8") || ct == "application/json; charset=utf-8" {
                    if let Ok(txt) = String::from_utf8(bytes) { files.insert(f.path, serde_json::Value::String(txt)); }
                }
            }
        }
    }
    Ok(serde_json::json!({"format":"fxqe-miniapp-v1","exported_at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0), "manifest": m, "files": files, "binary_files": binary_files}))
}

fn default_html(name: &str) -> String {
    format!(r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><script src="/api/miniapps/sdk.js"></script><style>body{{font-family:-apple-system,"Segoe UI","PingFang SC",sans-serif;margin:0;padding:16px;background:#f5f8fd;color:#1c2330}}h3{{margin:0 0 8px}}button{{border:0;border-radius:10px;padding:8px 14px;background:#2f7df6;color:#fff;cursor:pointer}}pre{{background:#fff;border-radius:10px;padding:10px;overflow:auto;font-size:12px}}</style></head><body><h3>{} · 新小程序</h3><p>用 <code>FXQE.*</code> 接口开始开发。</p><button onclick="test()">测试宿主接口</button><pre id="out">等待调用…</pre><script>async function test(){{const me=await FXQE.getMe();document.getElementById('out').textContent=JSON.stringify(me,null,2)}}</script></body></html>"#, name)
}

struct Builtin { manifest: Manifest, html: &'static str, extra: &'static [(&'static str, &'static str)], wasm: &'static [(&'static str, &'static [u8])] }

fn builtins() -> Vec<Builtin> {
    vec![
        Builtin {
            manifest: Manifest { id: "sos-card".into(), name: "SOS 定位卡片".into(), version: "1.1.0".into(),
                description: "定位、好友/群选择、草稿保存，一键发送带位置的 SOS 播报".into(), author: "FXQE".into(),
                entry: "index.html".into(), permissions: vec!["chat.read".into(), "chat.send".into(), "sos".into(), "storage".into()],
                icon: "🆘".into(), builtin: true, category: "安全".into(), domains: vec![], tab_bar: vec![] },
            html: SAMPLE_SOS_HTML, extra: &[], wasm: &[],
        },
        Builtin {
            manifest: Manifest { id: "quick-send".into(), name: "快捷短语".into(), version: "1.0.0".into(),
                description: "保存常用短语，勾选多个好友/群一键群发（演示 chat.read/chat.send/storage）".into(), author: "FXQE".into(),
                entry: "index.html".into(), permissions: vec!["chat.read".into(), "chat.send".into(), "storage".into()],
                icon: "⚡".into(), builtin: true, category: "聊天".into(), domains: vec![], tab_bar: vec![] },
            html: SAMPLE_QUICK_SEND_HTML, extra: &[], wasm: &[],
        },
        Builtin {
            manifest: Manifest { id: "memo".into(), name: "便签".into(), version: "1.0.0".into(),
                description: "自动保存的轻量便签，演示 storage 独立存储".into(), author: "FXQE".into(),
                entry: "index.html".into(), permissions: vec!["storage".into()],
                icon: "📝".into(), builtin: true, category: "工具".into(), domains: vec![], tab_bar: vec![] },
            html: SAMPLE_MEMO_HTML, extra: &[], wasm: &[],
        },
        Builtin {
            manifest: Manifest { id: "fxqe-demo".into(), name: "功能演示".into(), version: "2.0.0".into(),
                description: "多页面 + 底部标签栏 + 弹窗/操作表/定位/剪贴板/选图/存储（v2 演示）".into(), author: "FXQE".into(),
                entry: "index.html".into(), permissions: vec!["chat.read".into(), "storage".into(), "clipboard".into(), "location".into(), "media".into()],
                icon: "🧭".into(), builtin: true, category: "示例".into(), domains: vec![],
                tab_bar: vec![
                    TabBarItem { page: "index.html".into(), text: "概览".into(), icon: "🏠".into() },
                    TabBarItem { page: "cap.html".into(), text: "能力".into(), icon: "⚡".into() },
                ] },
            html: SAMPLE_DEMO_INDEX_HTML, extra: &[("style.css", SAMPLE_DEMO_CSS), ("cap.html", SAMPLE_DEMO_CAP_HTML)], wasm: &[],
        },
        Builtin {
            manifest: Manifest { id: "fxqe-wasm".into(), name: "高性能 WASM".into(), version: "1.0.0".into(),
                description: "内置 Rust / C / C++ 编译的 WASM 模块，演示 loadWasm 调用（需 W^X 运行确认）".into(), author: "FXQE".into(),
                entry: "index.html".into(), permissions: vec![],
                icon: "⚙️".into(), builtin: true, category: "示例".into(), domains: vec![], tab_bar: vec![] },
            html: SAMPLE_WASM_HTML, extra: &[],
            wasm: &[
                ("rust_core.wasm", include_bytes!("../../assets/miniapps/rust_core.wasm") as &[u8]),
                ("c_core.wasm", include_bytes!("../../assets/miniapps/c_core.wasm") as &[u8]),
                ("cpp_core.wasm", include_bytes!("../../assets/miniapps/cpp_core.wasm") as &[u8]),
            ],
        },
    ]
}

/// 安装/升级内置示例小程序（不覆盖用户自建小程序）
pub fn ensure_builtin(home: &Path) {
    for b in builtins() {
        let need = match load_manifest(home, &b.manifest.id) {
            Some(old) => old.builtin && old.version != b.manifest.version,
            None => true,
        };
        if need {
            let id = b.manifest.id.clone();
            // 注意：先记录 wasm 写入结果，再决定是否需要重装（内置模块过小，重建成本低）
            if register_raw(home, b.manifest, Some(b.html)).is_ok() {
                for (path, content) in b.extra { let _ = write_file_raw(home, &id, path, content); }
                for (path, bytes) in b.wasm { let _ = write_wasm_raw(home, &id, path, bytes); }
            }
        }
    }
}

const SAMPLE_SOS_HTML: &str = r##"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<script src="/api/miniapps/sdk.js"></script>
<style>
*{box-sizing:border-box}body{font-family:-apple-system,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif;margin:0;padding:16px;background:linear-gradient(160deg,#fff4f4,#f5f8ff);color:#1c2330}
.card{background:#fff;border-radius:16px;padding:14px;box-shadow:0 8px 24px rgba(30,60,110,.10);margin-bottom:12px}
h3{margin:0 0 6px;font-size:16px}.sub{font-size:12px;color:#7b8494;margin-bottom:8px}
label{display:block;font-size:12px;color:#7b8494;margin:8px 0 4px}
input,textarea,select{width:100%;padding:9px 10px;border:1px solid #e3e9f2;border-radius:10px;font:inherit;background:#f8fafd}
textarea{height:60px;resize:vertical}
.btn{border:0;border-radius:10px;padding:9px 14px;background:#eef3fb;color:#28415f;font:inherit;cursor:pointer;margin-right:6px;margin-top:8px}
.btn.red{background:linear-gradient(135deg,#ff5959,#e03131);color:#fff;box-shadow:0 6px 16px rgba(224,49,49,.28)}
.btn.blue{background:linear-gradient(135deg,#3a8dff,#2367e8);color:#fff}
.out{white-space:pre-wrap;font-size:12px;color:#43506a;background:#f6f9fe;border-radius:10px;padding:8px;margin-top:8px;min-height:20px}
</style></head><body>
<div class="card">
  <h3>🆘 SOS 定位卡片</h3>
  <div class="sub" id="me">读取本机信息…</div>
  <button class="btn blue" onclick="locate()">📍 浏览器定位</button>
  <button class="btn" onclick="saveDraft()">💾 保存草稿</button>
  <button class="btn" onclick="loadDraft()">📂 读取草稿</button>
</div>
<div class="card">
  <label>纬度</label><input id="lat" placeholder="例如 34.333300">
  <label>经度</label><input id="lon" placeholder="例如 108.709000">
  <label>备注</label><textarea id="note" placeholder="例如：我在三楼楼梯口，需要帮助"></textarea>
  <label>发送对象</label><select id="to"><option value="__all__">全部好友和群</option></select>
  <button class="btn red" onclick="sendSos()">🆘 发送位置播报</button>
  <div class="out" id="out">等待操作…</div>
</div>
<script>
async function boot(){
  try{
    const me=await FXQE.getMe();
    document.getElementById('me').textContent='我是 '+(me.name||'我')+' · '+String(me.peer_id||'').slice(0,8)+'…';
    const fs=await FXQE.getFriends();
    const sel=document.getElementById('to');
    (fs.friends||[]).forEach(f=>{const o=document.createElement('option');o.value=f.peer_id;o.textContent='好友：'+(f.name||f.peer_id.slice(0,8));sel.appendChild(o);});
    const gs=await FXQE.call('groups');
    (gs.groups||[]).forEach(g=>{const o=document.createElement('option');o.value='g:'+g.id;o.textContent='群：'+(g.name||g.id);sel.appendChild(o);});
  }catch(e){document.getElementById('me').textContent='读取失败：'+e.message}
}
function locate(){
  if(!navigator.geolocation){document.getElementById('out').textContent='当前环境不支持浏览器定位，请手动填写坐标';return}
  document.getElementById('out').textContent='正在定位…';
  navigator.geolocation.getCurrentPosition(p=>{
    document.getElementById('lat').value=p.coords.latitude.toFixed(6);
    document.getElementById('lon').value=p.coords.longitude.toFixed(6);
    document.getElementById('out').textContent='定位成功，精度约 ±'+Math.round(p.coords.accuracy||0)+' 米';
  },e=>{document.getElementById('out').textContent='定位失败：'+(e.message||'被拒绝')+'，请手动填写坐标或到系统设置允许定位';},{enableHighAccuracy:false,timeout:9000,maximumAge:60000});
}
async function saveDraft(){
  await FXQE.storageSet('draft',{lat:lat.value,lon:lon.value,note:note.value});
  document.getElementById('out').textContent='草稿已保存到宿主存储';
}
async function loadDraft(){
  const d=await FXQE.storageGet('draft')||{};
  lat.value=d.lat||'';lon.value=d.lon||'';note.value=d.note||'';
  document.getElementById('out').textContent='已读取草稿';
}
async function sendSos(){
  const la=parseFloat(lat.value), lo=parseFloat(lon.value);
  if(!isFinite(la)||!isFinite(lo)){document.getElementById('out').textContent='请先填写或定位获取经纬度';return}
  document.getElementById('out').textContent='正在发送 SOS…';
  try{
    const r=await FXQE.sendSos({lat:la,lon:lo,note:note.value,target:to.value});
    document.getElementById('out').textContent='已发送给 '+(r.ok_count||0)+' 个对象'+(r.failed&&r.failed.length?('，失败 '+r.failed.length+' 个：'+JSON.stringify(r.failed)):'');
  }catch(e){document.getElementById('out').textContent='发送失败：'+e.message}
}
boot();
</script></body></html>"##;

const SAMPLE_QUICK_SEND_HTML: &str = r##"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<script src="/api/miniapps/sdk.js"></script>
<style>
*{box-sizing:border-box}body{font-family:-apple-system,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif;margin:0;padding:16px;background:linear-gradient(160deg,#eef5ff,#f7f4ff);color:#1c2330}
.card{background:#fff;border-radius:16px;padding:14px;box-shadow:0 8px 24px rgba(30,60,110,.10);margin-bottom:12px}
h3{margin:0 0 8px;font-size:16px}.sub{font-size:12px;color:#7b8494;margin-bottom:8px}
input,textarea,select{width:100%;padding:9px 10px;border:1px solid #e3e9f2;border-radius:10px;font:inherit;background:#f8fafd}
.row{display:flex;gap:8px;margin-top:8px}.btn{border:0;border-radius:10px;padding:9px 14px;background:#eef3fb;color:#28415f;font:inherit;cursor:pointer}
.btn.blue{background:linear-gradient(135deg,#3a8dff,#2367e8);color:#fff}.btn.green{background:linear-gradient(135deg,#2ec27e,#16965d);color:#fff}
.phrases{display:flex;flex-direction:column;gap:6px;margin-top:6px}
.phrase{display:flex;gap:8px;align-items:center;background:#f5f8fe;border-radius:10px;padding:8px 10px;font-size:13px}.phrase span{flex:1}
.phrase button{background:#ffe9e9;color:#d33;padding:4px 9px;border-radius:8px}
.targets{display:flex;flex-direction:column;gap:6px;max-height:170px;overflow:auto;margin-top:6px;background:#f8fafd;border-radius:10px;padding:8px}
.targets label{display:flex;align-items:center;gap:8px;font-size:13px;font-weight:400}
.out{white-space:pre-wrap;font-size:12px;color:#43506a;background:#f6f9fe;border-radius:10px;padding:8px;margin-top:8px;min-height:20px}
</style></head><body>
<div class="card">
  <h3>⚡ 快捷短语</h3>
  <div class="sub" id="me">读取本机信息…</div>
  <label style="font-size:12px;color:#7b8494">新增短语</label>
  <textarea id="np" style="height:56px" placeholder="例如：我马上到 / 会议改到下午三点"></textarea>
  <div class="row"><button class="btn blue" onclick="addPhrase()">保存短语</button><button class="btn" onclick="resetPhrases()">恢复默认</button></div>
  <div class="phrases" id="phrases"></div>
</div>
<div class="card">
  <h3>选择发送对象（可多选）</h3>
  <div class="targets" id="targets">加载中…</div>
  <div class="row"><button class="btn green" onclick="sendToSelected()">发送给选中对象</button></div>
  <div class="out" id="out">请选择至少一个对象</div>
</div>
<script>
const KEY='phrases';
const DEFAULT=['我马上到','好的，收到','稍等一下，我看看','会议改到下午三点'];
let phrases=[], targets=[];
async function boot(){
  try{
    const me=await FXQE.getMe();
    document.getElementById('me').textContent='我是 '+(me.name||'我')+' · v'+FXQE.version;
    const saved=await FXQE.storageGet(KEY);
    phrases=Array.isArray(saved)?saved:DEFAULT.slice();
    const fs=await FXQE.getFriends(); const gs=await FXQE.getGroups();
    targets=[...(fs.friends||[]).map(f=>({id:f.peer_id,name:'👤 '+(f.name||f.peer_id.slice(0,8))})),...(gs.groups||[]).map(g=>({id:'g:'+g.id,name:'🏠 '+(g.name||g.id)}))];
    renderPhrases(); renderTargets();
  }catch(e){document.getElementById('me').textContent='读取失败：'+e.message}
}
function renderPhrases(){
  const box=document.getElementById('phrases');
  box.innerHTML=phrases.length?phrases.map((p,i)=>`<div class="phrase"><span>${esc(p)}</span><button onclick="delPhrase(${i})">删除</button></div>`).join(''):'<div class="sub">还没有短语，先在上面新增一条。</div>';
}
function renderTargets(){
  const box=document.getElementById('targets');
  if(!targets.length){box.textContent='还没有好友或群，先回主界面添加。';return}
  box.innerHTML=targets.map(t=>`<label><input type="checkbox" value="${esc(t.id)}" spellcheck="false"> ${esc(t.name)}</label>`).join('');
}
function esc(s){return String(s==null?'':s).replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]))}
async function save(){await FXQE.storageSet(KEY,phrases);}
async function addPhrase(){
  const el=document.getElementById('np'); const t=el.value.trim(); if(!t){out.textContent='词条不能为空';return}
  if(phrases.includes(t)){out.textContent='短语已存在';return}
  phrases.unshift(t); el.value=''; renderPhrases(); await save(); out.textContent='已保存短语：'+t;
}
async function delPhrase(i){phrases.splice(i,1);renderPhrases();await save();out.textContent='已删除'}
async function resetPhrases(){phrases=DEFAULT.slice();renderPhrases();await save();out.textContent='已恢复默认短语'}
async function sendToSelected(){
  const sel=[...document.querySelectorAll('#targets input:checked')].map(x=>x.value);
  if(!sel.length){out.textContent='请先勾选发送对象';return}
  if(!phrases.length){out.textContent='没有可发送的短语';return}
  const text=phrases[0]; if(!confirm('确定把「'+text+'」发送给 '+sel.length+' 个对象？')) return;
  out.textContent='发送中…'; let ok=0,fail=0;
  for(const to of sel){
    try{ await FXQE.sendMessage(to,text); ok++; }catch(e){ fail++; }
  }
  out.textContent='发送完成：成功 '+ok+' 个，失败 '+fail+' 个（默认发送第一条短语）';
}
boot();
</script></body></html>"##;

const SAMPLE_MEMO_HTML: &str = r##"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<script src="/api/miniapps/sdk.js"></script>
<style>
*{box-sizing:border-box}body{font-family:-apple-system,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif;margin:0;padding:16px;background:linear-gradient(160deg,#fffbea,#eef7ff);color:#1c2330}
.card{background:#fff;border-radius:16px;padding:14px;box-shadow:0 8px 24px rgba(30,60,110,.10)}
h3{margin:0 0 8px;font-size:16px}.sub{font-size:12px;color:#7b8494;margin-bottom:8px}
textarea{width:100%;min-height:240px;padding:12px;border:1px solid #e3e9f2;border-radius:12px;font:inherit;line-height:1.6;background:#fffdf5;resize:vertical}
.row{display:flex;justify-content:space-between;align-items:center;margin-top:8px;font-size:12px;color:#7b8494}
.btn{border:0;border-radius:10px;padding:8px 14px;background:#eef3fb;color:#28415f;font:inherit;cursor:pointer}
</style></head><body>
<div class="card">
  <h3>📝 便签</h3>
  <div class="sub">内容自动保存到本小程序的宿主存储，不上传。</div>
  <textarea id="txt" placeholder="在这里随手记点什么…"></textarea>
  <div class="row"><span id="stat">已保存</span><button class="btn" onclick="clearNote()">清空</button></div>
</div>
<script>
let timer=null;
async function load(){
  try{ const d=await FXQE.storageGet('note'); document.getElementById('txt').value=typeof d==='string'?d:(d&&d.text)||''; document.getElementById('stat').textContent='已加载'; }catch(e){ document.getElementById('stat').textContent='加载失败：'+e.message; }
}
function onInput(){
  document.getElementById('stat').textContent='输入中…';
  clearTimeout(timer); timer=setTimeout(save,500);
}
async function save(){
  try{ await FXQE.storageSet('note',document.getElementById('txt').value); document.getElementById('stat').textContent='已保存 · '+new Date().toLocaleTimeString(); }
  catch(e){ document.getElementById('stat').textContent='保存失败：'+e.message; }
}
async function clearNote(){
  if(!confirm('清空便签？')) return;
  document.getElementById('txt').value=''; await save();
}
document.getElementById('txt').addEventListener('input',onInput);
load();
</script></body></html>"##;

const SAMPLE_DEMO_CSS: &str = r##"*{box-sizing:border-box}body{font-family:-apple-system,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif;margin:0;padding:14px;background:linear-gradient(160deg,#eef5ff,#f8f4ff);color:#1c2330}
.hero{background:linear-gradient(135deg,#3a8dff,#6b5cff);color:#fff;border-radius:16px;padding:14px;margin-bottom:10px;box-shadow:0 10px 26px rgba(60,100,240,.25)}
.hero h2{margin:0 0 4px;font-size:17px}.hero .sub{font-size:12px;opacity:.86}
.card{background:#fff;border-radius:15px;padding:12px;box-shadow:0 8px 22px rgba(30,60,110,.09);margin-bottom:10px}
h3{margin:0 0 8px;font-size:14px}
button{border:0;border-radius:10px;padding:8px 12px;margin:0 6px 6px 0;background:#eef3fb;color:#28415f;font:inherit;font-size:13px;cursor:pointer}
button.blue{background:linear-gradient(135deg,#3a8dff,#2367e8);color:#fff}
button.green{background:linear-gradient(135deg,#2ec27e,#16965d);color:#fff}
button.red{background:linear-gradient(135deg,#ff6262,#e03131);color:#fff}
pre{white-space:pre-wrap;word-break:break-all;background:#f5f8fe;border-radius:10px;padding:9px;font-size:12px;margin:6px 0 0;max-height:180px;overflow:auto}
"##;

const SAMPLE_DEMO_INDEX_HTML: &str = r##"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="style.css"><script src="/api/miniapps/sdk.js"></script></head><body>
<div class="hero"><h2>🧭 功能演示</h2><div class="sub" id="host">读取宿主信息…</div></div>
<div class="card"><h3>系统信息 getHost / getSystemInfo</h3><pre id="sys">加载中…</pre></div>
<div class="card"><h3>界面交互（v2）</h3>
  <button class="blue" onclick="demoToast()">showToast</button>
  <button class="blue" onclick="demoModal()">showModal</button>
  <button class="blue" onclick="demoSheet()">showActionSheet</button>
  <button class="green" onclick="demoLoading()">showLoading 1.2s</button>
  <button onclick="demoTitle()">setNavigationBarTitle</button>
  <button class="green" onclick="goCap()">navigateTo 能力页</button>
  <pre id="out">点按钮试一下，结果会显示在这里。</pre>
</div>
<div class="card"><h3>兼容写法</h3>
  <button onclick="wxToast()">wx.showToast 别名</button>
  <div class="sub" style="font-size:12px;color:#7b8494">FXQE 与 wx / fx 指向同一套接口，新 API 同时支持 Promise 和 success/fail/complete 回调。</div>
</div>
<script>
function say(x){out.textContent=typeof x==='string'?x:JSON.stringify(x,null,2)}
async function boot(){
  try{
    const info=await FXQE.getHost();
    host.textContent='宿主 FXQE '+info.version+' · API '+info.api_version+' · '+info.platform+' · 主题 '+info.theme;
    const sys=await FXQE.getSystemInfo();
    sys.textContent=JSON.stringify(sys,null,2);
  }catch(e){sys.textContent='读取失败：'+e.message}
}
function demoToast(){FXQE.showToast({title:'你好，小程序 v2',icon:'success',success:()=>say('showToast 完成')})}
function demoModal(){FXQE.showModal({title:'确认操作',content:'这是 v2 自定义弹窗，点确定会返回 confirm:true。',confirmText:'好的',cancelText:'再想想',success:r=>say(r),fail:e=>say(e)})}
function demoSheet(){FXQE.showActionSheet({itemList:['选项 A','选项 B','选项 C'],success:r=>say(r),fail:e=>say(e)})}
function demoLoading(){FXQE.showLoading({title:'处理中…'});say('showLoading 已显示');setTimeout(()=>{FXQE.hideLoading();say('hideLoading 已关闭')},1200)}
function demoTitle(){FXQE.setNavigationBarTitle({title:'概览 · 示例',success:()=>say('标题已更新（工具栏显示）')})}
function goCap(){FXQE.navigateTo({url:'cap.html',fail:e=>say(e)})}
function wxToast(){ if(window.wx){ window.wx.showToast({title:'wx 别名调用成功',icon:'success'}); } else say('wx 未定义'); }
FXQE.on('theme',d=>say('收到主题切换事件：'+d.theme));
FXQE.on('resize',d=>say('窗口尺寸变化：'+JSON.stringify(d)));
boot();
</script></body></html>"##;

const SAMPLE_DEMO_CAP_HTML: &str = r##"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="style.css"><script src="/api/miniapps/sdk.js"></script></head><body>
<div class="hero"><h2>⚡ 能力演示</h2><div class="sub">定位 / 剪贴板 / 选图 / 存储 / 页面返回</div></div>
<div class="card"><h3>位置</h3>
  <button class="blue" onclick="loc()">getLocation</button>
  <button class="green" onclick="openLoc()">openLocation</button>
</div>
<div class="card"><h3>剪贴板</h3>
  <button onclick="copy()">setClipboardData</button>
  <button onclick="paste()">getClipboardData</button>
</div>
<div class="card"><h3>图片与预览</h3>
  <button class="blue" onclick="pick()">chooseImage</button>
  <button onclick="preview()">previewImage</button>
</div>
<div class="card"><h3>存储与导航</h3>
  <button onclick="stSet()">storageSet</button>
  <button onclick="stKeys()">storageKeys</button>
  <button onclick="stClear()">storageClear</button>
  <button class="red" onclick="back()">navigateBack</button>
  <pre id="out">等待操作…</pre>
</div>
<script>
let lastLoc=null, lastImgs=[];
function say(x){out.textContent=typeof x==='string'?x:JSON.stringify(x,null,2)}
function loc(){FXQE.getLocation({success:r=>{lastLoc=r;say(r)},fail:e=>say(e)})}
function openLoc(){ if(!lastLoc){say('请先 getLocation');return} FXQE.openLocation({latitude:lastLoc.latitude,longitude:lastLoc.longitude,name:'我的位置',success:r=>say(r),fail:e=>say(e)})}
function copy(){ navigator.clipboard && FXQE.setClipboardData({data:'来自小程序 v2 的剪贴板内容 '+new Date().toLocaleTimeString(),success:()=>say('已写入剪贴板'),fail:e=>say(e)})}
function paste(){FXQE.getClipboardData({success:r=>say('剪贴板：'+(r.data||'')),fail:e=>say(e)})}
function pick(){FXQE.chooseImage({count:2,success:r=>{lastImgs=r.tempFilePaths||[];say('已选 '+lastImgs.length+' 张图片')},fail:e=>say(e)})}
function preview(){ if(!lastImgs.length){say('请先 chooseImage');return} FXQE.previewImage({urls:lastImgs,current:lastImgs[0]})}
function stSet(){FXQE.storageSet('demo-'+Date.now(),{hello:'v2'}, {success:()=>say('已写入存储'),fail:e=>say(e)})}
function stKeys(){FXQE.storageKeys({success:k=>say({keys:k}),fail:e=>say(e)})}
function stClear(){FXQE.storageClear({success:()=>say('存储已清空'),fail:e=>say(e)})}
function back(){FXQE.navigateBack({fail:e=>say(e)})}
FXQE.on('theme',d=>say('主题切换：'+d.theme));
</script></body></html>"##;

const SAMPLE_WASM_HTML: &str = r##"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<script src="/api/miniapps/sdk.js"></script>
<style>
*{box-sizing:border-box}body{font-family:-apple-system,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif;margin:0;padding:16px;background:linear-gradient(160deg,#0f1b33,#16294d 55%,#0d2036);color:#eaf1ff;min-height:100vh}
.hero{background:rgba(255,255,255,.07);border:1px solid rgba(255,255,255,.12);border-radius:18px;padding:14px 16px;margin-bottom:14px;backdrop-filter:blur(8px)}
.hero h2{margin:0 0 4px;font-size:18px}.hero p{margin:0;font-size:12px;color:#9fb2d4;line-height:1.6}
.badge{display:inline-block;font-size:11px;padding:2px 8px;border-radius:999px;background:rgba(255,190,70,.18);color:#ffcd73;margin-left:6px}
.card{background:rgba(255,255,255,.08);border:1px solid rgba(255,255,255,.12);border-radius:16px;padding:14px;margin-bottom:12px}
.card h3{margin:0 0 4px;font-size:15px;display:flex;align-items:center;gap:6px}.sub{font-size:12px;color:#9fb2d4;margin-bottom:10px}
.row{display:flex;gap:8px;flex-wrap:wrap}
button{border:0;border-radius:10px;padding:9px 13px;font:inherit;font-size:13px;cursor:pointer;color:#fff;background:linear-gradient(135deg,#3a8dff,#2367e8);box-shadow:0 6px 16px rgba(35,103,232,.28)}
button.alt{background:linear-gradient(135deg,#ff8a3d,#f05a28)}button.ghost{background:rgba(255,255,255,.12)}
button:disabled{opacity:.55;cursor:wait}
.out{margin-top:10px;background:rgba(4,10,22,.55);border-radius:10px;padding:9px 11px;font-size:12px;font-family:ui-monospace,Consolas,monospace;color:#a8f0c6;white-space:pre-wrap;min-height:18px}
.caution{margin-top:8px;font-size:11px;color:#ffcd73;line-height:1.6}
</style></head><body>
<div class="hero"><h2>⚙️ 高性能 WASM 小程序<span class="badge">Rust · C · C++</span></h2>
<p>模块由宿主读取后交给沙箱内的 WebAssembly 引擎执行，不能访问文件系统或网络；首次运行前宿主会弹出「谨慎运行」确认。</p></div>
<div class="card"><h3>🦀 Rust Core</h3><div class="sub">rust_core.wasm · fib / sum_squares / reverse_bits</div>
<div class="row"><button onclick="runRust()">运行 Rust 模块</button></div><div class="out" id="rust">等待运行…</div></div>
<div class="card"><h3>⚡ C++ Core</h3><div class="sub">cpp_core.wasm · fib_iter / collatz_steps / sum_primes</div>
<div class="row"><button class="alt" onclick="runCpp()">运行 C++ 模块</button></div><div class="out" id="cpp">等待运行…</div></div>
<div class="card"><h3>🔧 C Core</h3><div class="sub">c_core.wasm · gcd / sum_to / is_prime</div>
<div class="row"><button class="ghost" onclick="runC()">运行 C 模块</button></div><div class="out" id="c">等待运行…</div></div>
<div class="caution">⚠️ 运行第三方 .wasm 前请确认来源可信。WASM 在沙箱内执行，但仍可能消耗较多 CPU/内存；卡顿时可直接关闭小程序。</div>
<script>
async function load(name,id){
  const el=document.getElementById(id); el.textContent='正在向宿主请求 '+name+' 并实例化…';
  return await FXQE.loadWasm(name);
}
async function runRust(){const el=document.getElementById('rust');try{const w=await load('rust_core.wasm','rust'), e=w.exports;el.textContent='size = '+w.size+' bytes\nfib(30) = '+e.fib(30)+'\nsum_squares(20000) = '+e.sum_squares(20000).toString()+'\nreverse_bits(1) = '+(e.reverse_bits(1)>>>0);}catch(err){el.textContent='失败：'+(err&&err.message||err)}}
async function runCpp(){const el=document.getElementById('cpp');try{const w=await load('cpp_core.wasm','cpp'), e=w.exports;el.textContent='size = '+w.size+' bytes\nfib_iter(30) = '+e.fib_iter(30)+'\ncollatz_steps(27) = '+e.collatz_steps(27)+'\nsum_primes(20000) = '+e.sum_primes(20000).toString();}catch(err){el.textContent='失败：'+(err&&err.message||err)}}
async function runC(){const el=document.getElementById('c');try{const w=await load('c_core.wasm','c'), e=w.exports;el.textContent='size = '+w.size+' bytes\ngcd(1071, 462) = '+e.gcd(1071,462)+'\nsum_to(1000000) = '+e.sum_to(1000000).toString()+'\nis_prime(104729) = '+e.is_prime(104729)+'\nis_prime(104730) = '+e.is_prime(104730);}catch(err){el.textContent='失败：'+(err&&err.message||err)}}
</script></body></html>"##;

pub const SDK_JS: &str = r#"(function(){
  var seq=1, pending={}, listeners={}, sysInfo=null, curPages=[], curRoute='';
  function emit(event, data){
    var ls=listeners[event]||[];
    for(var i=0;i<ls.length;i++){ try{ ls[i](data); }catch(e){ report('error','事件处理出错：'+(e&&e.message||e)); } }
  }
  window.addEventListener('message', function(ev){
    var d=ev.data; if(!d) return;
    if(d.source==='fxqe-host-event'){ emit(d.event||'message', d.data); return; }
    if(d.source!=='fxqe-host'||!d.id) return;
    var p=pending[d.id]; if(!p) return; delete pending[d.id];
    if(d.ok) p.resolve(d.data); else p.reject(new Error(d.error||'调用失败'));
  });
  function report(kind, msg){
    try{ window.parent.postMessage({source:'fxqe-miniapp-log',kind:kind,text:String(msg||'').slice(0,500)}, '*'); }catch(e){}
  }
  window.addEventListener('error', function(ev){ report('error', (ev.message||'脚本错误')+' @'+(ev.lineno||0)+':'+(ev.colno||0)); });
  window.addEventListener('unhandledrejection', function(ev){ report('error', '未处理的 Promise 拒绝：'+(ev.reason&&ev.reason.message||ev.reason||'')); });
  function call(method, params){
    return new Promise(function(resolve,reject){
      var id=seq++; pending[id]={resolve:resolve,reject:reject};
      window.parent.postMessage({source:'fxqe-miniapp',id:id,method:method,params:params||{}}, '*');
      setTimeout(function(){ if(pending[id]){ delete pending[id]; reject(new Error('宿主响应超时：'+method)); } }, 20000);
    });
  }
  function withCb(p, opts){
    if(opts && typeof opts==='object'){
      p.then(function(r){
        try{ if(typeof opts.success==='function') opts.success(r); }catch(e){ report('error','success 回调出错：'+(e&&e.message||e)); }
        try{ if(typeof opts.complete==='function') opts.complete(r); }catch(e){}
      });
      p.catch(function(e){
        var err={errMsg:String(e&&e.message||e)};
        try{ if(typeof opts.fail==='function') opts.fail(err); }catch(_){}
        try{ if(typeof opts.complete==='function') opts.complete(err); }catch(_){}
      });
    }
    return p;
  }
  function api(method, params, opts){ return withCb(call(method, params||{}), opts); }
  function nav(mode, opts){
    opts=(typeof opts==='string')?{url:opts}:(opts||{});
    var p=call('navigate',{mode:mode,url:String(opts.url||''),delta:Number(opts.delta)||1}).then(function(r){
      if(r){ if(Array.isArray(r.pages)) curPages=r.pages.slice(); if(r.page) curRoute=r.page; }
      return r;
    });
    return withCb(p, opts);
  }
  var FXQE={
    version:'2.1.0',
    call:call,
    // ---- 宿主与基础信息 ----
    getHost:function(opts){ return api('host_info',{},opts); },
    getMe:function(opts){ return api('me',{},opts); },
    getSystemInfo:function(opts){ var p=call('system_info',{}).then(function(r){ sysInfo=r; return r; }); return withCb(p, opts); },
    getSystemInfoSync:function(){ return sysInfo || {platform:'unknown', windowWidth:0, windowHeight:0, pixelRatio:1, SDKVersion:'2.1.0'}; },
    getTheme:function(opts){ return api('theme',{},opts); },
    // ---- 聊天 / 社交 ----
    getFriends:function(opts){ return api('friends',{},opts); },
    getGroups:function(opts){ return api('groups',{},opts); },
    sendMessage:function(to,text,opts){ return api('send_message',{to:to,text:text},opts); },
    sendSos:function(params,opts){ return api('sos',params||{},opts); },
    // ---- 存储（异步，兼容 Promise 与回调） ----
    storageGet:function(key,opts){ return api('storage_get',{key:key},opts); },
    storageSet:function(key,value,opts){ return api('storage_set',{key:key,value:value},opts); },
    storageKeys:function(opts){ return api('storage_keys',{},opts); },
    storageRemove:function(key,opts){ return api('storage_set',{key:key,value:null},opts); },
    storageClear:function(opts){ return api('storage_clear',{},opts); },
    setStorage:function(opts){ opts=opts||{}; return api('storage_set',{key:opts.key,value:opts.data},opts).then(function(){return {errMsg:'setStorage:ok'};}); },
    getStorage:function(opts){ opts=opts||{}; return api('storage_get',{key:opts.key},opts).then(function(v){return {data:v};}); },
    getStorageInfo:function(opts){ return api('storage_keys',{},opts).then(function(keys){return {keys:keys||[]};}); },
    removeStorage:function(opts){ opts=opts||{}; return api('storage_set',{key:opts.key,value:null},opts).then(function(){return {errMsg:'removeStorage:ok'};}); },
    clearStorage:function(opts){ return api('storage_clear',{},opts).then(function(){return {errMsg:'clearStorage:ok'};}); },
    // ---- 界面交互 ----
    showToast:function(opts){ if(typeof opts==='string') opts={title:opts}; opts=opts||{}; return api('ui_toast',{title:String(opts.title||''),icon:String(opts.icon||'none'),duration:Number(opts.duration)||1800},opts); },
    hideToast:function(opts){ return api('ui_toast_hide',{},opts); },
    showModal:function(opts){ opts=opts||{}; return api('modal',{title:String(opts.title||'提示'),content:String(opts.content||''),showCancel:opts.showCancel!==false,confirmText:String(opts.confirmText||'确定'),cancelText:String(opts.cancelText||'取消')},opts); },
    showActionSheet:function(opts){ opts=opts||{}; return api('action_sheet',{itemList:Array.isArray(opts.itemList)?opts.itemList:[]},opts); },
    showLoading:function(opts){ opts=opts||{}; return api('loading',{show:true,title:String(opts.title||'加载中…')},opts).then(function(){return {errMsg:'showLoading:ok'};}); },
    hideLoading:function(opts){ return api('loading',{show:false},opts).then(function(){return {errMsg:'hideLoading:ok'};}); },
    setNavigationBarTitle:function(opts){ if(typeof opts==='string') opts={title:opts}; opts=opts||{}; return api('nav_title',{title:String(opts.title||'')},opts); },
    previewImage:function(opts){ opts=opts||{}; return api('ui_preview',{urls:Array.isArray(opts.urls)?opts.urls:[],current:String(opts.current||'')},opts); },
    // ---- 页面路由 ----
    navigateTo:function(opts){ return nav('navigateTo',opts); },
    redirectTo:function(opts){ return nav('redirectTo',opts); },
    navigateBack:function(opts){ return nav('navigateBack',opts||{}); },
    reLaunch:function(opts){ return nav('reLaunch',opts); },
    switchTab:function(opts){ return nav('switchTab',opts); },
    getCurrentPages:function(){ return curPages.slice(); },
    getRoute:function(){ return curRoute; },
    // ---- 位置 ----
    getLocation:function(opts){ opts=opts||{}; return api('get_location',{type:String(opts.type||'wgs84')},opts); },
    openLocation:function(opts){ opts=opts||{}; return api('open_location',{latitude:Number(opts.latitude),longitude:Number(opts.longitude),name:String(opts.name||''),address:String(opts.address||'')},opts); },
    // ---- 剪贴板 ----
    setClipboardData:function(opts){ opts=opts||{}; return api('clipboard_set',{data:String(opts.data==null?'':opts.data)},opts); },
    getClipboardData:function(opts){ return api('clipboard_get',{},opts); },
    // ---- 媒体 ----
    chooseImage:function(opts){ opts=opts||{}; return api('choose_image',{count:Number(opts.count)||1},opts); },
    chooseFile:function(opts){ opts=opts||{}; return api('choose_file',{count:Number(opts.count)||1},opts); },
    // ---- 网络请求（需 network 权限 + manifest.domains 白名单） ----
    request:function(opts){
      opts=opts||{};
      var p=call('request',{url:String(opts.url||''),method:String(opts.method||'GET').toUpperCase(),data:opts.data,header:opts.header||{},dataType:opts.dataType||'json',timeout:Number(opts.timeout)||15000});
      return withCb(p, opts);
    },
    // ---- 高性能 WASM（Rust/C/C++ 编译产物，经宿主桥读取，首次运行前需用户确认） ----
    loadWasm:function(path,opts){
      var p=call('wasm_file',{path:String(path||'')}).then(function(r){
        var bin=atob(r.data||''), len=bin.length, bytes=new Uint8Array(len);
        for(var i=0;i<len;i++) bytes[i]=bin.charCodeAt(i);
        if(bytes.length<8 || bytes[0]!==0 || bytes[1]!==97 || bytes[2]!==115 || bytes[3]!==109) throw new Error('不是合法的 WASM 模块');
        var instantiate = (window.WebAssembly && WebAssembly.instantiate) ? WebAssembly.instantiate(bytes.buffer, {}) : Promise.reject(new Error('当前环境不支持 WebAssembly'));
        return instantiate.then(function(res){ return {size:len, exports:res.instance.exports}; });
      }).then(function(r){ return {size:r.size, exports:r.exports, path:String(path||'')}; });
      return withCb(p, opts);
    },
    // ---- 工具 ----
    toast:function(text,opts){ return api('toast',{text:String(text==null?'':text)},opts); },
    on:function(event,fn){ if(typeof fn!=='function') return function(){}; (listeners[event]=listeners[event]||[]).push(fn); return function(){ FXQE.off(event,fn); }; },
    off:function(event,fn){ listeners[event]=(listeners[event]||[]).filter(function(x){return x!==fn}); },
    log:function(){ var a=Array.prototype.slice.call(arguments).map(function(x){return typeof x==='string'?x:(function(){try{return JSON.stringify(x)}catch(e){return String(x)}})()}).join(' '); report('log',a); }
  };
  window.FXQE=FXQE;
  try{ window.wx=FXQE; window.fx=FXQE; }catch(e){}
  if(window.parent!==window){
    call('system_info',{}).then(function(r){ sysInfo=r; }).catch(function(){});
    call('route_info',{}).then(function(r){ if(r){ curPages=r.pages||[]; curRoute=r.page||''; } }).catch(function(){});
  }
})();"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manifest_register_and_static_file_safety() {
        let home = std::env::temp_dir().join(format!("fxqe-miniapp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let m = Manifest { id: "demo".into(), name: "演示".into(), permissions: vec!["chat.read".into(), "chat.read".into()], ..Default::default() };
        let saved = register(&home, m, Some("<h1>hi</h1>")).unwrap();
        assert_eq!(saved.permissions, vec!["chat.read"]);
        let (b, ct) = read_file(&home, "demo", "").unwrap();
        assert_eq!(b, b"<h1>hi</h1>");
        assert!(ct.starts_with("text/html"));
        assert!(read_file(&home, "demo", "../manifest.json").is_err());
        assert!(valid_id("../x") == false);
        storage_set(&home, "demo", "k", serde_json::json!({"a":1})).unwrap();
        assert_eq!(storage_get(&home, "demo", "k").unwrap(), Some(serde_json::json!({"a":1})));
        ensure_builtin(&home);
        let ids: Vec<String> = list(&home).into_iter().map(|x| x.id).collect();
        assert!(ids.contains(&"sos-card".to_string()));
        assert!(SDK_JS.contains("sendSos"));
        assert!(SDK_JS.contains("storageKeys"));
        assert!(SDK_JS.contains("getGroups"));
        assert!(SDK_JS.contains("loadWasm"));
        // 高性能 WASM：内置 Rust/C/C++ 模块、Base64 编解码、用户上传与导出导入
        assert_eq!(b64_encode(b"hello\x00\xff"), "aGVsbG8A/w==");
        assert_eq!(b64_decode("aGVsbG8A/w==").unwrap(), b"hello\x00\xff");
        assert!(b64_decode("abc").is_err());
        assert!(ids.contains(&"fxqe-wasm".to_string()));
        let rw = read_wasm(&home, "fxqe-wasm", "rust_core.wasm").unwrap();
        assert!(has_wasm_magic(&rw) && rw.len() > 8);
        assert!(read_wasm(&home, "fxqe-wasm", "c_core.wasm").is_ok());
        assert!(read_wasm(&home, "fxqe-wasm", "cpp_core.wasm").is_ok());
        let bundle = export_bundle(&home, "fxqe-wasm").unwrap();
        let bf = bundle.get("binary_files").and_then(|x| x.as_object()).unwrap();
        assert!(bf.contains_key("rust_core.wasm") && bf.contains_key("c_core.wasm") && bf.contains_key("cpp_core.wasm"));
        // 内置小程序受保护：不能上传/修改 .wasm
        assert!(write_wasm_b64(&home, "fxqe-wasm", "x.wasm", &b64_encode(&rw)).is_err());
        // 用户自建：合法 WASM 可上传，非法魔数/扩展名/路径被拒
        write_wasm_b64(&home, "demo", "mods/calc.wasm", &b64_encode(&rw)).unwrap();
        let (b, ct) = read_file(&home, "demo", "mods/calc.wasm").unwrap();
        assert_eq!(ct, "application/wasm"); assert_eq!(b, rw);
        assert!(read_wasm(&home, "demo", "mods/calc.js").is_err());
        assert!(write_wasm_b64(&home, "demo", "bad.wasm", &b64_encode(b"not-wasm")).is_err());
        assert!(write_wasm_b64(&home, "demo", "x.txt", &b64_encode(&rw)).is_err());
        assert!(write_file(&home, "demo", "fake.wasm", "abc").is_err());
        let b2 = export_bundle(&home, "demo").unwrap();
        assert!(b2["binary_files"].get("mods/calc.wasm").is_some());
        // 多文件 + 存储键管理 + 内置示例保护
        write_file(&home, "demo", "style.css", "body{color:red}").unwrap();
        write_file(&home, "demo", "js/app.js", "console.log(1)").unwrap();
        assert!(write_file(&home, "demo", "../x.js", "x").is_err());
        assert!(write_file(&home, "demo", "manifest.json", "x").is_err());
        assert!(list_files(&home, "demo").unwrap().iter().any(|f| f.path == "js/app.js"));
        delete_file(&home, "demo", "style.css").unwrap();
        assert!(!list_files(&home, "demo").unwrap().iter().any(|f| f.path == "style.css"));
        storage_set(&home, "demo", "k2", serde_json::json!(2)).unwrap();
        assert_eq!(storage_keys(&home, "demo").unwrap(), vec!["k".to_string(), "k2".to_string()]);
        storage_clear(&home, "demo").unwrap();
        assert!(storage_keys(&home, "demo").unwrap().is_empty());
        assert!(register(&home, Manifest { id: "sos-card".into(), name: "x".into(), ..Default::default() }, None).is_err());
        assert!(write_file(&home, "sos-card", "index.html", "hack").is_err());
        let ids2: Vec<String> = list(&home).into_iter().map(|x| x.id).collect();
        assert!(ids2.contains(&"quick-send".to_string()) && ids2.contains(&"memo".to_string()));
        let ids3: Vec<String> = list(&home).into_iter().map(|x| x.id).collect();
        assert!(ids3.contains(&"fxqe-demo".to_string()));
        let dm = load_manifest(&home, "fxqe-demo").unwrap();
        assert_eq!(dm.tab_bar.len(), 2);
        assert!(list_files(&home, "fxqe-demo").unwrap().iter().any(|f| f.path == "cap.html"));
        assert_eq!(clean_domains(&["https://api.example.com/v1".into(), "*.foo.org".into(), "bad".into()]), vec!["api.example.com".to_string(), "*.foo.org".to_string()]);
        let bundle = export_bundle(&home, "demo").unwrap();
        assert_eq!(bundle["files"]["js/app.js"], "console.log(1)");
        let _ = std::fs::remove_dir_all(&home);
    }
}
