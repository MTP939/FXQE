//! Matrix 联邦互联（实验性轻量客户端）
//!
//! 不自己运行 homeserver，而是用用户已有的 Matrix 账号（homeserver + access token）
//! 通过 Matrix Client-Server API 加入房间、收发消息；由于 Matrix 房间由 homeserver 联邦同步，
//! 因此可以和其它 homeserver 上的用户互通。只实现最常用的 whoami / join / sync / send，
//! 不实现端到端加密房间（m.room.encrypted 只提示不支持）。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Cfg {
    #[serde(default)] pub homeserver: String,
    #[serde(default)] pub token: String,
    #[serde(default)] pub user_id: String,
    #[serde(default)] pub room_id: String,
    #[serde(default)] pub since: String,
}

fn cfg_path(home: &Path) -> PathBuf { home.join("matrix.json") }
fn hist_path(home: &Path) -> PathBuf { home.join("matrix_timeline.json") }

pub fn load_cfg(home: &Path) -> Cfg {
    std::fs::read_to_string(cfg_path(home)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save_cfg(home: &Path, cfg: &Cfg) -> Result<(), String> {
    std::fs::create_dir_all(home).map_err(|e| e.to_string())?;
    std::fs::write(cfg_path(home), serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?).map_err(|e| format!("保存 Matrix 配置失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(cfg_path(home), std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// 本机保存的 Matrix 最近时间线（应用重启后仍能看到历史，不依赖内存）
pub fn history(home: &Path) -> Vec<Value> {
    let mut items: Vec<Value> = std::fs::read_to_string(hist_path(home)).ok()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let room = load_cfg(home).room_id;
    if !room.is_empty() {
        items.retain(|x| x.get("room_id").and_then(|v| v.as_str()) == Some(room.as_str()));
    }
    items
}

fn merge_history(home: &Path, incoming: &[Value]) {
    if incoming.is_empty() { return; }
    let mut items = history(home);
    let mut seen: std::collections::HashSet<String> = items.iter().map(event_key).collect();
    for it in incoming {
        if seen.insert(event_key(it)) { items.push(it.clone()); }
    }
    items.sort_by(|a, b| a["ts"].as_i64().unwrap_or(0).cmp(&b["ts"].as_i64().unwrap_or(0)));
    if items.len() > 120 { items = items.split_off(items.len() - 120); }
    if let Ok(s) = serde_json::to_string_pretty(&items) {
        let _ = std::fs::create_dir_all(home);
        let _ = std::fs::write(hist_path(home), s);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(hist_path(home), std::fs::Permissions::from_mode(0o600));
        }
    }
}

fn event_key(v: &Value) -> String {
    let eid = v.get("event_id").and_then(|x| x.as_str()).unwrap_or("");
    if !eid.is_empty() { return eid.to_string(); }
    format!("{}|{}|{}", v.get("ts").and_then(|x| x.as_i64()).unwrap_or(0),
        v.get("sender").and_then(|x| x.as_str()).unwrap_or(""),
        v.get("body").and_then(|x| x.as_str()).unwrap_or(""))
}

fn clear_history(home: &Path) { let _ = std::fs::remove_file(hist_path(home)); }

/// 清除本机保存的 Matrix 配置与时间线（不请求服务器 logout，不影响远端账号）
pub fn clear(home: &Path) -> Result<(), String> {
    for p in [cfg_path(home), hist_path(home)] {
        if p.exists() { std::fs::remove_file(p).map_err(|e| format!("清除 Matrix 配置失败：{e}"))?; }
    }
    Ok(())
}

pub fn set_config(home: &Path, homeserver: &str, token: &str, user_id: &str, room_id: &str) -> Result<Cfg, String> {
    let mut cfg = load_cfg(home);
    let hs = homeserver.trim().trim_end_matches('/').to_string();
    if !hs.is_empty() && !(hs.starts_with("https://") || hs.starts_with("http://")) {
        return Err("Homeserver 需以 https:// 或 http:// 开头，例如 https://matrix.org".into());
    }
    if token.trim().is_empty() && !hs.is_empty() { return Err("请填写 Matrix access token".into()); }
    let old_room = cfg.room_id.clone();
    let old_hs = cfg.homeserver.clone();
    cfg.homeserver = hs; cfg.token = token.trim().to_string(); cfg.user_id = user_id.trim().to_string(); cfg.room_id = room_id.trim().to_string();
    if cfg.homeserver != old_hs || cfg.room_id != old_room { cfg.since.clear(); clear_history(home); }
    save_cfg(home, &cfg)?;
    Ok(cfg)
}

pub fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { out.push(b as char); }
        else { out.push_str(&format!("%{:02X}", b)); }
    }
    out
}

pub struct HttpResp { pub status: u16, pub body: Vec<u8> }
impl HttpResp {
    pub fn json(&self) -> Result<Value, String> {
        serde_json::from_slice(&self.body).map_err(|_| format!("Matrix 返回非 JSON（HTTP {}）：{}", self.status, String::from_utf8_lossy(&self.body).chars().take(160).collect::<String>()))
    }
}

fn parse_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let (https, rest) = if let Some(x) = url.strip_prefix("https://") { (true, x) }
        else if let Some(x) = url.strip_prefix("http://") { (false, x) }
        else { return Err("只支持 http/https 地址".into()); };
    let (hostport, path) = match rest.find('/') { Some(i) => (&rest[..i], rest[i..].to_string()), None => (rest, "/".to_string()) };
    if hostport.is_empty() { return Err("地址缺少主机名".into()); }
    let (host, port) = if hostport.starts_with('[') {
        // IPv6 [::1]:port
        let end = hostport.find(']').ok_or("IPv6 地址格式错误")?;
        let host = hostport[..=end].to_string();
        let port = if let Some(p) = hostport[end+1..].strip_prefix(':') { p.parse().map_err(|_| "端口错误")? } else if https { 443 } else { 80 };
        (host, port)
    } else if let Some((h, p)) = hostport.rsplit_once(':') {
        (h.to_string(), p.parse().map_err(|_| "端口错误")?)
    } else { (hostport.to_string(), if https { 443 } else { 80 }) };
    Ok((https, host, port, path))
}

fn read_http_response(raw: &[u8]) -> Result<HttpResp, String> {
    let pos = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("HTTP 响应不完整")?;
    let head = String::from_utf8_lossy(&raw[..pos]).to_string();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status: u16 = status_line.split_whitespace().nth(1).and_then(|x| x.parse().ok()).ok_or("无法解析 HTTP 状态码")?;
    let mut chunked = false;
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            if k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked") { chunked = true; }
        }
    }
    let mut body = raw[pos + 4..].to_vec();
    if chunked {
        let mut out = Vec::new(); let mut i = 0usize;
        loop {
            let Some(rel) = body[i..].windows(2).position(|w| w == b"\r\n") else { break; };
            let sz_str = String::from_utf8_lossy(&body[i..i + rel]).trim().split(';').next().unwrap_or("0").to_string();
            let sz = usize::from_str_radix(&sz_str, 16).unwrap_or(0);
            i += rel + 2;
            if sz == 0 { break; }
            if i + sz > body.len() { break; }
            out.extend_from_slice(&body[i..i + sz]); i += sz;
            if body[i..].starts_with(b"\r\n") { i += 2; }
        }
        body = out;
    }
    Ok(HttpResp { status, body })
}

pub fn http_request(method: &str, url: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Result<HttpResp, String> {
    let (https, host, port, path) = parse_url(url)?;
    let addr = if host.contains(':') { format!("[{}]:{}", host.trim_matches(['[', ']']), port) } else { format!("{}:{}", host, port) };
    let tcp = TcpStream::connect(&addr).map_err(|e| format!("连接 {} 失败：{}", addr, e))?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(15)));
    let mut req = String::new();
    req.push_str(&format!("{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept-Encoding: identity\r\n", method, path, addr));
    let mut have_ct = false;
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("content-type") { have_ct = true; }
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    if let Some(b) = body {
        if !have_ct { req.push_str("Content-Type: application/json\r\n"); }
        req.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    req.push_str("\r\n");
    let mut raw = Vec::new();
    if https {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
        let sn = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|_| "TLS 主机名无效".to_string())?;
        let conn = rustls::ClientConnection::new(Arc::new(config), sn).map_err(|e| format!("TLS 初始化失败：{e}"))?;
        let mut tls = rustls::StreamOwned::new(conn, tcp);
        tls.write_all(req.as_bytes()).map_err(|e| format!("TLS 写入失败：{e}"))?;
        if let Some(b) = body { tls.write_all(b).map_err(|e| format!("TLS 写入失败：{e}"))?; }
        tls.flush().ok();
        tls.read_to_end(&mut raw).map_err(|e| format!("TLS 读取失败：{e}"))?;
    } else {
        let mut s = tcp;
        s.write_all(req.as_bytes()).map_err(|e| format!("写入失败：{e}"))?;
        if let Some(b) = body { s.write_all(b).map_err(|e| format!("写入失败：{e}"))?; }
        s.flush().ok();
        s.read_to_end(&mut raw).map_err(|e| format!("读取失败：{e}"))?;
    }
    read_http_response(&raw)
}

fn api_url(cfg: &Cfg, p: &str) -> String { format!("{}{}", cfg.homeserver.trim_end_matches('/'), p) }

fn check_cfg(cfg: &Cfg) -> Result<(), String> {
    if cfg.homeserver.is_empty() || cfg.token.is_empty() { return Err("请先配置 Matrix homeserver 和 access token".into()); }
    Ok(())
}

fn err_from(resp: &HttpResp) -> String {
    if let Ok(v) = serde_json::from_slice::<Value>(&resp.body) {
        if let Some(e) = v.get("error").and_then(|x| x.as_str()) { return format!("Matrix 错误（HTTP {}）：{}", resp.status, e); }
    }
    format!("Matrix 请求失败（HTTP {}）", resp.status)
}

pub fn whoami(home: &Path) -> Result<String, String> {
    let cfg = load_cfg(home); check_cfg(&cfg)?;
    let resp = http_request("GET", &api_url(&cfg, "/_matrix/client/v3/account/whoami"), &[("Authorization", format!("Bearer {}", cfg.token))], None)?;
    if resp.status != 200 { return Err(err_from(&resp)); }
    let v = resp.json()?;
    let uid = v.get("user_id").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if !uid.is_empty() {
        let mut c = cfg; c.user_id = uid.clone(); let _ = save_cfg(home, &c);
    }
    Ok(uid)
}

pub fn join_room(home: &Path, room: &str) -> Result<String, String> {
    let mut cfg = load_cfg(home); check_cfg(&cfg)?;
    let room = if room.trim().is_empty() { cfg.room_id.clone() } else { room.trim().to_string() };
    if room.is_empty() { return Err("请填写房间 ID（如 !abc:matrix.org）或房间别名（#room:matrix.org）".into()); }
    let url = api_url(&cfg, &format!("/_matrix/client/v3/join/{}", pct_encode(&room)));
    let resp = http_request("POST", &url, &[("Authorization", format!("Bearer {}", cfg.token))], Some(b"{}"))?;
    if resp.status != 200 { return Err(err_from(&resp)); }
    let v = resp.json()?;
    let rid = v.get("room_id").and_then(|x| x.as_str()).unwrap_or(&room).to_string();
    if cfg.room_id != rid { clear_history(home); }
    cfg.room_id = rid.clone(); cfg.since.clear(); save_cfg(home, &cfg)?;
    Ok(rid)
}

pub fn send_text(home: &Path, room: &str, text: &str) -> Result<String, String> {
    let cfg = load_cfg(home); check_cfg(&cfg)?;
    let text = text.trim(); if text.is_empty() { return Err("消息内容为空".into()); }
    let room = if room.trim().is_empty() { cfg.room_id.clone() } else { room.trim().to_string() };
    if room.is_empty() { return Err("请先填写或加入一个 Matrix 房间".into()); }
    let txn = format!("fxqe{}{}", crate::now(), rand::random::<u32>());
    let url = api_url(&cfg, &format!("/_matrix/client/v3/rooms/{}/send/m.room.message/{}", pct_encode(&room), pct_encode(&txn)));
    let payload = json!({"msgtype":"m.text","body":text});
    let body = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let resp = http_request("PUT", &url, &[("Authorization", format!("Bearer {}", cfg.token))], Some(&body))?;
    if resp.status != 200 { return Err(err_from(&resp)); }
    Ok(resp.json()?.get("event_id").and_then(|x| x.as_str()).unwrap_or("").to_string())
}

/// 拉取一次 /sync，返回新的时间线消息（只解析 m.room.message 文本，加密房间给出提示）
pub fn sync(home: &Path) -> Result<Value, String> {
    let mut cfg = load_cfg(home); check_cfg(&cfg)?;
    let mut url = api_url(&cfg, "/_matrix/client/v3/sync?timeout=0&limit=100");
    if !cfg.since.is_empty() { url.push_str("&since="); url.push_str(&pct_encode(&cfg.since)); }
    let resp = http_request("GET", &url, &[("Authorization", format!("Bearer {}", cfg.token))], None)?;
    if resp.status != 200 { return Err(err_from(&resp)); }
    let v = resp.json()?;
    let next = v.get("next_batch").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let filter_room = cfg.room_id.clone();
    let me_id = cfg.user_id.clone();
    let mut items: Vec<Value> = Vec::new();
    let mut rooms_joined: Vec<String> = Vec::new();
    let mut encrypted_seen = 0usize;
    if let Some(join) = v.pointer("/rooms/join").and_then(|x| x.as_object()) {
        for (rid, rv) in join {
            rooms_joined.push(rid.clone());
            if !filter_room.is_empty() && &filter_room != rid { continue; }
            if let Some(events) = rv.pointer("/timeline/events").and_then(|x| x.as_array()) {
                for ev in events {
                    let typ = ev.get("type").and_then(|x| x.as_str()).unwrap_or("");
                    if typ == "m.room.encrypted" { encrypted_seen += 1; continue; }
                    if typ != "m.room.message" { continue; }
                    let body = ev.pointer("/content/body").and_then(|x| x.as_str()).unwrap_or("");
                    if body.is_empty() { continue; }
                    let sender = ev.get("sender").and_then(|x| x.as_str()).unwrap_or("");
                    let ts_ms = ev.get("origin_server_ts").and_then(|x| x.as_i64()).unwrap_or(0);
                    items.push(json!({
                        "room_id": rid, "event_id": ev.get("event_id").and_then(|x| x.as_str()).unwrap_or(""),
                        "sender": sender, "body": body.chars().take(4000).collect::<String>(),
                        "ts": ts_ms / 1000, "mine": !me_id.is_empty() && sender == me_id,
                        "msgtype": ev.pointer("/content/msgtype").and_then(|x| x.as_str()).unwrap_or("m.text"),
                    }));
                }
            }
        }
    }
    items.sort_by(|a, b| a["ts"].as_i64().unwrap_or(0).cmp(&b["ts"].as_i64().unwrap_or(0)));
    if items.len() > 120 { items = items.split_off(items.len() - 120); }
    merge_history(home, &items);
    cfg.since = next.clone();
    let _ = save_cfg(home, &cfg);
    Ok(json!({"ok": true, "items": items, "next_batch": next, "rooms": rooms_joined,
        "encrypted_skipped": encrypted_seen, "room_id": cfg.room_id, "user_id": cfg.user_id}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    #[test]
    fn pct_and_http_mock() {
        assert_eq!(pct_encode("!a:b/c"), "%21a%3Ab%2Fc");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048]; let _ = s.read(&mut buf);
            let req = String::from_utf8_lossy(&buf);
            assert!(req.starts_with("POST /_matrix/client/v3/join/%21room%3Atest "));
            let body = r#"{"room_id":"!room:test"}"#;
            write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        });
        let home = std::env::temp_dir().join(format!("fxqe-matrix-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home); std::fs::create_dir_all(&home).unwrap();
        let hs = format!("http://127.0.0.1:{}", port);
        set_config(&home, &hs, "tok", "@me:test", "").unwrap();
        let rid = join_room(&home, "!room:test").unwrap();
        assert_eq!(rid, "!room:test");
        assert_eq!(load_cfg(&home).room_id, "!room:test");
        h.join().unwrap();
        assert!(set_config(&home, "ftp://x", "t", "", "").is_err());
        merge_history(&home, &[json!({"event_id":"$e1","room_id":"!room:test","sender":"@a:test","body":"hi","ts":10})]);
        merge_history(&home, &[json!({"event_id":"$e1","room_id":"!room:test","sender":"@a:test","body":"hi","ts":10}), json!({"event_id":"$e2","room_id":"!room:test","sender":"@b:test","body":"yo","ts":20})]);
        let hs_items = history(&home);
        assert_eq!(hs_items.len(), 2);
        assert_eq!(hs_items[0]["event_id"], "$e1");
        clear(&home).unwrap();
        assert!(!cfg_path(&home).exists() && history(&home).is_empty());
    }
}
