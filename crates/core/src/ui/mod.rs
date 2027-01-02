//! 内建 GUI：本地 HTTP 服务 + 单页前端。零外部依赖，桌面三端通用。
//! 打开 http://127.0.0.1:8737 即为完整界面。


//! 界面（本机 HTTP 界面 + 单文件网页 GUI + 小程序运行时），与核心协议/密码学解耦。
pub mod miniapp;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

use crate::identity::Identity;
use crate::link;
use serde_json::json;
use crate::proto::{frame, SignedMessage};
use crate::state::MsgState;
use crate::store::Store;
use crate::sync;

pub const PAGE: &str = include_str!("ui.html");

/// 本机界面服务访问令牌（每次进程启动重新生成，写入 <home>/api_token，权限 0600）。
/// 所有修改类接口（非 GET）必须带请求头 X-FXQE-Token；页面里通过 <meta name="fxqe-token"> 注入。
static API_TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// 当前进程的本机访问令牌（桌面原生壳在同一进程内调用，用于给本机 HTTP 请求加头）
pub fn api_token() -> String {
    API_TOKEN.get().cloned().unwrap_or_default()
}

fn init_api_token(home: &std::path::Path) -> String {
    API_TOKEN
        .get_or_init(|| {
            use rand::RngCore;
            let mut buf = [0u8; 16];
            rand::thread_rng().fill_bytes(&mut buf);
            let tok = hex::encode(buf);
            let p = home.join("api_token");
            let _ = std::fs::create_dir_all(home);
            let _ = std::fs::write(&p, &tok);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
            }
            tok
        })
        .clone()
}

/// 供同进程原生壳/启动流程提前初始化令牌（幂等）
pub fn ensure_api_token(home: &std::path::Path) -> String {
    init_api_token(home)
}

/// 常量时间比较，避免令牌比较的时序侧信道
fn token_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

/// Origin 校白名单：只允许本机同源页面（http://127.0.0.1:<port> / localhost / [::1]）
fn origin_allowed(origin: &str, port: u16) -> bool {
    let o = origin.trim().to_ascii_lowercase();
    o == format!("http://127.0.0.1:{port}")
        || o == format!("http://localhost:{port}")
        || o == format!("http://[::1]:{port}")
}

/// 敏感操作清单（P0）：除访问令牌外，还必须带 X-FXQE-Confirm: 1（表示经用户二次确认）
fn is_sensitive_api(path: &str) -> bool {
    matches!(
        path,
        "/api/remote/invite"
            | "/api/remote/join"
            | "/api/remote/request"
            | "/api/remote/input"
            | "/api/remote/clip"
            | "/api/remote/engine/install"
            | "/api/remote/engine/start"
            | "/api/remote/engine/stop"
            | "/api/remote/mode"
            | "/api/remote/end"
            | "/api/friends/rm"
            | "/api/groups/kick"
            | "/api/groups/leave"
            | "/api/groups/transfer"
            | "/api/file/delete"
            | "/api/moments/delete"
            | "/api/shares/delete"
            | "/api/miniapps/remove"
            | "/api/miniapps/file/delete"
            | "/api/lan/enable"
            | "/api/lan/setup"
            | "/api/lan/params"
            | "/api/mounts/unmount"
            | "/api/mounts/auto"
            | "/api/matrix/config"
            | "/api/matrix/clear"
            | "/api/settings"
    )
}

fn respond(stream: &mut TcpStream, code: &str, ctype: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {code}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn json_ok(stream: &mut TcpStream, v: serde_json::Value) {
    respond(stream, "200 OK", "application/json; charset=utf-8", v.to_string().as_bytes());
}

/// 数据库文件权限提示（P1）：返回当前 fxqe.db 权限状态；非 Unix 平台返回说明
fn db_file_mode_note(home: &std::path::Path) -> String {
    let p = home.join("fxqe.db");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match std::fs::metadata(&p) {
            Ok(md) => {
                let mode = md.permissions().mode() & 0o777;
                if mode == 0o600 {
                    "0600（仅当前用户可读写）".to_string()
                } else {
                    format!("{mode:04o}（提示：启动时会自动收紧为 0600）")
                }
            }
            Err(_) => "未知（数据库尚未创建）".into(),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = p;
        "由系统用户目录权限保护（Windows 下位于当前用户配置目录）".into()
    }
}

fn local_minutes_now() -> u32 {
    let secs = crate::now() + 8 * 3600;
    ((secs.rem_euclid(86400)) / 60) as u32
}

/// 读取某个群当前签名元数据中的群规则
fn group_rules_of(store: &Store, gid: &str) -> crate::group_rules::GroupRules {
    store
        .groups()
        .into_iter()
        .find(|g| g.id == gid)
        .and_then(|g| serde_json::from_str::<crate::group::GroupMeta>(&g.meta_json).ok())
        .map(|m| m.rules)
        .unwrap_or_default()
}

fn group_rules_json(rules: &crate::group_rules::GroupRules) -> serde_json::Value {
    let c = crate::group_rules::compile(rules);
    json!({
        "text": rules.text,
        "custom_rules": rules.custom,
        "summary": c.summary(),
        "notes": c.notes,
        "compiled": c,
    })
}

/// 按群规则检查一条待发送内容；返回 Some(原因) 表示拦截
fn group_rule_block(
    store: &Store,
    gid: &str,
    sender: &str,
    text: &str,
    kind: &str,
    file_name: Option<&str>,
) -> Option<String> {
    let rules = group_rules_of(store, gid);
    if rules.text.trim().is_empty() && rules.custom.is_empty() { return None; }
    let compiled = crate::group_rules::compile(&rules);
    let recent: Vec<i64> = store
        .conv_messages_ordered(gid, 600)
        .into_iter()
        .filter(|(_, sd, _, _, _)| sd == sender)
        .map(|(_, _, _, ts, _)| ts)
        .collect();
    let ctx = crate::group_rules::CheckCtx {
        local_minutes: local_minutes_now(),
        recent_self_ts: &recent,
        now: crate::now(),
        kind,
    };
    crate::group_rules::check(&compiled, &ctx, text, file_name).err()
}

/// 头像上传：BMP 直接验；PNG/JPG/WebP 在 Windows 上用系统自带 PowerShell + System.Drawing 转成 64×64 BMP（隐藏窗口，不闪黑框）
fn avatar_normalize_upload(home: &std::path::Path, query: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    if crate::profile::validate_avatar_bmp(bytes).is_ok() { return Ok(bytes.to_vec()); }
    let name = query.split('&').find_map(|kv| kv.strip_prefix("name=")).map(url_decode).unwrap_or_default();
    let ext = name.rsplit('.').next().unwrap_or("png").to_ascii_lowercase();
    let ext = match ext.as_str() { "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" => ext, _ => "png".into() };
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let dir = home.join("avatar_tmp");
        std::fs::create_dir_all(&dir).map_err(|e| format!("创建头像临时目录失败：{e}"))?;
        let stamp = format!("{}_{}", std::process::id(), crate::now());
        let input = dir.join(format!("in-{stamp}.{ext}"));
        let output = dir.join(format!("out-{stamp}.bmp"));
        std::fs::write(&input, bytes).map_err(|_| "写入临时头像失败".to_string())?;
        let ps = format!(
            "Add-Type -AssemblyName System.Drawing; $img=[System.Drawing.Image]::FromFile('{}'); $bmp=New-Object System.Drawing.Bitmap 64,64; $g=[System.Drawing.Graphics]::FromImage($bmp); $g.InterpolationMode=[System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic; $g.DrawImage($img,0,0,64,64); $bmp.Save('{}',[System.Drawing.Imaging.ImageFormat]::Bmp); $g.Dispose(); $bmp.Dispose(); $img.Dispose()",
            input.to_string_lossy().replace('\'', "''"),
            output.to_string_lossy().replace('\'', "''")
        );
        let ok = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &ps])
            .creation_flags(0x0800_0000)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        let converted = std::fs::read(&output).ok();
        let _ = std::fs::remove_file(&input);
        let _ = std::fs::remove_file(&output);
        let _ = std::fs::remove_dir(&dir);
        if ok {
            if let Some(b) = converted {
                if crate::profile::validate_avatar_bmp(&b).is_ok() { return Ok(b); }
            }
        }
        return Err("图片转换失败：请换一张较小的 PNG/JPG，或先另存为 64×64 BMP 再选".into());
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (home, ext, bytes);
        Err("请上传 BMP，或用网页版「我的资料 → 选择头像」（浏览器会自动转成小图）".into())
    }
}

/// 把最新昵称/头像推送给在线好友（尽力而为，后台线程执行，不阻塞界面）
fn push_profile_to_friends(store: &Store, id: &Identity, home: &std::path::Path) {
    let contacts: Vec<(String, Option<String>)> = store
        .contacts()
        .unwrap_or_default()
        .into_iter()
        .map(|c| (c.peer_id, c.addr))
        .collect();
    if contacts.is_empty() { return; }
    let name = store.config_get("nickname").unwrap_or_else(|| "我".into());
    let avatar = crate::profile::avatar_b64(home, None).unwrap_or_default();
    let avatar_hash = crate::profile::load_avatar(home, None)
        .map(|b| crate::profile::hash_hex(&b)[..16].to_string())
        .unwrap_or_default();
    let me = id.clone();
    let home2 = home.to_path_buf();
    std::thread::spawn(move || {
        let Ok(st2) = Store::open(&home2.join("fxqe.db")) else { return };
        for (pid, caddr) in contacts {
            let cands = {
                let mut v: Vec<String> = Vec::new();
                if let Some(a) = caddr { if !a.trim().is_empty() { v.push(a); } }
                if let Some(a) = resolve_addr(&st2, &home2, &pid) { if !v.contains(&a) { v.push(a); } }
                v
            };
            for addr in cands {
                let Ok(mut sess) = link::dial(&addr, &me) else { continue };
                let _ = sess.send_value(&frame("profile_update", serde_json::json!({
                    "peer_id": me.peer_id(), "name": name, "avatar": avatar, "avatar_hash": avatar_hash,
                    "avatar_clear": avatar.is_empty()
                })));
                break;
            }
        }
    });
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn find_local_file(home: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return None;
    }
    let a = crate::file::files_dir(home).join(name);
    if a.is_file() { return Some(a); }
    let pa = crate::file::preview_dir(home).join(name);
    if pa.is_file() { return Some(pa); }
    let b = crate::file::files_dir(&crate::default_home()).join(name);
    if b.is_file() { return Some(b); }
    // 也允许按原始文件名找（落盘名是 <uuid>_<原名>）
    let suffix = format!("_{}", name.replace(['/', '\\', ':'], "_"));
    for dir in [crate::file::files_dir(home), crate::file::preview_dir(home), crate::file::files_dir(&crate::default_home())] {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.ends_with(&suffix) && e.path().is_file() { return Some(e.path()); }
            }
        }
    }
    None
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { out.push(b as char); }
        else { out.push_str(&format!("%{b:02X}")); }
    }
    out
}

fn media_mime(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        "txt" | "md" | "log" => "text/plain; charset=utf-8",
        "html" | "htm" => "text/html; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn member_addr(store: &Store, m: &crate::store::MemberRow) -> Option<String> {
    m.addr.clone().filter(|a| !a.trim().is_empty()).or_else(|| {
        store.contacts().unwrap_or_default().into_iter()
            .find(|c| c.peer_id == m.peer_id)
            .and_then(|c| c.addr).filter(|a| !a.trim().is_empty())
    })
}

/// 给好友或群发文件：群聊会逐个直连在线成员分发（离线成员由对方上线后同步补齐文本提示另行处理）。
/// 本地文件库里的名字形如 `<uuid>_原名`（上传暂存是 `<时间戳>_原名`），给对方的显示名要剥掉前缀
fn display_name_of(path: &str) -> String {
    let base = std::path::Path::new(path)
        .file_name()
        .map(|x| x.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string());
    if let Some((pre, rest)) = base.split_once('_') {
        if !rest.is_empty() && !pre.is_empty() && pre.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            return rest.to_string();
        }
    }
    base
}

fn send_file_to_conv(store: &Store, id: &Identity, home: &std::path::Path, conv: &str, path: &str, days: i64, preview: bool) -> serde_json::Value {
    let shown = display_name_of(path);
    let shown = shown.as_str();
    if store.groups().iter().any(|g| g.id == conv) {
        let mut sent = 0u32;
        let mut failed: Vec<serde_json::Value> = Vec::new();
        let mut uuid0 = String::new();
        let mut state0 = String::new();
        let members: Vec<_> = store.members(conv).into_iter().filter(|m| m.peer_id != id.peer_id()).collect();
        if members.is_empty() {
            return serde_json::json!({"ok": false, "error": "群里没有其他成员，无法分发文件"});
        }
        for m in members {
            let Some(addr) = member_addr(store, &m) else {
                failed.push(serde_json::json!({"peer": m.peer_id, "error": "没有地址"}));
                continue;
            };
            match crate::file::send_file_named_ex(&addr, id, store, conv, path, days, preview, Some(shown)) {
                Ok((u, st)) => { sent += 1; if uuid0.is_empty() { uuid0 = u; state0 = st; } }
                Err(e) => failed.push(serde_json::json!({"peer": m.peer_id, "error": e})),
            }
        }
        if sent == 0 {
            return serde_json::json!({"ok": false, "error": "群成员都不可达（需要对方在线且地址可达）", "failed": failed});
        }
        return serde_json::json!({"ok": true, "ok_count": sent, "failed": failed, "uuid": uuid0, "state": state0, "group": true});
    }
    let to = match resolve_addr(store, home, conv) {
        Some(a) => a,
        None if conv.contains(':') => conv.to_string(),
        None => return serde_json::json!({"ok": false, "error": format!("找不到 {conv} 的收件地址：对方需要在线且已加好友，或直接填 ip:端口")}),
    };
    match crate::file::send_file_named_ex(&to, id, store, conv, path, days, preview, Some(shown)) {
        Ok((uuid, state)) => serde_json::json!({"ok": true, "uuid": uuid, "state": state}),
        Err(e) => serde_json::json!({"ok": false, "error": e}),
    }
}

/// 连到一台机器上问「这个群」，成功返回签名元数据 + 成员表
fn try_join(
    store: &Store,
    addr: &str,
    id: &Identity,
    gid: &str,
) -> Option<(serde_json::Value, Vec<serde_json::Value>)> {
    let mut session = link::dial(addr, id).ok()?;
    // 告诉群主「我该用哪个地址被找到」。不给的话群主只能记住这次连接的临时端口，
    // 以后禁言、广播都发不到我。
    let hint = store.config_get("listen_addr").unwrap_or_default();
    // gid 也可能是纯数字群号：同时带上 number，群主端优先按群 ID 找，找不到再按群号找
    let num = if valid_group_number(gid) { gid } else { "" };
    session
        .send_value(&crate::proto::frame(
            "group_join",
            serde_json::json!({"group": gid, "number": num, "addr_hint": hint, "wp": crate::simplex::wrap_public_hex(id)}),
        ))
        .ok()?;
    for _ in 0..3 {
        let r = session.recv_value(10).ok()?;
        if crate::proto::frame_kind(&r) != Some("group_join_ack") {
            continue;
        }
        let p = crate::proto::frame_payload(&r)?;
        if !p.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
            return None;
        }
        // 群主连同群的 content_key 包裹一起发来（只我能用 X448 私钥解开）
        if let Some(wk) = p.get("wrapped_key").and_then(|x| x.as_str()) {
            let gid_in = p.get("group").and_then(|x| x.as_str()).unwrap_or(gid);
            if let Some(key) = crate::simplex::unwrap_with(id, wk) {
                // 此时群行还没落库，先暂存，store_group 写完群后再挂上去
                store.config_set(&format!("pending_group_key:{gid_in}"), &hex::encode(key)).ok();
                store.log("info", "group_key_unwrapped", gid_in);
            }
        }
        let meta = p.get("meta")?.clone();
        let members = p
            .get("members")
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default();
        return Some((meta, members));
    }
    None
}

/// 把拿到的群元数据与成员表落库，返回群名
fn store_group(
    store: &Store,
    id: &Identity,
    signed: &serde_json::Value,
    members: &[serde_json::Value],
) -> String {
    let _ = id;
    let meta_v = signed.get("meta").cloned().unwrap_or_default();
    let sig = signed.get("signature").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let Ok(meta) = serde_json::from_value::<crate::group::GroupMeta>(meta_v) else {
        return String::new();
    };
    let name = meta.name.clone();
    let _ = store.upsert_group(&crate::store::GroupRow {
        id: meta.id.clone(),
        name: Some(meta.name.clone()),
        owner_pub: meta.owner.clone(),
        version: meta.version,
        ts: meta.ts,
        mode: meta.mode.clone(),
        meta_json: serde_json::to_string(&meta).unwrap_or_default(),
        signature: sig,
    });
    let pkey = format!("pending_group_key:{}", meta.id);
    if let Some(k) = store.config_get(&pkey) {
        if k.len() == 64 {
            store.set_group_content_key(&meta.id, &k);
            let _ = store.config_set(&pkey, "");
        }
    }
    for m in members {
        let peer_id = m.get("peer_id").and_then(|x| x.as_str()).unwrap_or("");
        if peer_id.is_empty() {
            continue;
        }
        store.add_member(
            &meta.id,
            &crate::store::MemberRow {
                peer_id: peer_id.to_string(),
                public_key: m.get("public_key").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                title: m.get("title").and_then(|x| x.as_str()).map(|s| s.to_string()),
                role: m.get("role").and_then(|x| x.as_str()).unwrap_or("member").to_string(),
                addr: m.get("addr").and_then(|x| x.as_str()).map(|s| s.to_string()),
            },
        );
        if m.get("muted").and_then(|x| x.as_bool()).unwrap_or(false) {
            store.set_member_muted(&meta.id, peer_id, true, 0).ok();
        }
    }
    name
}

/// 把「地址 / 网络 ID」统一解析成可连的 ip:port。
/// 顺序：看起来就是地址 → 联系人表里的地址 → 局域网发现 → 同机注册表。
fn resolve_addr(store: &Store, home: &std::path::Path, key: &str) -> Option<String> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    if key.contains(':') && !key.contains("://") {
        return Some(key.to_string());
    }
    if let Ok(list) = store.contacts() {
        for c in list {
            if c.peer_id == key {
                if let Some(a) = c.addr.filter(|a| !a.trim().is_empty()) {
                    return Some(a);
                }
            }
        }
    }
    if let Some(s) = crate::discovery::lookup(home, key) {
        return Some(s.addr);
    }
    // 内置公网直连：只要有对方 32 位网络 ID，就能推导出对方在 FXQE 公共网络中的确定性地址
    if crate::easytier::is_peer_id(key) {
        let on = crate::lan::enabled(store);
        if on {
            return Some(crate::lan::lan_addr(key));
        }
    }
    None
}

/// 解析远控目标地址：显式 to/conv → 联系人/发现/公网推导 → 已保存会话里的 host
fn remote_target_addr(store: &Store, home: &std::path::Path, v: &serde_json::Value, session_id: &str) -> Option<String> {
    let mut key = jstr(Some(v), "to");
    if key.is_empty() { key = jstr(Some(v), "conv"); }
    if let Some(a) = resolve_addr(store, home, &key) {
        return Some(a);
    }
    if !session_id.is_empty() {
        if let Some(host) = store.remote_sessions().into_iter().find(|r| r.0 == session_id).map(|r| r.1) {
            return resolve_addr(store, home, &host);
        }
    }
    None
}

/// 主控端发起远控会话并等待 remote_accept 的统一收尾（/api/remote/request 与 /api/remote/join 共用）
fn accept_remote_session(
    stream: &mut TcpStream,
    store: &Store,
    id: &Identity,
    sess: &mut link::Session,
    inv: crate::remote::Invite,
    log_kind: &str,
    extra: &str,
) {
    use crate::remote::{Permission, RemoteSession, SessionState};
    let inv_id = inv.invite_id.clone();
    let host_peer = inv.host_peer.clone();
    let inv_exp = inv.expires_at;
    let inv_perm = inv.permission;
    let _ = sess.send_value(&frame("remote_request", serde_json::json!({"invite": inv})));
    match sess.recv_value(15) {
        Ok(r) if crate::proto::frame_kind(&r) == Some("remote_accept") => {
            let p = crate::proto::frame_payload(&r).unwrap_or_default();
            let sid = p.get("session_id").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let perm_s = p.get("permission").and_then(|x| x.as_str()).unwrap_or(inv_perm.as_str());
            let perm = match perm_s { "control" => Permission::Control, "temp_control" => Permission::TempControl, _ => Permission::ViewOnly };
            let exp = p.get("expires_at").and_then(|x| x.as_i64()).unwrap_or(inv_exp);
            let rs = RemoteSession {
                session_id: sid.clone(), invite_id: inv_id, host_peer, guest_peer: id.peer_id(),
                permission: perm, state: SessionState::Active,
                started_at: crate::now(), expires_at: exp, consumed: false, input_actions: 0,
            };
            store.save_remote_session(&rs);
            store.log("info", log_kind, &format!("{sid} {perm_s}{extra}"));
            json_ok(stream, serde_json::json!({"ok": true, "session_id": sid, "permission": perm_s, "expires_at": exp}));
        }
        Ok(r) => {
            let p = crate::proto::frame_payload(&r).unwrap_or_default();
            json_ok(stream, serde_json::json!({"ok": false, "error": format!("对方拒绝：{}", p.get("reason").and_then(|x| x.as_str()).unwrap_or(""))}));
        }
        Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("等待对方确认失败：{e}")})),
    }
}

/// 刚判定离线的好友在短时间内再次发消息，直接进本地待同步队列，避免每条都等拨号超时。
/// 自动同步随时会把消息送出去，所以最多只会早暂存几秒。
fn offline_dial_failed_map() -> &'static std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>> {
    static FAILED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>>> =
        std::sync::OnceLock::new();
    FAILED.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn offline_dial_cooldown_active(peer_id: &str) -> bool {
    let now = std::time::Instant::now();
    let mut map = offline_dial_failed_map().lock().unwrap_or_else(|e| e.into_inner());
    if map.len() > 128 {
        map.retain(|_, t| now.duration_since(*t) < std::time::Duration::from_secs(4));
    }
    map.get(peer_id)
        .map(|t| now.duration_since(*t) < std::time::Duration::from_secs(4))
        .unwrap_or(false)
}

fn mark_offline_dial_failed(peer_id: &str) {
    if let Ok(mut map) = offline_dial_failed_map().lock() {
        map.insert(peer_id.to_string(), std::time::Instant::now());
    }
}

fn clear_offline_dial_failed(peer_id: &str) {
    if let Ok(mut map) = offline_dial_failed_map().lock() {
        map.remove(peer_id);
    }
}

/// 把单聊消息先存到本地待同步队列：消息状态 pending，对方离线也能发；
/// 之后由后台自动同步（sync_push）在双方同时在线时送达，送达后状态改为 delivered。
/// 字体标识清洗：只允许字母数字、-、_（内置 key / sys_<base64url> / ext_<id>），最多 120 字符
fn clean_font(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(120).collect()
}

/// 群号：5-12 位纯数字、不以 0 开头
fn valid_group_number(s: &str) -> bool {
    let n = s.trim().len();
    (5..=12).contains(&n) && s.trim().chars().all(|c| c.is_ascii_digit()) && !s.trim().starts_with('0')
}
fn group_numbers(store: &Store, except_gid: &str) -> Vec<String> {
    store
        .groups()
        .into_iter()
        .filter(|g| g.id != except_gid)
        .filter_map(|g| serde_json::from_str::<crate::group::GroupMeta>(&g.meta_json).ok())
        .map(|m| m.number)
        .filter(|n| !n.is_empty())
        .collect()
}
fn gen_group_number(store: &Store, except_gid: &str) -> String {
    let used = group_numbers(store, except_gid);
    for _ in 0..500 {
        let n = 100_000_000u64 + (rand::random::<u32>() as u64 % 900_000_000u64);
        let s = n.to_string();
        if !used.contains(&s) {
            return s;
        }
    }
    let n = 100_000_000u64 + (crate::now() as u64 % 900_000_000u64);
    n.to_string()
}

// ===== 3.3.1 外部字体文件（本机数据目录 fonts/，前端用 FontFace 加载） =====
fn fonts_dir(home: &std::path::Path) -> std::path::PathBuf {
    home.join("fonts")
}
fn clean_font_id(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).take(24).collect()
}
fn fonts_list(home: &std::path::Path) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(fonts_dir(home)) else { return out };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Ok(txt) = std::fs::read_to_string(&p) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else { continue };
        let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let ext = v.get("ext").and_then(|x| x.as_str()).unwrap_or("ttf").to_string();
        if id.is_empty() || !fonts_dir(home).join(format!("{id}.{ext}")).is_file() {
            continue;
        }
        out.push(v);
    }
    out.sort_by_key(|v| v.get("ts").and_then(|x| x.as_i64()).unwrap_or(0));
    out
}


// ===== 3.3.1 气泡壁纸（聊天背景）传输 & 朋友圈辅助函数 =====
fn bubbles_dir(home: &std::path::Path) -> std::path::PathBuf {
    home.join("bubbles")
}
fn clean_bubble_id(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).take(32).collect()
}
/// 把 data:image/...;base64,xxx 或纯 base64 存成气泡背景图片，返回 (id, ext, 字节数)
fn save_bubble_image(home: &std::path::Path, data: &str, ext_hint: &str) -> Result<(String, String, usize), String> {
    let (mime_ext, b64) = if let Some(pos) = data.find("base64,") {
        let head = &data[..pos];
        let ext = if head.contains("png") { "png" } else if head.contains("webp") { "webp" } else if head.contains("gif") { "gif" } else { "jpg" };
        (ext.to_string(), &data[pos + 7..])
    } else {
        let e = ext_hint.trim().to_ascii_lowercase();
        let e = if ["png", "jpg", "jpeg", "webp", "gif"].contains(&e.as_str()) { e } else { "jpg".to_string() };
        (e, data)
    };
    let ext = if mime_ext == "jpeg" { "jpg".to_string() } else { mime_ext };
    let bytes = crate::file::b64_decode(b64).ok_or_else(|| "图片数据损坏".to_string())?;
    if bytes.is_empty() {
        return Err("图片是空的".into());
    }
    let dir = bubbles_dir(home);
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建气泡背景目录：{e}"))?;
    let id = format!("bub{}", &crate::proto::new_uuid("b").replace('-', "")[..8].to_string());
    std::fs::write(dir.join(format!("{id}.{ext}")), &bytes).map_err(|e| format!("保存图片失败：{e}"))?;
    let meta = serde_json::json!({"id": id, "ext": ext, "size": bytes.len(), "ts": crate::now()});
    let _ = std::fs::write(dir.join(format!("{id}.json")), meta.to_string());
    Ok((id, ext, bytes.len()))
}
fn bubble_meta(home: &std::path::Path, id: &str) -> Option<serde_json::Value> {
    let id = clean_bubble_id(id);
    if id.is_empty() {
        return None;
    }
    let txt = std::fs::read_to_string(bubbles_dir(home).join(format!("{id}.json"))).ok()?;
    let v: serde_json::Value = serde_json::from_str(&txt).ok()?;
    let ext = v.get("ext").and_then(|x| x.as_str()).unwrap_or("jpg").to_string();
    if !bubbles_dir(home).join(format!("{id}.{ext}")).is_file() {
        return None;
    }
    Some(v)
}
/// 会话当前共用的气泡皮肤：{"kind":"default|preset|image","id":"..."}
fn conv_bubble(store: &Store, conv: &str) -> serde_json::Value {
    let raw = store.config_get(&format!("bubble:{conv}")).unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .filter(|v| v.get("kind").and_then(|x| x.as_str()).is_some())
        .unwrap_or_else(|| serde_json::json!({"kind": "default", "id": ""}))
}
fn conv_bubble_api(store: &Store, home: &std::path::Path, conv: &str) -> serde_json::Value {
    let mut v = conv_bubble(store, conv);
    let kind = v.get("kind").and_then(|x| x.as_str()).unwrap_or("default").to_string();
    if kind == "image" {
        let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if bubble_meta(home, &id).is_some() {
            v["url"] = serde_json::json!(format!("/api/bubble/file?id={id}"));
        } else {
            v["missing"] = serde_json::json!(true);
        }
    }
    v
}
/// 朋友们（好友 + 群成员）的 peer_id 列表，用于广播气泡皮肤/动态
fn conv_peer_ids(store: &Store, conv: &str) -> Vec<String> {
    if conv.starts_with("g-") {
        store
            .members(conv)
            .into_iter()
            .map(|m| m.peer_id)
            .filter(|p| !p.is_empty())
            .collect()
    } else {
        vec![conv.to_string()]
    }
}
/// 把气泡皮肤推给会话对端（地址先在当前线程解析，发送走后台线程，不阻塞请求）
fn bubble_broadcast(store: &Store, id: &Identity, home: &std::path::Path, conv: &str, payload: serde_json::Value) {
    let mut addrs: Vec<String> = Vec::new();
    for p in conv_peer_ids(store, conv) {
        if let Some(a) = resolve_addr(store, home, &p) {
            if !addrs.contains(&a) {
                addrs.push(a);
            }
        }
    }
    if addrs.is_empty() {
        return;
    }
    let id = id.clone();
    std::thread::spawn(move || {
        for a in addrs {
            let Ok(mut s) = link::dial(&a, &id) else { continue };
            let _ = s.send_value(&frame("bubble_set", payload.clone()));
        }
    });
}

/// 把一条朋友圈动态推给所有好友（在线就即时送达；离线等下次自动同步）
fn moment_broadcast_friends(store: &Store, id: &Identity, home: &std::path::Path, kind: &str, payload: serde_json::Value) {
    let mut addrs: Vec<String> = Vec::new();
    for c in store.contacts().unwrap_or_default() {
        if let Some(a) = resolve_addr(store, home, &c.peer_id) {
            addrs.push(a);
        }
    }
    if addrs.is_empty() {
        return;
    }
    let id = id.clone();
    let kind = kind.to_string();
    std::thread::spawn(move || {
        for a in addrs {
            let Ok(mut s) = link::dial(&a, &id) else { continue };
            let _ = s.send_value(&frame(&kind, payload.clone()));
        }
    });
}

fn queue_friend_message(
    store: &Store,
    id: &Identity,
    conv: &str,
    text: &str,
    thread: &str,
    expires_at: i64,
    font: &str,
) -> Result<String, String> {
    let seq = store.conv_cursor(conv) + 1;
    // 安全整改：加密失败绝不退回明文，直接终止发送并报错（P0）
    let body_text = crate::doubleratchet::encrypt_message(store, id, conv, text)
        .filter(|b| b.starts_with(crate::doubleratchet::PREFIX))
        .ok_or_else(|| "加密失败：缺少对方的密钥协商信息，消息未发送".to_string())?;
    let msg = SignedMessage::create_meta_font(id, conv, &body_text, "text", seq, thread, expires_at, font);
    store.plain_cache_put(id, &msg.uuid, text);
    store
        .insert_message_at(
            &msg.uuid,
            conv,
            &msg.sender,
            &msg.sender_public,
            msg.seq,
            &msg.body.kind,
            &serde_json::to_string(&msg.body).map_err(|e| e.to_string())?,
            &msg.signature,
            MsgState::Pending.as_str(),
            Some(msg.ts),
            msg.hlc.as_deref(),
        )
        .map_err(|e| format!("保存待同步消息失败：{e}"))?;
    if let Some(p) = &msg.pow {
        store.set_message_pow(&msg.uuid, &p.to_db());
    }
    store.log("info", "queued_offline", &format!("uuid={} conv={} seq={}", msg.uuid, conv, seq));
    Ok(msg.uuid)
}

fn jstr(v: Option<&serde_json::Value>, key: &str) -> String {
    v.and_then(|x| x.get(key))
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string()
}

pub fn serve(port: u16, id: Identity, home: std::path::PathBuf) -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    serve_listener(listener, id, home)
}

/// 用已经绑好的监听器跑界面服务。
/// 给安卓壳用：先 bind 成功再交给这里，避免「网页已经在加载、服务还没起来」的竞态。
pub fn serve_listener(listener: TcpListener, id: Identity, home: std::path::PathBuf) -> std::io::Result<()> {
    // 生成一次性本机访问令牌（同时落盘 <home>/api_token 供原生客户端读取）
    let _ = init_api_token(&home);
    // 周期自动同步：双方同时在线时自动收发离线暂存的消息（CLI/桌面/安卓共用）
    crate::sync::spawn_auto_sync(id.clone(), home.clone());
    // 后台定时清理到期的阅后即焚消息：即使没人打开聊天/刷新接口，也不会长期留在本地库里
    {
        let gc_home = home.clone();
        let _ = std::thread::Builder::new().name("fxqe-expiry-gc".into()).spawn(move || {
            let mut ticks: u64 = 0;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(30));
                ticks += 1;
                if let Ok(st) = Store::open(&gc_home.join("fxqe.db")) {
                    let n = st.purge_expired();
                    if n > 0 { st.log("info", "expire_gc", &format!("purged={n}")); }
                    // 每约 1 小时清理一次 30 天前的旧运行日志
                    if ticks % 120 == 0 {
                        let old = st.prune_event_log(30);
                        if old > 0 { st.log("info", "log_gc", &format!("pruned={old}")); }
                    }
                }
            }
        });
    }
    if let Ok(a) = listener.local_addr() {
        println!("界面已就绪： http://{a}");
    }
    println!("节点 ID：{}", id.peer_id());
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let id = id.clone();
        let home = home.clone();
        // ML-DSA-87 的验签/签名/密钥展开栈用量较大（>1.5MB），安卓默认线程栈只有 1MB，
        // 必须显式给大栈（16MB），否则会栈溢出直接闪退。
        let _ = std::thread::Builder::new().name("fxqe-ui-req".into()).stack_size(16 * 1024 * 1024).spawn(move || {
            // 单个请求处理线程哪怕 panic 也不能拖垮整个进程
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(&mut stream, &id, &home)));
        });
    }
    Ok(())
}

/// 给一个好友发一条普通文本消息（SOS 播报复用），返回 uuid
fn sos_send_friend(store: &Store, home: &std::path::Path, id: &Identity, c: &crate::store::Contact, text: &str) -> Result<String, String> {
    let mut cands: Vec<String> = Vec::new();
    let mut push = |a: String| { let a = a.trim().to_string(); if !a.is_empty() && !cands.contains(&a) { cands.push(a); } };
    if let Some(a) = c.addr.clone() { push(a); }
    if let Some(a) = resolve_addr(store, home, &c.peer_id) { push(a); }
    if crate::easytier::is_peer_id(&c.peer_id) { push(crate::easytier::public_mesh_addr(&c.peer_id)); }
    if cands.is_empty() { return Err("没有可用地址（对方离线或未开启公网直连）".into()); }
    let (to, mut session) = link::dial_first_peer(&cands, id, Some(c.peer_id.as_str()), 3500).map_err(|e| format!("连接失败：{e}"))?;
    let peer_id = session.peer.peer_id.clone();
    let conv = if c.peer_id.is_empty() { peer_id.clone() } else { c.peer_id.clone() };
    let peer_pub = hex::encode(&session.peer.public_key);
    store.upsert_contact(&peer_id, &peer_pub, &to, None).ok();
    store.upsert_public_key(&peer_pub, &peer_id, None).ok();
    let seq = store.conv_cursor(&conv) + 1;
    let body_text = crate::doubleratchet::encrypt_message(store, id, &conv, text)
        .filter(|b| b.starts_with(crate::doubleratchet::PREFIX))
        .ok_or_else(|| "加密失败：缺少对方的密钥协商信息，消息未发送".to_string())?;
    let msg = SignedMessage::create(id, &conv, &body_text, "text", seq);
    store.plain_cache_put(id, &msg.uuid, text);
    store.insert_message_at(&msg.uuid, &conv, &msg.sender, &msg.sender_public, msg.seq, &msg.body.kind,
        &serde_json::to_string(&msg.body).unwrap_or_default(), &msg.signature, MsgState::Pending.as_str(), Some(msg.ts), msg.hlc.as_deref()).ok();
    if let Some(p) = &msg.pow { store.set_message_pow(&msg.uuid, &p.to_db()); }
    session.send_value(&frame("msg", serde_json::to_value(&msg).unwrap_or(serde_json::Value::Null))).map_err(|e| format!("发送失败：{e}"))?;
    // 等待 ack（最多 3 秒，不阻塞太久）
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut acked = false;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() { break; }
        match session.recv_value(left.as_secs().max(1)) {
            Ok(r) if r.get("t").and_then(|x| x.as_str()) == Some("ack") => { acked = true; break; }
            Ok(_) => continue,
            Err(_) => break,
        }
    }
    if acked { store.set_state(&msg.uuid, MsgState::Delivered.as_str()).ok(); }
    else { store.set_state(&msg.uuid, MsgState::Failed.as_str()).ok(); }
    Ok(msg.uuid)
}

/// 给一个群发 SOS（写本地 + 中继队列 + 离线托管）
fn sos_send_group(store: &Store, id: &Identity, gid: &str, text: &str) -> Result<String, String> {
    if !store.groups().iter().any(|g| g.id == gid) { return Err("不在这个群里".into()); }
    let stored_text = crate::simplex::encrypt_group_text(&store.group_content_key(gid), gid, text)?;
    let seq = store.conv_cursor(gid) + 1;
    let msg = SignedMessage::create(id, gid, &stored_text, "text", seq);
    store.insert_message_at(&msg.uuid, gid, &msg.sender, &msg.sender_public, msg.seq, &msg.body.kind,
        &serde_json::to_string(&msg.body).unwrap_or_default(), &msg.signature, MsgState::Pending.as_str(), Some(msg.ts), msg.hlc.as_deref()).ok();
    if let Some(p) = &msg.pow { store.set_message_pow(&msg.uuid, &p.to_db()); }
    store.set_state(&msg.uuid, MsgState::Delivered.as_str()).ok();
    crate::relay::enqueue_local(&msg);
    if let Ok(sealed) = serde_json::to_string(&msg) {
        for m in store.members(gid) {
            if m.peer_id != id.peer_id() && m.peer_id != msg.sender {
                store.offline_archive_put(&m.peer_id, &msg.uuid, gid, &sealed);
            }
        }
    }
    Ok(msg.uuid)
}

fn handle(stream: &mut TcpStream, id: &Identity, home: &std::path::Path) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let raw_target = parts.next().unwrap_or("/").to_string();
    let (raw_path, query_raw) = match raw_target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (raw_target.clone(), String::new()),
    };
    // 短别名（界面与日常调用用短路径，长路径保留兼容）
    let path = match raw_path.as_str() {
        "/api/rc/shot" => "/api/remote/screenshot",
        "/api/rc/fr" => "/api/remote/frames",
        "/api/rc/join" => "/api/remote/join",
        "/api/rc/clip" => "/api/remote/clip",
        "/api/rc/engine" => "/api/remote/engine",
        "/api/rc/engine/install" => "/api/remote/engine/install",
        "/api/rc/engine/start" => "/api/remote/engine/start",
        "/api/rc/engine/stop" => "/api/remote/engine/stop",
        "/api/rc/inproc" => "/api/remote/inproc",
        "/api/rc/mode" => "/api/remote/mode",
        "/api/rc/in" => "/api/remote/input",
        "/api/rc/inv" => "/api/remote/invite",
        "/api/rc/req" => "/api/remote/request",
        "/api/rc/sess" => "/api/remote/sessions",
        "/api/rc/end" => "/api/remote/end",
        _ => raw_path.as_str(),
    }.to_string();
    let query = query_raw;

    let mut content_len = 0usize;
    let mut headers: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_len = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 && reader.read_exact(&mut body).is_err() {
        return;
    }

    let store = match Store::open(&home.join("fxqe.db")) {
        Ok(s) => s,
        Err(e) => {
            respond(stream, "500 ERR", "text/plain", format!("db: {e}").as_bytes());
            return;
        }
    };

    // ---- 本机界面安全网关（P0）----
    // 1) Origin / Sec-Fetch-Site 校验：拦截恶意网页跨站发起的请求（CSRF / DNS 重绑定防护）
    let local_port = stream.local_addr().map(|a| a.port()).unwrap_or(0);
    if let Some(o) = headers.get("origin") {
        if !origin_allowed(o, local_port) {
            store.log("warn", "api_bad_origin", &format!("{method} {path} origin={o}"));
            respond(stream, "403 Forbidden", "application/json; charset=utf-8",
                json!({"ok": false, "error": "拒绝跨站来源的请求"}).to_string().as_bytes());
            return;
        }
    }
    if headers.get("sec-fetch-site").map(|x| x.eq_ignore_ascii_case("cross-site")).unwrap_or(false) {
        store.log("warn", "api_cross_site", &format!("{method} {path}"));
        respond(stream, "403 Forbidden", "application/json; charset=utf-8",
            json!({"ok": false, "error": "拒绝跨站请求"}).to_string().as_bytes());
        return;
    }
    // 2) 修改类接口强制访问令牌；敏感操作再要求二次确认头
    if method != "GET" && path.starts_with("/api/") {
        let token = api_token();
        let got = headers.get("x-fxqe-token").map(|x| x.as_str()).unwrap_or("");
        if !token_eq(got, &token) {
            store.log("warn", "api_unauthorized", &format!("{method} {path}"));
            respond(stream, "401 Unauthorized", "application/json; charset=utf-8",
                json!({"ok": false, "error": "未授权：缺少或错误的本机访问令牌，请刷新页面后重试"}).to_string().as_bytes());
            return;
        }
        if is_sensitive_api(&path) && headers.get("x-fxqe-confirm").map(|x| x.as_str()) != Some("1") {
            store.log("warn", "api_need_confirm", &format!("{method} {path}"));
            respond(stream, "428 Precondition Required", "application/json; charset=utf-8",
                json!({"ok": false, "need_confirm": true, "error": "敏感操作需要二次确认"}).to_string().as_bytes());
            return;
        }
    }

    match (method.as_str(), path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            // 页面内注入本次进程的访问令牌（占位符替换），刷新即随服务端启动重新生成
            let html = PAGE.replace("__FXQE_TOKEN__", &api_token());
            respond(stream, "200 OK", "text/html; charset=utf-8", html.as_bytes())
        }
        // 内嵌的完整使用说明（编译进二进制，不依赖外部文件）
        ("GET", "/help") | ("GET", "/help.html") | ("GET", "/doc") => {
            respond(stream, "200 OK", "text/html; charset=utf-8", crate::HELP_HTML.as_bytes())
        }
        ("GET", "/api/status") => {
            let contacts: Vec<serde_json::Value> = store
                .contacts()
                .unwrap_or_default()
                .into_iter()
                .map(|c| {
                    serde_json::json!({
                        "peer_id": c.peer_id,
                        "addr": c.addr,
                        "name": c.name,
                        "last_seen": c.last_seen
                    })
                })
                .collect();
            let groups: Vec<serde_json::Value> = store
                .groups()
                .into_iter()
                .map(|g| {
                    serde_json::json!({
                        "id": g.id, "name": g.name, "version": g.version, "mode": g.mode,
                        "members": store.members(&g.id).len()
                    })
                })
                .collect();
            json_ok(
                stream,
                serde_json::json!({
                    "peer_id": id.peer_id(),
                    "public_key": id.public_hex(),
                    "home": home.to_string_lossy(),
                    "messages": store.message_count(),
                    "pending": store.pending_count(),
                    "pending_sync": store.pending_messages_count(&id.peer_id()),
                    "contacts": contacts,
                    "groups": groups,
                    "public_nodes": crate::easytier::PUBLIC_NODES.len(),
                    "et_alive": sync::easytier_local_alive(),
                    "public_mesh": store.config_get("public_mesh").map(|v| v == "1").unwrap_or(false),
                    "public_addr": crate::easytier::public_mesh_addr(&id.peer_id()),
                }),
            );
        }
        ("POST", "/api/send") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let text = {
                let a = jstr(Some(&v), "text");
                if a.is_empty() { jstr(Some(&v), "body") } else { a }
            };
            // to 可以是「地址 ip:port」，也可以是「对方网络 ID」，也兼容只给 conv（对方 peer_id）
            let to_key = jstr(Some(&v), "to");
            let conv_key = jstr(Some(&v), "conv");
            // 候选地址：显式 to / conv 解析 / 联系人表记录 / 局域网发现，逐个尝试，避免对方地址变化后发送失败
            let public_mesh_on = store.config_get("public_mesh").map(|v| v == "1").unwrap_or(false);
            let mut cands: Vec<String> = Vec::new();
            let push_cand = |cands: &mut Vec<String>, a: String| {
                let a = a.trim().to_string();
                if !a.is_empty() && !cands.contains(&a) { cands.push(a); }
            };
            if !to_key.is_empty() {
                if let Some(a) = resolve_addr(&store, home, &to_key) { push_cand(&mut cands, a); }
                if to_key.contains(':') && !to_key.contains("://") { push_cand(&mut cands, to_key.clone()); }
            }
            if !conv_key.is_empty() {
                if let Some(a) = resolve_addr(&store, home, &conv_key) { push_cand(&mut cands, a); }
                if public_mesh_on && crate::easytier::is_peer_id(&conv_key) {
                    push_cand(&mut cands, crate::easytier::public_mesh_addr(&conv_key));
                }
            }
            if public_mesh_on && !to_key.is_empty() && crate::easytier::is_peer_id(&to_key) {
                push_cand(&mut cands, crate::easytier::public_mesh_addr(&to_key));
            }
            if let Ok(list) = store.contacts() {
                for c in list {
                    if (!conv_key.is_empty() && c.peer_id == conv_key) || (!to_key.is_empty() && c.peer_id == to_key) {
                        if let Some(a) = c.addr { push_cand(&mut cands, a); }
                        if public_mesh_on && crate::easytier::is_peer_id(&c.peer_id) {
                            push_cand(&mut cands, crate::easytier::public_mesh_addr(&c.peer_id));
                        }
                    }
                }
            }
            let explicit_conv = conv_key.clone();
            // 话题线程根 + 阅后即焚秒数（Signal 式消失消息：0=关闭，1..=7 天）
            let thread = jstr(Some(&v), "thread");
            let ttl = v.get("ttl").and_then(|x| x.as_i64()).unwrap_or(0).clamp(0, 7 * 86400);
            let expires_at = if ttl > 0 { crate::now() + ttl } else { 0 };
            // 字体标识：随消息体签名传输，对方按同一字体渲染
            let font = clean_font(&jstr(Some(&v), "font"));
            // 群里被禁言了就别发了（本地先拦，别浪费一次握手）
            if store.groups().iter().any(|g| g.id == explicit_conv)
                && store.member_muted(&explicit_conv, &id.peer_id())
            {
                json_ok(stream, serde_json::json!({"ok": false, "error": "你在这个群里被禁言了，说不出话"}));
                return;
            }
            if store.groups().iter().any(|g| g.id == explicit_conv) {
                if let Some(reason) = group_rule_block(&store, &explicit_conv, &id.peer_id(), &text, "text", None) {
                    json_ok(stream, serde_json::json!({"ok": false, "error": reason, "rule_blocked": true}));
                    return;
                }
            }
            // 对方已加好友但当前离线（或地址暂时不可达）：仍然把消息保存到本地待同步队列。
            // 消息只存在自己本机，不会经过中继/离线托管；等双方都上线后由自动同步推送过去。
            let offline_conv = {
                let contacts = store.contacts().unwrap_or_default();
                if !explicit_conv.is_empty() && contacts.iter().any(|c| c.peer_id == explicit_conv) {
                    explicit_conv.clone()
                } else if !to_key.is_empty() && contacts.iter().any(|c| c.peer_id == to_key) {
                    to_key.clone()
                } else { String::new() }
            };
            let skip_dial = !offline_conv.is_empty() && offline_dial_cooldown_active(&offline_conv);
            let dial_res = if skip_dial {
                Err("对方刚判定离线，直接暂存等待自动同步".to_string())
            } else if cands.is_empty() {
                Err("没有可用地址".to_string())
            } else {
                let expected_peer = if !offline_conv.is_empty() {
                    Some(offline_conv.clone())
                } else if crate::easytier::is_peer_id(&explicit_conv) {
                    Some(explicit_conv.clone())
                } else if crate::easytier::is_peer_id(&to_key) {
                    Some(to_key.clone())
                } else { None };
                link::dial_first_peer(&cands, id, expected_peer.as_deref(), 2500)
            };
            if let Err(e) = &dial_res {
                if !skip_dial {
                    store.log("warn", "send_dial_failed", &format!("{} tried={} err={}", if conv_key.is_empty() { &to_key } else { &conv_key }, cands.join(","), e));
                }
            }
            match dial_res {
                Ok((to, mut session)) => {
                    if !offline_conv.is_empty() { clear_offline_dial_failed(&offline_conv); }
                    let peer_id = session.peer.peer_id.clone();
                    // 私聊会话一律用对方的 peer_id 做会话键，不能用本机 ID，
                    // 否则消息落在自己的会话里，同步时永远找不到该推的东西。
                    let conv = if explicit_conv.is_empty() { peer_id.clone() } else { explicit_conv };
                    let peer_pub = hex::encode(&session.peer.public_key);
                    store.upsert_contact(&peer_id, &peer_pub, &to, None).ok();
                    store.upsert_public_key(&peer_pub, &peer_id, None).ok();
                    let seq = store.conv_cursor(&conv) + 1;
                    let is_group = store.groups().iter().any(|g| g.id == conv);
                    // 单聊正文：完整 Double Ratchet 加密；群聊正文：群密钥 AEAD 加密。
                    // 安全整改：加密失败一律终止发送，绝不降级为明文。
                    let body_text = if !is_group {
                        match crate::doubleratchet::encrypt_message(&store, id, &conv, &text) {
                            Some(b) if b.starts_with(crate::doubleratchet::PREFIX) => b,
                            _ => {
                                store.log("warn", "encrypt_failed", &format!("conv={conv}"));
                                json_ok(stream, serde_json::json!({"ok": false, "error": "加密失败：缺少对方的密钥协商信息，消息未发送"}));
                                return;
                            }
                        }
                    } else {
                        match crate::simplex::encrypt_group_text(&store.group_content_key(&conv), &conv, &text) {
                            Ok(b) => b,
                            Err(e) => {
                                store.log("warn", "encrypt_failed", &format!("group={conv} {e}"));
                                json_ok(stream, serde_json::json!({"ok": false, "error": e}));
                                return;
                            }
                        }
                    };
                    let msg = SignedMessage::create_meta_font(id, &conv, &body_text, "text", seq, &thread, expires_at, &font);
                    if !is_group {
                        store.plain_cache_put(id, &msg.uuid, &text);
                    }
                    // 群消息：同时塞进中继队列，由后台按 TTL 批量转发，给不在线的成员兜底
                    if is_group {
                        crate::relay::enqueue_local(&msg);
                    }
                    store
                        .insert_message_at(
                            &msg.uuid,
                            &conv,
                            &msg.sender,
                            &msg.sender_public,
                            msg.seq,
                            &msg.body.kind,
                            &serde_json::to_string(&msg.body).unwrap_or_default(),
                            &msg.signature,
                            MsgState::Pending.as_str(),
                            Some(msg.ts),
                            msg.hlc.as_deref(),
                        )
                        .ok();
                    if let Some(p) = &msg.pow {
                        store.set_message_pow(&msg.uuid, &p.to_db());
                    }
                    if session
                        .send_value(&frame("msg", serde_json::to_value(&msg).unwrap_or(serde_json::Value::Null)))
                        .is_err()
                    {
                        // 链路中途断了：保留为待同步，后台自动同步会在双方在线时补送
                        store.set_state(&msg.uuid, MsgState::Pending.as_str()).ok();
                        json_ok(stream, serde_json::json!({"ok": true, "uuid": msg.uuid, "state": "queued", "offline": true, "note": "对方暂未确认，已保存并等待双方在线后自动同步"}));
                        return;
                    }
                    // 等待本条消息的 ack。连接上可能穿插 node_list / heartbeat / 离线托管 msg 等无关帧，
                    // 不能把第一帧就当成应答（旧实现会把 node_list 误判成“对方拒绝”）。
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
                    let mut outcome: Option<Result<(), String>> = None;
                    loop {
                        let left = deadline.saturating_duration_since(std::time::Instant::now());
                        if left.is_zero() { break; }
                        let secs = left.as_secs().max(1);
                        let r = match session.recv_value(secs) {
                            Ok(r) => r,
                            Err(e) => { outcome = Some(Err(e)); break; }
                        };
                        let t = r.get("t").and_then(|x| x.as_str()).unwrap_or("");
                        let p = r.get("p").cloned().unwrap_or(serde_json::Value::Null);
                        match t {
                            "ack" => {
                                let u = p.get("uuid").and_then(|x| x.as_str()).unwrap_or("");
                                if u.is_empty() || u == msg.uuid { outcome = Some(Ok(())); break; }
                            }
                            "sig_fail" | "pow_fail" => {
                                let u = p.get("uuid").and_then(|x| x.as_str()).unwrap_or("");
                                if u == msg.uuid {
                                    let why = p.get("reason").and_then(|x| x.as_str())
                                        .or_else(|| p.get("need_bits").map(|_| "pow_fail")).unwrap_or(t);
                                    outcome = Some(Err(format!("对方拒收（{t}: {why}）")));
                                    break;
                                }
                            }
                            "msg" => { crate::sync::accept_pushed_msg(id, &store, &p); }
                            "node_list" => { crate::sync::handle_node_list(&r, &session.peer, id, home); }
                            "heartbeat" | "heartbeat_ack" => {}
                            _ => {}
                        }
                    }
                    match outcome {
                        Some(Ok(())) => {
                            store.set_state(&msg.uuid, MsgState::Delivered.as_str()).ok();
                            store.add_receipt(&conv, &peer_id, &msg.uuid, "delivered");
                            json_ok(stream, serde_json::json!({"ok": true, "uuid": msg.uuid, "state": "delivered"}));
                        }
                        Some(Err(e)) => {
                            if e.starts_with("recv") || e.starts_with("帧") {
                                store.set_state(&msg.uuid, MsgState::Pending.as_str()).ok();
                                json_ok(stream, serde_json::json!({"ok": true, "uuid": msg.uuid, "state": "queued", "offline": true, "note": "对方暂未确认，已保存并等待双方在线后自动同步"}));
                            } else {
                                store.set_state(&msg.uuid, MsgState::Failed.as_str()).ok();
                                json_ok(stream, serde_json::json!({"ok": false, "error": e}));
                            }
                        }
                        None => {
                            store.set_state(&msg.uuid, MsgState::Pending.as_str()).ok();
                            json_ok(stream, serde_json::json!({"ok": true, "uuid": msg.uuid, "state": "queued", "offline": true, "note": "等待对方确认超时，已保存并等待双方在线后自动同步"}));
                        }
                    }
                }
                Err(e) => {
                    if !offline_conv.is_empty() {
                        mark_offline_dial_failed(&offline_conv);
                        match queue_friend_message(&store, id, &offline_conv, &text, &thread, expires_at, &font) {
                            Ok(uuid) => {
                                store.log("info", "offline_queued", &format!("conv={} addr={} err={}", offline_conv, cands.join(","), e));
                                json_ok(stream, serde_json::json!({"ok": true, "uuid": uuid, "state": "queued", "offline": true, "note": "对方不在线，消息已保存；双方同时在线后会自动同步"}));
                            }
                            Err(qe) => json_ok(stream, serde_json::json!({"ok": false, "error": qe})),
                        }
                    } else if cands.is_empty() {
                        json_ok(stream, serde_json::json!({
                            "ok": false,
                            "error": format!("不知道 {} 的地址：先加好友，或直接填 ip:端口", if to_key.is_empty() { &conv_key } else { &to_key })
                        }));
                    } else {
                        json_ok(stream, serde_json::json!({"ok": false, "error": e}));
                    }
                }
            }
        }
        ("POST", "/api/file") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let to = jstr(Some(&v), "to");
            let path = jstr(Some(&v), "path");
            let days = v.get("expire_days").and_then(|x| x.as_i64()).unwrap_or(0);
            match crate::file::send_file_ex(&to, id, &store, "file", &path, days, false) {
                Ok((uuid, state)) => json_ok(
                    stream,
                    serde_json::json!({"ok": true, "uuid": uuid, "state": state}),
                ),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/file/get") => {
            let name = query.split('&').find_map(|kv| kv.strip_prefix("name=")).map(|x| url_decode(x)).unwrap_or_default();
            match find_local_file(home, &name) {
                Some(p) => match std::fs::read(&p) {
                    Ok(data) => respond(stream, "200 OK", media_mime(&name), &data),
                    Err(e) => respond(stream, "500 ERR", "text/plain", format!("读取失败: {e}").as_bytes()),
                },
                None => respond(stream, "404 Not Found", "text/plain; charset=utf-8", "文件不存在".as_bytes()),
            }
        }
        // 统一媒体/文件发送入口：桌面/安卓原生界面传本地 path；群聊会分发给所有在线成员
        ("POST", "/api/file/send") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mut key = jstr(Some(&v), "to");
            if key.is_empty() { key = jstr(Some(&v), "conv"); }
            let conv = if jstr(Some(&v), "conv").is_empty() { key.clone() } else { jstr(Some(&v), "conv") };
            let mut path = jstr(Some(&v), "path");
            if path.is_empty() {
                let stored = jstr(Some(&v), "stored");
                if let Some(p) = find_local_file(home, &stored) {
                    path = p.to_string_lossy().to_string();
                }
            }
            let days = v.get("expire_days").and_then(|x| x.as_i64()).unwrap_or(7);
            let preview = v.get("preview").and_then(|x| x.as_bool()).unwrap_or(false);
            if path.is_empty() || !std::path::Path::new(&path).is_file() {
                json_ok(stream, serde_json::json!({"ok": false, "error": format!("本地文件不存在：{path}")}));
                return;
            }
            // 大文件预警：超过用户自己设置的阈值（MB）时，没带 confirm=true 就先要一次确认
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let limit_mb = store.config_get("large_file_mb").and_then(|x| x.trim().parse::<u64>().ok()).unwrap_or(100);
            let confirmed = v.get("confirm").and_then(|x| x.as_bool()).unwrap_or(false);
            if limit_mb > 0 && size > limit_mb * 1024 * 1024 && !confirmed {
                json_ok(stream, serde_json::json!({
                    "ok": false, "need_confirm": true, "size": size, "limit_mb": limit_mb,
                    "error": format!("这个文件 {} MB，超过你设置的大文件预警阈值 {} MB，确认后再发", size / 1048576, limit_mb)
                }));
                return;
            }
            let target = if store.groups().iter().any(|g| g.id == key) { key } else { conv };
            if store.groups().iter().any(|g| g.id == target) {
                let fname = std::path::Path::new(&path).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                if let Some(reason) = group_rule_block(&store, &target, &id.peer_id(), "", "file", Some(&fname)) {
                    json_ok(stream, serde_json::json!({"ok": false, "error": reason, "rule_blocked": true}));
                    return;
                }
            }
            let res = send_file_to_conv(&store, id, home, &target, &path, days, preview);
            json_ok(stream, res);
        }
        // 网页/安卓网页端上传媒体（原始二进制 body + ?conv=&name=），落盘后按加密文件通道发给好友或群
        ("POST", "/api/file/upload") => {
            let name = query.split('&').find_map(|kv| kv.strip_prefix("name=")).map(|x| url_decode(x)).unwrap_or_else(|| "upload.bin".into());
            let name = name.replace(['/', '\\', ':'], "_");
            let conv = query.split('&').find_map(|kv| kv.strip_prefix("conv=")).map(|x| url_decode(x)).unwrap_or_default();
            if conv.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "缺少 conv（好友或群 ID）"}));
                return;
            }
            if store.groups().iter().any(|g| g.id == conv) {
                if let Some(reason) = group_rule_block(&store, &conv, &id.peer_id(), "", "file", Some(&name)) {
                    json_ok(stream, serde_json::json!({"ok": false, "error": reason, "rule_blocked": true}));
                    return;
                }
            }
            let dir = crate::file::files_dir(home).join(".upload");
            let _ = std::fs::create_dir_all(&dir);
            let tmp = dir.join(format!("{}_{}", crate::now(), name));
            if let Err(e) = std::fs::write(&tmp, &body) {
                json_ok(stream, serde_json::json!({"ok": false, "error": format!("保存上传文件失败: {e}")}));
                return;
            }
            let sp = tmp.to_string_lossy().to_string();
            let preview = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("preview="))
                .map(|x| x == "1" || x == "true")
                .unwrap_or(false);
            let mut res = send_file_to_conv(&store, id, home, &conv, &sp, 7, preview);
            if let Some(o) = res.as_object_mut() { o.insert("name".into(), serde_json::json!(name)); }
            json_ok(stream, res);
        }
        // 本地文件库（收发过的文件 / 已共享文件），供「文件」页与发送复用
        ("GET", "/api/files") => {
            let mut list: Vec<serde_json::Value> = Vec::new();
            for (dir, is_prev) in [(crate::file::files_dir(home), false), (crate::file::preview_dir(home), true)] {
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for e in rd.flatten() {
                        let path = e.path();
                        if !path.is_file() { continue; }
                        let stored = e.file_name().to_string_lossy().to_string();
                        let meta = e.metadata().ok();
                        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                        let mtime = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
                        let display = stored.split_once('_').map(|(_, n)| n.to_string()).unwrap_or_else(|| stored.clone());
                        list.push(serde_json::json!({
                            "stored": stored, "name": display, "size": size, "mtime": mtime,
                            "url": format!("/api/file/get?name={}", url_encode(&stored)),
                            "kind": crate::file::kind_of_name(&display),
                            "preview": is_prev,
                        }));
                    }
                }
            }
            list.sort_by(|a, b| b["mtime"].as_i64().unwrap_or(0).cmp(&a["mtime"].as_i64().unwrap_or(0)));
            json_ok(stream, serde_json::json!({"ok": true, "files": list, "dir": crate::file::files_dir(home).to_string_lossy()}));
        }
        // 预览 → 保存到本机文件库（「是的话再保存」）
        ("POST", "/api/file/save") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let name = jstr(Some(&v), "name");
            if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
                json_ok(stream, serde_json::json!({"ok": false, "error": "文件名不合法"}));
                return;
            }
            let src = crate::file::preview_dir(home).join(&name);
            if !src.is_file() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "预览文件不存在（可能已丢弃或已保存）"}));
                return;
            }
            let dst = crate::file::files_dir(home).join(&name);
            match std::fs::rename(&src, &dst).or_else(|_| std::fs::copy(&src, &dst).map(|_| ()).and_then(|()| std::fs::remove_file(&src)).map(|_| ())) {
                Ok(()) => {
                    store.log("info", "file_saved", &name);
                    json_ok(stream, serde_json::json!({"ok": true, "stored": name,
                        "url": format!("/api/file/get?name={}", url_encode(&name))}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("保存失败：{e}")})),
            }
        }
        // 预览文件直接丢弃（「否的话只展示」）
        ("POST", "/api/file/discard") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let name = jstr(Some(&v), "name");
            if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
                json_ok(stream, serde_json::json!({"ok": false, "error": "文件名不合法"}));
                return;
            }
            let src = crate::file::preview_dir(home).join(&name);
            match std::fs::remove_file(&src) {
                Ok(()) => {
                    store.log("info", "file_discarded", &name);
                    json_ok(stream, serde_json::json!({"ok": true}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("丢弃失败：{e}")})),
            }
        }
        ("POST", "/api/file/delete") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let name = jstr(Some(&v), "name");
            match find_local_file(home, &name) {
                Some(p) => match std::fs::remove_file(&p) {
                    Ok(()) => json_ok(stream, serde_json::json!({"ok": true})),
                    Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e.to_string()})),
                },
                None => json_ok(stream, serde_json::json!({"ok": false, "error": "文件不存在"})),
            }
        }
        // 用系统默认外部程序打开图片/视频/文件（桌面端）
        ("POST", "/api/file/open") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let name = jstr(Some(&v), "name");
            match find_local_file(home, &name) {
                Some(p) => match crate::call::open_external(&p) {
                    Ok(()) => json_ok(stream, serde_json::json!({"ok": true, "path": p.to_string_lossy()})),
                    Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("外部程序打开失败: {e}")})),
                },
                None => json_ok(stream, serde_json::json!({"ok": false, "error": "文件不存在"})),
            }
        }
        // 语音/视频通话 + 观看对方屏幕 + 摄像头（全屏）：媒体流走已加密 link，采集/播放交给外部程序（可配置命令）
        ("POST", "/api/call") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let media = { let m = jstr(Some(&v), "media"); if m.is_empty() { "audio".into() } else { m } };
            if !matches!(media.as_str(), "audio" | "video" | "screen" | "camera") {
                json_ok(stream, serde_json::json!({"ok": false, "error": "不支持的媒体类型（可用 audio / video / screen / camera）"}));
                return;
            }
            let mut key = jstr(Some(&v), "to");
            if key.is_empty() { key = jstr(Some(&v), "conv"); }
            let to = match resolve_addr(&store, home, &key) {
                Some(a) => a,
                None if key.contains(':') => key.clone(),
                None => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("找不到 {key} 的地址")})); return; }
            };
            // 自定义命令（请求参数 > 设置项）优先；没有就用内置的自动探测命令
            let explicit = jstr(Some(&v), "input_cmd");
            let cfg_key = if media == "screen" { "screen_capture" } else if media == "camera" || media == "video" { "camera_capture" } else { "call_capture" };
            let custom = if !explicit.is_empty() { explicit } else { store.config_get(cfg_key).filter(|c| !c.trim().is_empty()).unwrap_or_default() };
            let input_is_custom = !custom.is_empty();
            let (input, note) = if custom.is_empty() {
                let sp = crate::call::capture_spec(&media);
                (sp.cmd, sp.note)
            } else {
                (custom.clone(), String::new())
            };
            // 先检查本机采集程序是否存在，缺 ffmpeg 时立刻给明确提示，而不是“发起”后无声失败
            if let Err(e) = crate::call::check_cmd(&input) {
                json_ok(stream, serde_json::json!({"ok": false, "error": e, "need": "ffmpeg"}));
                return;
            }
            crate::call::set_status(false, &media, "dial", &to, "");
            let id2 = id.clone();
            let home2 = home.to_path_buf();
            let media2 = media.clone();
            let input_show = input.clone();
            let input_for_thread = input.clone();
            let _ = std::thread::Builder::new().name("fxqe-call".into()).stack_size(32 * 1024 * 1024).spawn(move || {
                if let Ok(st2) = Store::open(&home2.join("fxqe.db")) {
                    st2.log("info", "call_dial", &format!("to={to} media={media2}"));
                    let custom_arg = if input_is_custom { Some(input_for_thread.as_str()) } else { None };
                    match crate::call::run_call(&to, &id2, &media2, custom_arg) {
                        Ok(msg) => { crate::call::set_status(false, &media2, "dial", &to, ""); st2.log("info", "call_done", &msg); }
                        Err(e) => { crate::call::set_status(false, &media2, "dial", &to, &e); st2.log("error", "call_fail", &e); }
                    }
                }
            });
            json_ok(stream, serde_json::json!({"ok": true, "state": "dialing", "media": media, "capture": input_show, "note": note, "fullscreen": media != "audio"}));
        }
        ("GET", "/api/call/status") => json_ok(stream, crate::call::status_json()),
        // 挂断：本机拦截 + 通知对端停止播放
        ("POST", "/api/call/hangup") => {
            match crate::call::hangup(id) {
                Ok(msg) => json_ok(stream, serde_json::json!({"ok": true, "message": msg})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        // 本机可用的摄像头 / 麦克风探测（给界面“设备”提示用）
        ("GET", "/api/call/devices") => json_ok(stream, serde_json::json!({
            "ok": true, "camera": crate::call::camera_device(), "mic": crate::call::mic_device(),
            "ffmpeg": crate::call::check_cmd("ffmpeg").is_ok(),
        })),
        // 通话工具（内置/已下载的 FFmpeg）：状态查询 + 一键安装
        ("GET", "/api/call/ffmpeg") => {
            let mut st = crate::call::tools_json();
            let ins = crate::call::install_state_json();
            if let Some(o) = st.as_object_mut() { o.insert("install".into(), ins); o.insert("ok".into(), serde_json::json!(true)); }
            json_ok(stream, st);
        }
        ("POST", "/api/call/ffmpeg/install") => {
            match crate::call::start_ffmpeg_install(home) {
                Ok(()) => json_ok(stream, serde_json::json!({"ok": true, "started": true})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/sync") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let addr = jstr(Some(&v), "addr");
            // 不传地址就同步所有已知联系人 + 手动中继，别拿空串去连
            let addrs = if addr.is_empty() {
                sync::addresses_from_config(&store)
            } else {
                vec![addr]
            };
            if addrs.is_empty() {
                json_ok(stream, serde_json::json!({"ok": true, "results": [], "note": "还没有可同步的地址"}));
                return;
            }
            let outcomes = sync::startup_sync(id, &store, &addrs);
            let list: Vec<serde_json::Value> = outcomes
                .iter()
                .map(|o| {
                    serde_json::json!({
                        "addr": o.addr, "ok": o.ok, "rtt_ms": o.rtt_ms, "peer_id": o.peer_id,
                        "groups": o.groups_pulled, "msgs": o.msgs_pulled, "pushed": o.msgs_pushed,
                        "error": o.error
                    })
                })
                .collect();
            json_ok(stream, serde_json::json!({"ok": true, "results": list}));
        }
        ("POST", "/api/probe") => {
            let results: Vec<serde_json::Value> = crate::easytier::probe_all(1200)
                .into_iter()
                .map(|r| {
                    serde_json::json!({
                        "name": r.name, "url": r.url, "source": r.source,
                        "reachable": r.reachable, "rtt_ms": r.rtt_ms, "note": r.note
                    })
                })
                .collect();
            json_ok(stream, serde_json::json!({"ok": true, "nodes": results}));
        }
        ("POST", "/api/group/send") => {
            // 群消息统一入口：一条消息只签一次、只挖一次 PoW，写入本地后进中继队列，
            // 由中继线程按 TTL 批量转发给所有已知节点（成员在线与否都能收到）。
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let gid = jstr(Some(&v), "group");
            let text = jstr(Some(&v), "text");
            if gid.is_empty() || text.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "缺少群或内容"}));
                return;
            }
            if !store.groups().iter().any(|g| g.id == gid) {
                json_ok(stream, serde_json::json!({"ok": false, "error": "不在这个群里"}));
                return;
            }
            if store.member_muted(&gid, &id.peer_id()) {
                json_ok(stream, serde_json::json!({"ok": false, "error": "你在这个群里被禁言了，说不出话"}));
                return;
            }
            if let Some(reason) = group_rule_block(&store, &gid, &id.peer_id(), &text, "text", None) {
                json_ok(stream, serde_json::json!({"ok": false, "error": reason, "rule_blocked": true}));
                return;
            }
            // 群正文端到端加密：只有拿得到 content_key 的成员能解开，中继/离线托管只看到密文
            let stored_text = match crate::simplex::encrypt_group_text(&store.group_content_key(&gid), &gid, &text) {
                Ok(b) => b,
                Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": e})); return; }
            };
            let seq = store.conv_cursor(&gid) + 1;
            let thread = jstr(Some(&v), "thread");
            let ttl = v.get("ttl").and_then(|x| x.as_i64()).unwrap_or(0).clamp(0, 7 * 86400);
            let expires_at = if ttl > 0 { crate::now() + ttl } else { 0 };
            let font = clean_font(&jstr(Some(&v), "font"));
            let msg = SignedMessage::create_meta_font(id, &gid, &stored_text, "text", seq, &thread, expires_at, &font);
            store
                .insert_message_at(
                    &msg.uuid, &gid, &msg.sender, &msg.sender_public, msg.seq, &msg.body.kind,
                    &serde_json::to_string(&msg.body).unwrap_or_default(), &msg.signature,
                    MsgState::Pending.as_str(), Some(msg.ts), msg.hlc.as_deref(),
                )
                .ok();
            if let Some(p) = &msg.pow {
                store.set_message_pow(&msg.uuid, &p.to_db());
            }
            store.set_state(&msg.uuid, MsgState::Delivered.as_str()).ok();
            crate::relay::enqueue_local(&msg);
            // 离线托管（借鉴 Cwtch 的群宿主）：群主/群成员本地也为其他成员留一份，
            // 等他们上线连到我时由 serve_session 直接投递
            if let Ok(sealed) = serde_json::to_string(&msg) {
                for m in store.members(&gid) {
                    if m.peer_id != id.peer_id() && m.peer_id != msg.sender {
                        store.offline_archive_put(&m.peer_id, &msg.uuid, &gid, &sealed);
                    }
                }
            }
            json_ok(stream, serde_json::json!({"ok": true, "uuid": msg.uuid, "state": "queued"}));
        }
        ("POST", "/api/group") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let gid = jstr(Some(&v), "id");
            let name = jstr(Some(&v), "name");
            let mode = {
                let m = jstr(Some(&v), "mode");
                if m.is_empty() { "A".to_string() } else { m }
            };
            // 不给 ID 就让本机生成一个，省得用户自己想
            let gid = if gid.is_empty() {
                format!("g-{:08x}", rand::random::<u32>())
            } else {
                gid
            };
            // 群号（QQ 式群账号）：可自填 5-12 位数字，留空自动生成 9 位数字
            let want_number = jstr(Some(&v), "number").trim().to_string();
            let number = if want_number.is_empty() {
                gen_group_number(&store, &gid)
            } else {
                if !valid_group_number(&want_number) {
                    json_ok(stream, serde_json::json!({"ok": false, "error": "群号只能是 5-12 位数字，且不能以 0 开头"}));
                    return;
                }
                if group_numbers(&store, &gid).contains(&want_number) {
                    json_ok(stream, serde_json::json!({"ok": false, "error": "这个群号已被本机另一个群使用，换一个"}));
                    return;
                }
                want_number
            };
            let name = if name.is_empty() {
                format!("群 {}", &gid[gid.len().saturating_sub(4)..])
            } else {
                name
            };
            let version = store
                .groups()
                .into_iter()
                .find(|g| g.id == gid)
                .map(|g| g.version + 1)
                .unwrap_or(1);
            let meta = crate::group::GroupMeta {
                id: gid.clone(),
                name: name.clone(),
                owner: id.public_hex(),
                version,
                ts: crate::now(),
                mode: mode.clone(),
                admins: vec![],
                sensitive_words: vec![],
                revoke_clock: "member_delivery".into(),
                admin_editable: vec!["name".into(), "notice".into(), "rules".into()],
                notice: String::new(), rules: Default::default(), number: number.clone(),
            };
            let signature = id.sign_canonical(&meta);
            store
                .upsert_group(&crate::store::GroupRow {
                    id: gid.clone(),
                    name: Some(name.clone()),
                    owner_pub: meta.owner.clone(),
                    version,
                    ts: meta.ts,
                    mode: mode.clone(),
                    meta_json: serde_json::to_string(&meta).unwrap_or_default(),
                    signature,
                })
                .ok();
            // 群主自己也要在成员表里，否则禁言列表里看不到自己
            let my_addr = store.config_get("listen_addr").unwrap_or_default();
            store.add_member(
                &gid,
                &crate::store::MemberRow {
                    peer_id: id.peer_id(),
                    public_key: id.public_hex(),
                    title: Some(store.config_get("nickname").unwrap_or_else(|| "群主".into())),
                    role: "owner".into(),
                    addr: if my_addr.is_empty() { None } else { Some(my_addr.clone()) },
                },
            );
            // 借鉴 SimpleX：给这个群生成 content_key，并给已知 X448 公钥的好友各包一份
            let gkey = crate::simplex::new_group_key_hex();
            store.set_group_content_key(&gid, &gkey);
            crate::simplex::distribute_group_key(&store, id, &gid);
            store.log("info", "group_create_ui", &format!("{gid} v{version}"));
            json_ok(stream, serde_json::json!({
                "ok": true, "id": gid, "number": number, "name": name, "version": version, "mode": mode,
                "qr": format!("fxqe://group/{gid}?addr={my_addr}")
            }));
        }
        ("GET", "/api/messages") => {
            // 不再每次轮询都执行 DELETE：查询本身已过滤 expires_at，物理清理交给每 30 秒的后台 GC 线程，
            // 避免每 4 秒一次界面刷新与自动同步写入争抢 SQLite 写锁。
            let conv = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("conv="))
                .map(|x| url_decode(x))
                .unwrap_or_default();
            let thread = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("thread="))
                .map(|x| url_decode(x))
                .unwrap_or_default();
            let rows = if thread.is_empty() {
                store.messages_recent(&conv, 200)
            } else {
                store.thread_messages(&conv, &thread, 300)
            };
            let list: Vec<serde_json::Value> = rows
                .into_iter()
                .map(|(uuid, body, _sig, sender, _pub, seq, ts, state)| {
                    let (raw, kind, thread, expires_at, font) = match serde_json::from_str::<crate::proto::MessageBody>(&body) {
                        Ok(b) => (b.text, if b.kind.is_empty() { "text".to_string() } else { b.kind }, b.thread, b.expires_at, b.font),
                        Err(_) => (String::new(), "text".to_string(), String::new(), 0i64, String::new()),
                    };
                    let is_group = store.groups().iter().any(|g| g.id == conv);
                    let (text, encrypted) = if kind == "file" {
                        (raw.clone(), false)
                    } else if is_group {
                        let t = crate::simplex::display_group_text(&store.group_content_key(&conv), &conv, &raw);
                        let e = raw.starts_with(crate::simplex::GROUP_TEXT_PREFIX);
                        (t, e)
                    } else if raw.starts_with(crate::doubleratchet::PREFIX) {
                        let dec = store.plain_cache_get(id, &uuid).or_else(|| crate::doubleratchet::decrypt_message(&store, id, &conv, &raw));
                        if let Some(p) = &dec { store.plain_cache_put(id, &uuid, p); }
                        (dec.unwrap_or_else(|| "[加密消息：缺少会话密钥或内容被篡改]".into()), true)
                    } else if raw.starts_with("qr1:") {
                        // 旧版简易棘轮已彻底下线：不再尝试解密，仅给出历史占位
                        ("[旧版加密消息：旧版简易棘轮已下线，无法解密]".into(), true)
                    } else {
                        (raw.clone(), false)
                    };
                    let mut item = serde_json::json!({"uuid": uuid, "seq": seq, "ts": ts, "sender": sender, "text": text, "encrypted": encrypted, "kind": kind, "thread": thread, "expires_at": expires_at, "state": state, "font": font});
                    if kind == "file" {
                        let safe = raw.replace(['/', '\\', ':'], "_");
                        let base = uuid.strip_suffix("-m").unwrap_or(&uuid);
                        let stored = format!("{}_{}", base, safe);
                        item["file"] = serde_json::json!(stored);
                        item["name"] = serde_json::json!(raw);
                        item["url"] = serde_json::json!(format!("/api/file/get?name={}", stored));
                        // 只预览没保存：frontend 显示「保存到本地 / 丢弃」
                        let in_prev = crate::file::preview_dir(home).join(&stored).is_file();
                        let in_lib = crate::file::files_dir(home).join(&stored).is_file();
                        item["preview"] = serde_json::json!(in_prev && !in_lib);
                        // 两边都没有：被丢弃或还没收到，前端只做提示，不给无效的保存按钮
                        item["missing"] = serde_json::json!(!in_prev && !in_lib);
                    }
                    item
                })
                .collect();
            let _ = store.mark_read(&conv);
            // 3.3.1：这个会话共用的气泡皮肤（对方设过就跟着对方显示）
            let bubble = conv_bubble_api(&store, home, &conv);
            json_ok(stream, serde_json::json!({"ok": true, "messages": list, "bubble": bubble}));
        }
        ("GET", "/api/chats") => {
            // QQ 风格「消息」列表：会话 + 最后一条消息预览 + 时间 + 未读数
            // （过期消息由 messages_recent 的 WHERE 过滤，物理删除由后台 GC 线程负责）
            let me = id.peer_id();
            let mut chats: Vec<serde_json::Value> = Vec::new();
            let mut push_chat = |conv: &str, kind: &str, name: &str, addr: &str, members: usize| {
                let rows = store.messages_recent(conv, 1);
                let Some((uuid, body, _sig, sender, _pub, _seq, ts, state)) = rows.last().cloned() else { return };
                let (raw, k, thr) = match serde_json::from_str::<crate::proto::MessageBody>(&body) {
                    Ok(b) => (b.text, if b.kind.is_empty() { "text".to_string() } else { b.kind }, b.thread),
                    Err(_) => (String::new(), "text".to_string(), String::new()),
                };
                let text = if k == "file" {
                    format!("[文件] {raw}")
                } else if kind == "group" {
                    crate::simplex::display_group_text(&store.group_content_key(conv), conv, &raw)
                } else if raw.starts_with(crate::doubleratchet::PREFIX) {
                    store.plain_cache_get(id, &uuid).or_else(|| crate::doubleratchet::decrypt_message(&store, id, conv, &raw))
                        .unwrap_or_else(|| "[加密消息]".into())
                } else if raw.starts_with("qr1:") {
                    "[旧版加密消息：已下线]".into()
                } else { raw };
                let unread = store.unread_count(conv, &me);
                let preview = if thr.is_empty() { text } else { format!("↪ {text}") };
                chats.push(serde_json::json!({
                    "conv": conv, "type": kind, "name": name, "addr": addr, "members": members,
                    "last": preview.chars().take(80).collect::<String>(), "last_from": sender,
                    "last_ts": ts, "unread": unread,
                    "last_mine": sender == me, "last_state": state,
                }));
            };
            for c in store.contacts().unwrap_or_default() {
                let name = c.name.clone().unwrap_or_else(|| c.peer_id.chars().take(8).collect());
                push_chat(&c.peer_id, "friend", &name, c.addr.as_deref().unwrap_or(""), 0);
            }
            for g in store.groups() {
                let name = g.name.clone().unwrap_or_else(|| g.id.clone());
                let n = store.members(&g.id).len();
                push_chat(&g.id, "group", &name, "", n);
            }
            chats.sort_by(|a, b| b["last_ts"].as_i64().unwrap_or(0).cmp(&a["last_ts"].as_i64().unwrap_or(0)));
            json_ok(stream, serde_json::json!({"ok": true, "chats": chats}));
        }
        ("POST", "/api/read") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let conv = jstr(Some(&v), "conv");
            if !conv.is_empty() { let _ = store.mark_read(&conv); }
            json_ok(stream, serde_json::json!({"ok": true}));
        }
        ("POST", "/api/profile") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let name = jstr(Some(&v), "name").trim().to_string();
            if name.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "昵称不能为空"}));
                return;
            }
            if name.chars().count() > 24 {
                json_ok(stream, serde_json::json!({"ok": false, "error": "昵称最多 24 个字"}));
                return;
            }
            store.config_set("nickname", &name).ok();
            store.log("info", "nickname_set", &name);
            push_profile_to_friends(&store, id, home);
            let has_avatar = crate::profile::load_avatar(home, None).is_some();
            json_ok(stream, serde_json::json!({"ok": true, "name": name, "has_avatar": has_avatar}));
        }
        ("POST", "/api/avatar") => {
            // 设置自己的头像：原始 BMP 字节（网页端用 canvas 缩成 64×64 后上传）；Windows 上也支持直接上传 PNG/JPG 自动转换
            let normalized = match avatar_normalize_upload(home, &query, &body) {
                Ok(b) => b,
                Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": e})); return; }
            };
            match crate::profile::save_avatar(home, None, &normalized) {
                Ok(info) => {
                    let hash = crate::profile::hash_hex(&normalized);
                    store.config_set("avatar_hash", &hash[..16]).ok();
                    store.log("info", "avatar_set", &format!("{}x{} {}KB", info.width, info.height, normalized.len() / 1024));
                    push_profile_to_friends(&store, id, home);
                    json_ok(stream, serde_json::json!({"ok": true, "hash": hash[..16].to_string(),
                        "width": info.width, "height": info.height, "size": normalized.len(), "note": "头像已更新；在线好友会收到新头像，窗口/任务栏图标也会跟着变"}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/avatar/clear") => {
            crate::profile::delete_remote_avatar(home, "me");
            let _ = std::fs::remove_file(home.join("avatar.bmp"));
            let _ = store.config_del("avatar_hash");
            store.log("info", "avatar_clear", "");
            push_profile_to_friends(&store, id, home);
            json_ok(stream, serde_json::json!({"ok": true, "note": "已恢复默认头像"}));
        }
        ("GET", "/api/avatar") => {
            let qv = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(url_decode).unwrap_or_default();
            let peer = qv("peer");
            let is_me = qv("me") == "1" || peer.is_empty();
            let data = if is_me { crate::profile::load_avatar(home, None) } else { crate::profile::load_avatar(home, Some(&peer)) };
            match data {
                Some(b) => respond(stream, "200 OK", "image/bmp", &b),
                None => respond(stream, "404 Not Found", "text/plain; charset=utf-8", "还没有设置头像".as_bytes()),
            }
        }
        // ===== 3.3.1 外部字体文件导入（存本机数据目录 fonts/，不发给对方） =====
        ("GET", "/api/fonts") => {
            json_ok(stream, serde_json::json!({"ok": true, "fonts": fonts_list(home)}));
        }
        ("POST", "/api/fonts/upload") => {
            let raw_name = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("name="))
                .map(url_decode)
                .unwrap_or_default();
            let raw_name = raw_name.replace(['/', '\\', ':'], "_");
            let ext = raw_name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            if !["ttf", "otf", "woff", "woff2"].contains(&ext.as_str()) {
                json_ok(stream, serde_json::json!({"ok": false, "error": "只支持导入 .ttf / .otf / .woff / .woff2 字体文件"}));
                return;
            }
            if body.is_empty() || body.len() < 256 {
                json_ok(stream, serde_json::json!({"ok": false, "error": "字体文件是空的或已损坏"}));
                return;
            }
            let mut disp: String = raw_name.chars().take(60).collect();
            if disp.is_empty() { disp = "导入字体".into(); }
            let id = format!("f{:08x}", rand::random::<u32>());
            let dir = fonts_dir(&home);
            if std::fs::create_dir_all(&dir).is_err() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "无法创建字体目录"}));
                return;
            }
            let file_name = format!("{id}.{ext}");
            if let Err(e) = std::fs::write(dir.join(&file_name), &body) {
                json_ok(stream, serde_json::json!({"ok": false, "error": format!("保存字体失败：{e}")}));
                return;
            }
            let meta = serde_json::json!({
                "id": id, "name": disp, "ext": ext, "file": file_name,
                "size": body.len(), "ts": crate::now()
            });
            let _ = std::fs::write(dir.join(format!("{id}.json")), meta.to_string());
            store.log("info", "font_import", &format!("{id} {}KB {disp}", body.len() / 1024));
            json_ok(stream, serde_json::json!({"ok": true, "font": meta}));
        }
        ("GET", "/api/fonts/file") => {
            let qv = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(url_decode).unwrap_or_default();
            let id = clean_font_id(&qv("id"));
            let hit = fonts_list(&home).into_iter().find(|v| v.get("id").and_then(|x| x.as_str()) == Some(id.as_str()));
            let Some(v) = hit else {
                respond(stream, "404 Not Found", "text/plain; charset=utf-8", "字体不存在".as_bytes());
                return;
            };
            let ext = v.get("ext").and_then(|x| x.as_str()).unwrap_or("ttf");
            let mime = match ext {
                "otf" => "font/otf",
                "woff" => "font/woff",
                "woff2" => "font/woff2",
                _ => "font/ttf",
            };
            match std::fs::read(fonts_dir(&home).join(format!("{id}.{ext}"))) {
                Ok(data) => respond(stream, "200 OK", mime, &data),
                Err(_) => respond(stream, "404 Not Found", "text/plain; charset=utf-8", "字体文件丢失".as_bytes()),
            }
        }
        // 对方缺这个字体时，主动去他那把字体文件取回来（P2P，取回后本机可直接显示同款）
        ("POST", "/api/font/request") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let key = jstr(Some(&v), "font");
            let peer = jstr(Some(&v), "peer");
            let fid: String = key
                .trim()
                .trim_start_matches("ext_")
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(24)
                .collect();
            if fid.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "字体标识不合法"}));
                return;
            }
            if fonts_list(home).iter().any(|f| f.get("id").and_then(|x| x.as_str()) == Some(fid.as_str())) {
                json_ok(stream, serde_json::json!({"ok": true, "already": true, "id": fid}));
                return;
            }
            // 找对方的地址：好友表 → 群成员表
            let addr = resolve_addr(&store, home, &peer).or_else(|| {
                store
                    .groups()
                    .into_iter()
                    .find_map(|g| store.members(&g.id).into_iter().find(|m| m.peer_id == peer).and_then(|m| m.addr))
            });
            let Some(addr) = addr else {
                json_ok(stream, serde_json::json!({"ok": false, "error": "对方当前没有可用地址（需要对方在线且已加好友/同群）"}));
                return;
            };
            let mut sess = match link::dial(&addr, id) {
                Ok(s) => s,
                Err(e) => {
                    json_ok(stream, serde_json::json!({"ok": false, "error": format!("连不上对方：{e}")}));
                    return;
                }
            };
            if sess.send_value(&frame("font_get", serde_json::json!({"id": fid}))).is_err() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "请求字体失败"}));
                return;
            }
            for _ in 0..3 {
                let Ok(r) = sess.recv_value(20) else { break };
                if crate::proto::frame_kind(&r) != Some("font_data") {
                    continue;
                }
                let Some(p) = crate::proto::frame_payload(&r) else { break };
                if !p.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                    json_ok(stream, serde_json::json!({"ok": false, "error": "对方那里没有这个字体文件"}));
                    return;
                }
                let ext = p.get("ext").and_then(|x| x.as_str()).unwrap_or("ttf").to_ascii_lowercase();
                let ext = if ["ttf", "otf", "woff", "woff2"].contains(&ext.as_str()) { ext } else { "ttf".into() };
                let Some(bytes) = p.get("data").and_then(|x| x.as_str()).and_then(crate::file::b64_decode) else {
                    json_ok(stream, serde_json::json!({"ok": false, "error": "字体数据损坏"}));
                    return;
                };
                let dir = fonts_dir(&home);
                if std::fs::create_dir_all(&dir).is_err() {
                    json_ok(stream, serde_json::json!({"ok": false, "error": "无法创建字体目录"}));
                    return;
                }
                let name = p.get("name").and_then(|x| x.as_str()).unwrap_or("对方字体");
                let name: String = name.chars().take(60).collect();
                if std::fs::write(dir.join(format!("{fid}.{ext}")), &bytes).is_err() {
                    json_ok(stream, serde_json::json!({"ok": false, "error": "保存字体失败"}));
                    return;
                }
                let meta = serde_json::json!({
                    "id": fid, "name": name, "ext": ext, "file": format!("{fid}.{ext}"),
                    "size": bytes.len(), "ts": crate::now(), "from": peer
                });
                let _ = std::fs::write(dir.join(format!("{fid}.json")), meta.to_string());
                store.log("info", "font_recv", &format!("{fid} {}KB from {peer}", bytes.len() / 1024));
                json_ok(stream, serde_json::json!({"ok": true, "font": meta}));
                return;
            }
            json_ok(stream, serde_json::json!({"ok": false, "error": "对方没有响应字体请求"}));
        }
        ("POST", "/api/fonts/delete") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let id = clean_font_id(&jstr(Some(&v), "id"));
            if id.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "缺少字体 ID"}));
                return;
            }
            let dir = fonts_dir(&home);
            for ext in ["ttf", "otf", "woff", "woff2", "json"] {
                let _ = std::fs::remove_file(dir.join(format!("{id}.{ext}")));
            }
            store.log("info", "font_delete", &id);
            json_ok(stream, serde_json::json!({"ok": true}));
        }
        // ===== 3.3.1 气泡壁纸（聊天背景）传输 =====
        ("POST", "/api/bubble/upload") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let data = jstr(Some(&v), "data");
            if data.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "缺少图片数据"}));
                return;
            }
            match save_bubble_image(home, &data, &jstr(Some(&v), "ext")) {
                Ok((bid, ext, size)) => {
                    store.log("info", "bubble_upload", &format!("{bid} {}KB", size / 1024));
                    json_ok(stream, serde_json::json!({"ok": true, "id": bid, "ext": ext, "size": size,
                        "url": format!("/api/bubble/file?id={bid}")}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/bubble/file") => {
            let id = clean_bubble_id(&query.split('&').find_map(|kv| kv.strip_prefix("id=")).map(|x| url_decode(x)).unwrap_or_default());
            let Some(m) = bubble_meta(home, &id) else {
                respond(stream, "404 Not Found", "text/plain; charset=utf-8", "没有这张气泡背景".as_bytes());
                return;
            };
            let ext = m.get("ext").and_then(|x| x.as_str()).unwrap_or("jpg").to_string();
            match std::fs::read(bubbles_dir(home).join(format!("{id}.{ext}"))) {
                Ok(bytes) => respond(stream, "200 OK", media_mime(&format!("x.{ext}")), &bytes),
                Err(_) => respond(stream, "404 Not Found", "text/plain; charset=utf-8", "读取失败".as_bytes()),
            }
        }
        ("GET", "/api/bubble/get") => {
            let conv = query.split('&').find_map(|kv| kv.strip_prefix("conv=")).map(|x| url_decode(x)).unwrap_or_default();
            let conv = conv.as_str();
            json_ok(stream, serde_json::json!({"ok": true, "bubble": conv_bubble_api(&store, home, conv)}));
        }
        ("POST", "/api/bubble/set") => {
            // 设置本会话气泡皮肤：预设只传名字（id），上传图片则先存本机再把 id 发给对方
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let conv = jstr(Some(&v), "conv");
            if conv.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "缺少会话"}));
                return;
            }
            let kind = jstr(Some(&v), "kind");
            let mut payload = serde_json::json!({"conv": conv, "kind": "default", "id": ""});
            if kind == "preset" {
                let id: String = clean_bubble_id(&jstr(Some(&v), "id")).to_lowercase();
                payload = serde_json::json!({"conv": conv, "kind": "preset", "id": id});
            } else if kind == "image" {
                let mut bid = clean_bubble_id(&jstr(Some(&v), "id"));
                if bid.is_empty() || bubble_meta(home, &bid).is_none() {
                    let data = jstr(Some(&v), "data");
                    match save_bubble_image(home, &data, &jstr(Some(&v), "ext")) {
                        Ok((nid, _, _)) => bid = nid,
                        Err(e) => {
                            json_ok(stream, serde_json::json!({"ok": false, "error": e}));
                            return;
                        }
                    }
                }
                let ext = bubble_meta(home, &bid).and_then(|m| m.get("ext").and_then(|x| x.as_str()).map(|x| x.to_string())).unwrap_or_else(|| "jpg".into());
                payload = serde_json::json!({"conv": conv, "kind": "image", "id": bid, "ext": ext});
            }
            store.config_set(&format!("bubble:{conv}"), &payload.to_string()).ok();
            bubble_broadcast(&store, id, home, &conv, payload.clone());
            store.log("info", "bubble_set", &format!("{conv} {}", payload.get("kind").and_then(|x| x.as_str()).unwrap_or("")));
            json_ok(stream, serde_json::json!({"ok": true, "bubble": conv_bubble_api(&store, home, &conv)}));
        }
        ("POST", "/api/bubble/request") => {
            // 对方用了自定义气泡图但我这里没有：连上对方把图片取回来
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let bid = clean_bubble_id(&jstr(Some(&v), "id"));
            let peer = jstr(Some(&v), "peer");
            if bid.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "气泡背景标识不合法"}));
                return;
            }
            if bubble_meta(home, &bid).is_some() {
                json_ok(stream, serde_json::json!({"ok": true, "already": true, "id": bid}));
                return;
            }
            let Some(addr) = resolve_addr(&store, home, &peer) else {
                json_ok(stream, serde_json::json!({"ok": false, "error": "对方当前没有可用地址（需要对方在线）"}));
                return;
            };
            let mut sess = match link::dial(&addr, id) {
                Ok(s) => s,
                Err(e) => {
                    json_ok(stream, serde_json::json!({"ok": false, "error": format!("连不上对方：{e}")}));
                    return;
                }
            };
            if sess.send_value(&frame("bubble_get", serde_json::json!({"id": bid}))).is_err() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "请求气泡背景失败"}));
                return;
            }
            for _ in 0..3 {
                let Ok(r) = sess.recv_value(20) else { break };
                if crate::proto::frame_kind(&r) != Some("bubble_data") {
                    continue;
                }
                let Some(p) = crate::proto::frame_payload(&r) else { break };
                if !p.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                    json_ok(stream, serde_json::json!({"ok": false, "error": "对方那里没有这张气泡背景"}));
                    return;
                }
                let ext = p.get("ext").and_then(|x| x.as_str()).unwrap_or("jpg").to_ascii_lowercase();
                let ext = if ["png", "jpg", "jpeg", "webp", "gif"].contains(&ext.as_str()) { ext } else { "jpg".into() };
                let Some(bytes) = p.get("data").and_then(|x| x.as_str()).and_then(crate::file::b64_decode) else {
                    json_ok(stream, serde_json::json!({"ok": false, "error": "图片数据损坏"}));
                    return;
                };
                let dir = bubbles_dir(home);
                if std::fs::create_dir_all(&dir).is_err() {
                    json_ok(stream, serde_json::json!({"ok": false, "error": "无法创建气泡背景目录"}));
                    return;
                }
                if std::fs::write(dir.join(format!("{bid}.{ext}")), &bytes).is_err() {
                    json_ok(stream, serde_json::json!({"ok": false, "error": "保存气泡背景失败"}));
                    return;
                }
                let meta = serde_json::json!({"id": bid, "ext": ext, "size": bytes.len(), "ts": crate::now(), "from": peer});
                let _ = std::fs::write(dir.join(format!("{bid}.json")), meta.to_string());
                store.log("info", "bubble_recv", &format!("{bid} {}KB from {peer}", bytes.len() / 1024));
                json_ok(stream, serde_json::json!({"ok": true, "id": bid, "url": format!("/api/bubble/file?id={bid}")}));
                return;
            }
            json_ok(stream, serde_json::json!({"ok": false, "error": "对方没有响应气泡背景请求"}));
        }
        // ===== 3.3.1 朋友圈 =====
        ("GET", "/api/moments") => {
            let me = id.peer_id();
            let my_name = store.config_get("nickname").unwrap_or_else(|| "我".into());
            let items: Vec<serde_json::Value> = crate::moments::feed(home)
                .into_iter()
                .map(|m| {
                    let mine = m.author == me;
                    let author_name = if mine { my_name.clone() } else { m.author_name.clone() };
                    serde_json::json!({
                        "id": m.id, "author": m.author, "author_name": author_name, "ts": m.ts,
                        "text": m.text, "media": m.media, "likes": m.likes, "likes_count": m.likes.len(),
                        "liked": m.likes.iter().any(|x| x == &me), "mine": mine
                    })
                })
                .collect();
            json_ok(stream, serde_json::json!({"ok": true, "items": items, "me": me, "me_name": my_name}));
        }
        ("POST", "/api/moments/post") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let media: Vec<String> = v
                .get("media")
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default();
            let me = id.peer_id();
            let my_name = store.config_get("nickname").unwrap_or_else(|| "我".into());
            match crate::moments::make(&me, &my_name, &jstr(Some(&v), "text"), media)
                .and_then(|m| crate::moments::add(home, m))
            {
                Ok(m) => {
                    store.log("info", "moment_post", &format!("{} pics={}", m.id, m.media.len()));
                    moment_broadcast_friends(&store, id, home, "moment_new", serde_json::json!({"item": m}));
                    json_ok(stream, serde_json::json!({"ok": true, "item": m}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/moments/like") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mid = jstr(Some(&v), "id");
            let me = id.peer_id();
            match crate::moments::toggle_like(home, &mid, &me) {
                Ok(m) => {
                    moment_broadcast_friends(&store, id, home, "moment_like", serde_json::json!({"id": m.id, "likes": m.likes}));
                    json_ok(stream, serde_json::json!({"ok": true, "item": m}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/moments/delete") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mid = jstr(Some(&v), "id");
            let me = id.peer_id();
            match crate::moments::remove(home, &mid, &me) {
                Ok(m) => {
                    moment_broadcast_friends(&store, id, home, "moment_del", serde_json::json!({"id": m.id}));
                    json_ok(stream, serde_json::json!({"ok": true}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/moments/sync") => {
            // 好友自动同步：逐个好友拉一次他们的动态（离线的好友下次再拉，不阻塞）
            let mut addrs: Vec<String> = Vec::new();
            for c in store.contacts().unwrap_or_default() {
                if let Some(a) = resolve_addr(&store, home, &c.peer_id) {
                    addrs.push(a);
                }
            }
            let mut got = 0usize;
            let mut peers = 0usize;
            for a in addrs {
                let Ok(mut sess) = link::dial(&a, id) else { continue };
                if sess.send_value(&frame("moments_get", serde_json::json!({"since": 0}))).is_err() {
                    continue;
                }
                peers += 1;
                for _ in 0..3 {
                    let Ok(r) = sess.recv_value(20) else { break };
                    if crate::proto::frame_kind(&r) != Some("moments_data") {
                        continue;
                    }
                    let Some(p) = crate::proto::frame_payload(&r) else { break };
                    let items: Vec<crate::moments::Moment> = p
                        .get("items")
                        .cloned()
                        .and_then(|x| serde_json::from_value(x).ok())
                        .unwrap_or_default();
                    if let Ok(n) = crate::moments::merge(home, items) {
                        got += n;
                    }
                    break;
                }
            }
            store.log("info", "moments_sync", &format!("peers={peers} new={got}"));
            json_ok(stream, serde_json::json!({"ok": true, "peers": peers, "new": got}));
        }
        ("POST", "/api/invite/create") => {
            // 一次性邀请码（SimpleX 式）：对方凭邀请码加我，不必先知道/暴露我的永久网络 ID
            let token = store.create_invite();
            let addr = store.config_get("listen_addr").unwrap_or_default();
            let qr = format!("fxqe://invite/{token}?addr={addr}");
            store.log("info", "invite_created", &format!("{}", &token[..8.min(token.len())]));
            json_ok(stream, serde_json::json!({"ok": true, "token": token, "addr": addr, "qr": qr}));
        }
        ("POST", "/api/invite/join") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mut token = jstr(Some(&v), "token").trim().to_string();
            let mut addr = jstr(Some(&v), "addr").trim().to_string();
            let inv = crate::norm_qr(jstr(Some(&v), "invite").trim());
            if inv.starts_with("fxqe://invite/") {
                let rest = inv.trim_start_matches("fxqe://invite/");
                let (t, q) = rest.split_once('?').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((rest.to_string(), String::new()));
                if token.is_empty() { token = t; }
                for kv in q.split('&') {
                    if let Some(a) = kv.strip_prefix("addr=") {
                        if addr.is_empty() { addr = url_decode(a); }
                    }
                }
            } else if token.is_empty() && inv.contains(':') && !inv.contains(' ') {
                let (t, a) = inv.split_once(' ').unwrap_or((inv.as_str(), ""));
                token = t.to_string();
                if addr.is_empty() { addr = a.trim().to_string(); }
            }
            if token.is_empty() || addr.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "需要邀请码和对方地址"}));
                return;
            }
            match link::dial(&addr, id) {
                Ok(mut session) => {
                    let _ = session.send_value(&frame("invite_hello", serde_json::json!({
                        "token": token, "peer_id": id.peer_id(),
                        "name": store.config_get("nickname").unwrap_or_else(|| "我".into()),
                        "addr_hint": store.config_get("listen_addr").unwrap_or_default(),
                        "fp": id.fingerprint(), "wp": crate::simplex::wrap_public_hex(id),
                        "avatar": crate::profile::avatar_b64(home, None).unwrap_or_default()
                    })));
                    match session.recv_value(4) {
                        Ok(r) => {
                            let p = r.get("p").cloned().unwrap_or(serde_json::Value::Null);
                            if p.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                                let pid = p.get("peer_id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let name = p.get("name").and_then(|x| x.as_str()).unwrap_or("对方").to_string();
                                let wp = p.get("wp").and_then(|x| x.as_str()).unwrap_or("");
                                let pub_hex = hex::encode(&session.peer.public_key);
                                if !pid.is_empty() {
                                    store.upsert_contact(&pid, &pub_hex, &addr, Some(&name)).ok();
                                    store.set_contact_pub_sealed(&pid, &id.self_seal(&pub_hex));
                                    store.upsert_public_key(&pub_hex, &pid, Some(&name)).ok();
                                    if !wp.is_empty() { store.set_contact_wrap_pub(&pid, wp); }
                                    if let Some(av) = p.get("avatar").and_then(|x| x.as_str()) {
                                        crate::profile::store_remote_avatar(&store, home, &pid, av);
                                    }
                                }
                                json_ok(stream, serde_json::json!({"ok": true, "peer_id": pid, "name": name}));
                            } else {
                                json_ok(stream, serde_json::json!({"ok": false, "error": p.get("error").and_then(|x| x.as_str()).unwrap_or("邀请码无效")}));
                            }
                        }
                        Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("对方没有回应：{e}")})),
                    }
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("连不上 {addr}：{e}")})),
            }
        }
        ("GET", "/api/lan") => {
            // 本机虚拟局域网状态（脱敏）：自己的局域网 + 加好友时自动收到并加密保存的好友局域网
            crate::lan::ensure_own(&store, id);
            json_ok(stream, crate::lan::public_view(&store, id));
        }
        ("POST", "/api/lan/rename") => {
            // 给「我的虚拟局域网」改名，并尽力通知好友更新其本机保存的显示名
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let new_name = jstr(Some(&v), "name");
            match crate::lan::rename(&store, &new_name) {
                Ok(name) => {
                    store.log("info", "lan_rename", &name);
                    let net = crate::lan::own(&store, id).map(|o| o.network).unwrap_or_default();
                    let me = id.clone();
                    let home2 = home.to_path_buf();
                    let nm2 = name.clone();
                    let contacts = store.contacts().unwrap_or_default();
                    std::thread::spawn(move || {
                        let Ok(st2) = Store::open(&home2.join("fxqe.db")) else { return };
                        for c in contacts {
                            let Some(addr) = resolve_addr(&st2, &home2, &c.peer_id) else { continue };
                            if let Ok(mut sess) = crate::link::dial(&addr, &me) {
                                let _ = sess.send_value(&frame(
                                    "lan_rename",
                                    serde_json::json!({"network": net, "name": nm2}),
                                ));
                            }
                        }
                    });
                    json_ok(stream, serde_json::json!({"ok": true, "name": name, "lan": crate::lan::public_view(&store, id)}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/lan/enable") => {
            // 虚拟局域网开关（EasyTier 在下次启动时拉起/停止）
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let on = v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(!crate::lan::enabled(&store));
            crate::lan::ensure_own(&store, id);
            if let Err(e) = crate::lan::set_enabled(&store, on) {
                json_ok(stream, serde_json::json!({"ok": false, "error": e}));
            } else {
                store.log("info", "settings_saved", &format!("lan_enabled={on}"));
                json_ok(stream, serde_json::json!({"ok": true, "enabled": on, "lan": crate::lan::public_view(&store, id),
                    "note": "虚拟局域网开关已保存；重启 FXQE 后生效（Windows 首次需管理员权限创建虚拟网卡）"}));
            }
        }
        ("POST", "/api/lan/setup") => {
            // 重新设置「我的虚拟局域网」（名称 + 密钥）；密钥只以本机私钥加密形式保存
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let name = jstr(Some(&v), "name");
            let mut secret = jstr(Some(&v), "secret");
            if secret.trim().is_empty() {
                secret = crate::lan::generate_secret();
            }
            match crate::lan::setup_own(&store, id, &name, &secret) {
                Ok(o) => {
                    store.log("info", "lan_setup", &format!("name={}", o.name));
                    json_ok(stream, serde_json::json!({"ok": true, "lan": crate::lan::public_view(&store, id)}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/lan/params") => {
            // 虚拟局域网 EasyTier 参数：P2P、UDP/TCP 打洞、IPv6、协议、MTU、UPnP 等
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            match crate::lan::update_params_from_json(&store, &v) {
                Ok(f) => {
                    store.log("info", "lan_params", &serde_json::to_string(&crate::lan::params_view(&f)).unwrap_or_default());
                    json_ok(stream, serde_json::json!({
                        "ok": true,
                        "params": crate::lan::params_view(&f),
                        "lan": crate::lan::public_view(&store, id),
                        "restart_required": true,
                        "note": "参数已保存；当前 EasyTier 进程重启 FXQE（或重新开启虚拟网）后生效"
                    }));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/game") => {
            // 一起玩游戏：查看当前联机状态、本机开服列表、上次扫描到的好友开服
            crate::lan::ensure_own(&store, id);
            json_ok(stream, crate::gamelan::public_view(&store, id, false));
        }
        ("POST", "/api/game/scan") => {
            // 重新扫描虚拟网好友开服（UDP 播报 + 常见游戏 TCP 端口探测）
            crate::lan::ensure_own(&store, id);
            json_ok(stream, crate::gamelan::public_view(&store, id, true));
        }
        ("POST", "/api/game/start") => {
            // 和某位好友一起玩游戏：双方进入联机模式，虚拟局域网默认不映射公网端口
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mut peer = jstr(Some(&v), "peer");
            if peer.is_empty() { peer = jstr(Some(&v), "conv"); }
            if peer.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "请先选择一位好友（peer 不能为空）"}));
            } else {
                let addr = resolve_addr(&store, home, &peer);
                let contacts = store.contacts().unwrap_or_default();
                let matched = contacts.iter().find(|c| c.peer_id == peer || c.peer_id.starts_with(&peer) || c.name.as_deref() == Some(peer.as_str())).cloned();
                let Some(contact) = matched else {
                    json_ok(stream, serde_json::json!({"ok": false, "error": format!("找不到好友 {peer}（请先在好友列表选择/先加好友）")}));
                    return;
                };
                let pid = contact.peer_id.clone();
                if let Err(e) = crate::gamelan::set_active(&store, true, &pid) {
                    json_ok(stream, serde_json::json!({"ok": false, "error": e}));
                    return;
                }
                let lan_was_on = crate::lan::enabled(&store);
                if !lan_was_on {
                    let _ = crate::lan::set_enabled(&store, true);
                }
                store.log("info", "game_start", &format!("peer={pid} addr={addr:?}"));
                let me = id.clone();
                let home2 = home.to_path_buf();
                let target = contact.clone();
                std::thread::spawn(move || {
                    // 直接通过现有好友地址发联机邀请；对方自动进入同款游戏模式
                    let Some(addr) = addr else { return };
                    if let Ok(mut sess) = crate::link::dial(&addr, &me) {
                        let _ = sess.send_value(&frame("game_invite", serde_json::json!({
                            "peer": me.peer_id(),
                            "name": target.name.clone().unwrap_or_default(),
                        })));
                        let _ = sess.recv_value(3);
                    }
                    let _ = home2;
                });
                let mut note = "已进入联机模式：虚拟网直连、不转发任何公网端口；对方开服后点「扫描开服」即可看到。".to_string();
                if !lan_was_on {
                    note.push_str(" 本次启动原先关闭了虚拟网，已在配置里重新开启，重启 FXQE 后完成组网。");
                }
                let mut g = crate::gamelan::public_view(&store, id, false);
                g["note"] = serde_json::json!(note);
                g["peer"] = serde_json::json!(pid);
                json_ok(stream, g);
            }
        }
        ("POST", "/api/game/stop") => {
            let _ = crate::gamelan::set_active(&store, false, "");
            store.log("info", "game_stop", "");
            json_ok(stream, crate::gamelan::public_view(&store, id, false));
        }
        ("POST", "/api/game/register") => {
            // 登记“我开服了”：UDP 游戏或非默认端口必须登记，好友扫描时就能看到
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let game = jstr(Some(&v), "game");
            let port = v.get("port").and_then(|x| x.as_u64()).unwrap_or(0) as u16;
            let proto = jstr(Some(&v), "proto");
            let name = jstr(Some(&v), "name");
            match crate::gamelan::register_server(&store, &game, port, &proto, &name) {
                Ok(list) => json_ok(stream, serde_json::json!({"ok": true, "my_servers": list, "game": crate::gamelan::public_view(&store, id, false)})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/game/remove") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let port = v.get("port").and_then(|x| x.as_u64()).unwrap_or(0) as u16;
            let proto = jstr(Some(&v), "proto");
            match crate::gamelan::remove_server(&store, port, &proto) {
                Ok(list) => json_ok(stream, serde_json::json!({"ok": true, "my_servers": list})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/settings") => {
            crate::lan::ensure_own(&store, id);
            let lan_on = crate::lan::enabled(&store);
            json_ok(stream, serde_json::json!({
                "ok": true,
                "rendezvous_server": store.config_get("rendezvous_server").unwrap_or_default(),
                "call_player": store.config_get("call_player").unwrap_or_default(),
                "call_capture": store.config_get("call_capture").unwrap_or_default(),
                "screen_capture": store.config_get("screen_capture").unwrap_or_default(),
                "camera_capture": store.config_get("camera_capture").unwrap_or_default(),
                "remote_input_cmd": store.config_get("remote_input_cmd").unwrap_or_default(),
                "public_mesh": lan_on,
                "lan_enabled": lan_on,
                "lan_name": crate::lan::own(&store, id).map(|o| o.name).unwrap_or_default(),
                "public_addr": crate::lan::lan_addr(&id.peer_id()),
                "large_file_mb": store.config_get("large_file_mb").filter(|x| !x.trim().is_empty()).unwrap_or_else(|| "100".into()),
                "recv_file_preview_default": store.config_get("recv_file_preview_default").map(|x| x == "1" || x == "true").unwrap_or(false),
                // 安全整改：被控端默认关闭，必须用户显式在设置里打开才接受远控请求
                "remote_accept_enabled": store.config_get("remote_accept_enabled").map(|x| x == "1" || x == "true").unwrap_or(false),
                // 启动行为：自动检查更新（默认开）/ 开机自启（默认关，用户显式开启）
                "auto_update": crate::appupdate::auto_update_enabled(&store),
                "autostart": crate::appupdate::autostart_enabled(),
                "app_version": crate::appupdate::current_tag(),
                "update_pending_restart": store.config_get("update_pending_restart").as_deref() == Some("1"),
            }));
        }
        // 从本地下载好的安装包更新（国内直连 GitHub 不通时最稳；body 就是 zip 原始字节）
        ("POST", "/api/app/update/local") => {
            if body.len() < 1_000_000 {
                json_ok(stream, serde_json::json!({"ok": false, "error": "上传内容太小，不像是安装包"}));
                return;
            }
            let dir = home.join("update");
            let _ = std::fs::create_dir_all(&dir);
            let name = headers
                .get("x-fxqe-filename")
                .map(|v| url_decode(v))
                .unwrap_or_default();
            let fname = if name.ends_with(".zip") { name } else { "FXQE-local-pc.zip".to_string() };
            let path = dir.join(fname.replace(['/', '\\'], "_"));
            if std::fs::write(&path, &body).is_err() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "保存上传的安装包失败"}));
                return;
            }
            match crate::appupdate::update_from_file(&store, &path, false) {
                Ok(msg) => json_ok(stream, serde_json::json!({"ok": true, "note": msg})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        // ---- 应用自身更新 / 开机自启（PCL2 式直接替换旧文件，可开关）----
        ("GET", "/api/app/update") => json_ok(stream, crate::appupdate::status(&store)),
        ("POST", "/api/app/update") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let act = jstr(Some(&v), "action");
            let on = v
                .get("enabled")
                .map(|x| x.as_bool().unwrap_or_else(|| x.as_str() == Some("1") || x.as_str() == Some("true")))
                .unwrap_or(false);
            match act.as_str() {
                "restart" => {
                    store.log("warn", "app_restart", "界面请求重启");
                    json_ok(stream, serde_json::json!({"ok": true, "note": "正在重启"}));
                    std::thread::spawn(|| {
                        std::thread::sleep(std::time::Duration::from_millis(600));
                        let _ = crate::appupdate::relaunch_and_exit();
                    });
                }
                "autostart" => match crate::appupdate::set_autostart(on) {
                    Ok(msg) => {
                        store.config_set("autostart", if on { "1" } else { "0" }).ok();
                        json_ok(stream, serde_json::json!({"ok": true, "autostart": on, "note": msg}))
                    }
                    Err(e) => json_ok(stream, serde_json::json!({"ok": false, "autostart": crate::appupdate::autostart_enabled(), "error": e})),
                },
                "auto_update" => match crate::appupdate::set_auto_update(&store, on) {
                    Ok(_) => json_ok(stream, serde_json::json!({"ok": true, "auto_update": on, "note": if on { "启动时会自动检查并更新" } else { "已关闭启动时自动更新" }})),
                    Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
                },
                "apply" => {
                    let dbp = home.join("fxqe.db");
                    std::thread::spawn(move || {
                        if let Ok(st) = Store::open(&dbp) { let _ = crate::appupdate::update_now(&st, true); }
                    });
                    json_ok(stream, serde_json::json!({"ok": true, "note": "正在后台下载并校验，完成后提示重启"}))
                }
                _ => {
                    let dbp = home.join("fxqe.db");
                    std::thread::spawn(move || {
                        if let Ok(st) = Store::open(&dbp) { let _ = crate::appupdate::update_now(&st, false); }
                    });
                    json_ok(stream, serde_json::json!({"ok": true, "note": "正在后台检查更新"}))
                }
            }
        }
        ("POST", "/api/settings") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mut saved_extra = serde_json::Map::new();
            if let Some(x) = v.get("remote_accept_enabled") {
                let on = x.as_bool().unwrap_or_else(|| x.as_str() == Some("1") || x.as_str() == Some("true"));
                store.config_set("remote_accept_enabled", if on { "1" } else { "0" }).ok();
                store.log("warn", "remote_accept_setting_changed", &format!("enabled={on}"));
                saved_extra.insert("remote_accept_enabled".into(), serde_json::json!(on));
            }
            if let Some(x) = v.get("large_file_mb") {
                let mb = x.as_u64().unwrap_or_else(|| x.as_str().and_then(|s| s.trim().parse().ok()).unwrap_or(0));
                store.config_set("large_file_mb", &mb.min(1024 * 64).to_string()).ok();
                saved_extra.insert("large_file_mb".into(), serde_json::json!(mb));
                store.log("info", "settings_saved", &format!("large_file_mb={mb}"));
            }
            if let Some(x) = v.get("auto_update") {
                let on = x.as_bool().unwrap_or_else(|| x.as_str() == Some("1") || x.as_str() == Some("true"));
                let _ = crate::appupdate::set_auto_update(&store, on);
                saved_extra.insert("auto_update".into(), serde_json::json!(on));
            }
            if let Some(x) = v.get("autostart") {
                let on = x.as_bool().unwrap_or_else(|| x.as_str() == Some("1") || x.as_str() == Some("true"));
                match crate::appupdate::set_autostart(on) {
                    Ok(msg) => { store.config_set("autostart", if on { "1" } else { "0" }).ok();
                        saved_extra.insert("autostart".into(), serde_json::json!(on));
                        saved_extra.insert("autostart_note".into(), serde_json::json!(msg)); }
                    Err(e) => { saved_extra.insert("autostart_error".into(), serde_json::json!(e)); }
                }
            }
            if let Some(x) = v.get("recv_file_preview_default") {
                let on = x.as_bool().unwrap_or_else(|| x.as_str() == Some("1") || x.as_str() == Some("true"));
                store.config_set("recv_file_preview_default", if on { "1" } else { "0" }).ok();
                saved_extra.insert("recv_file_preview_default".into(), serde_json::json!(on));
                store.log("info", "settings_saved", &format!("recv_file_preview_default={on}"));
            }
            if !saved_extra.is_empty() && v.get("public_mesh").is_none() && v.get("lan_enabled").is_none()
                && v.get("rendezvous_server").is_none() {
                let mut out = serde_json::json!({"ok": true, "note": "已保存"});
                if let Some(o) = out.as_object_mut() {
                    for (k, val) in saved_extra { o.insert(k, val); }
                }
                json_ok(stream, out);
                return;
            }
            if let Some(pm) = v.get("public_mesh").or_else(|| v.get("lan_enabled")) {
                let on = pm.as_bool().unwrap_or_else(|| pm.as_str() == Some("1") || pm.as_str() == Some("true"));
                crate::lan::ensure_own(&store, id);
                crate::lan::set_enabled(&store, on).ok();
                store.log("info", "settings_saved", &format!("lan_enabled={on}"));
                json_ok(stream, serde_json::json!({"ok": true, "public_mesh": on, "lan_enabled": on,
                    "public_addr": crate::lan::lan_addr(&id.peer_id()),
                    "note": "虚拟局域网开关已保存；首次启用请重启 FXQE 以拉起内置 EasyTier（管理员权限）"}));
                return;
            }
            if let Some(r) = v.get("rendezvous_server").and_then(|x| x.as_str()) {
                let r = r.trim().to_string();
                let old = store.config_get("rendezvous_server").unwrap_or_default();
                store.config_set("rendezvous_server", &r).ok();
                store.log("info", "settings_saved", &format!("rendezvous_server={r}"));
                // 填了新服务器且之前没在发布：后台线程每 45 秒发布一次「peer_id -> 我的地址」
                if !r.is_empty() && old != r {
                    let me = id.peer_id();
                    let my_addr = store.config_get("listen_addr").unwrap_or_default();
                    let r2 = r.clone();
                    if !my_addr.is_empty() {
                        std::thread::spawn(move || loop {
                            let _ = crate::punch::publish(&r2, &me, &my_addr, 1500);
                            std::thread::sleep(std::time::Duration::from_secs(45));
                        });
                    }
                }
                for k in ["call_player", "call_capture", "screen_capture", "camera_capture", "remote_input_cmd"] {
                    if let Some(x) = v.get(k).and_then(|x| x.as_str()) { store.config_set(k, x.trim()).ok(); }
                }
                json_ok(stream, serde_json::json!({"ok": true, "rendezvous_server": r}));
            } else if v.get("call_player").is_some() || v.get("call_capture").is_some() || v.get("screen_capture").is_some() || v.get("camera_capture").is_some() || v.get("remote_input_cmd").is_some() {
                for k in ["call_player", "call_capture", "screen_capture", "camera_capture", "remote_input_cmd"] {
                    if let Some(x) = v.get(k).and_then(|x| x.as_str()) { store.config_set(k, x.trim()).ok(); }
                }
                store.log("info", "settings_saved", "call/screen commands");
                json_ok(stream, serde_json::json!({"ok": true}));
            } else {
                json_ok(stream, serde_json::json!({"ok": false, "error": "缺少 rendezvous_server"}));
            }
        }
        ("GET", "/api/me") => {
            let name = store.config_get("nickname").unwrap_or_else(|| "我".into());
            let public_on = crate::lan::enabled(&store);
            let public_addr = crate::lan::lan_addr(&id.peer_id());
            let pid = id.peer_id();
            // 二维码内容：纯 ASCII，避免部分扫码器对中文按 latin-1 解码出乱码
            // v=2：带上公钥指纹，扫这个码加好友时双方会核对指纹（借鉴 Delta Chat SecureJoin）
            let friend_payload = format!("fxqe://add/{}?v=2&fp={}&wp={}", pid, id.fingerprint(), crate::simplex::wrap_public_hex(id));
            json_ok(stream, serde_json::json!({
                "ok": true,
                "peer_id": pid,
                "name": name,
                "fingerprint": id.fingerprint(),
                "friend_qr": friend_payload,
                "home": home.to_string_lossy(),
                "public_mesh": public_on,
                "public_addr": public_addr,
                "has_avatar": crate::profile::load_avatar(home, None).is_some(),
                "avatar_hash": store.config_get("avatar_hash").unwrap_or_default(),
                "avatar_url": format!("/api/avatar?me=1&t={}", store.config_get("avatar_hash").unwrap_or_default()),
                "version": env!("CARGO_PKG_VERSION"),
                "version_label": format!("b{} (Beta)", env!("CARGO_PKG_VERSION")),
                "db_file_mode": db_file_mode_note(home),
            }));
        }
        ("GET", "/api/qr") => {
            let text = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("text="))
                .map(|s| url_decode(s))
                .unwrap_or_default();
            match crate::qr::encode(&text) {
                Some(q) => {
                    let rows: Vec<String> = (0..q.size)
                        .map(|y| (0..q.size).map(|x| if q.get(x, y) { '1' } else { '0' }).collect())
                        .collect();
                    json_ok(stream, serde_json::json!({"ok": true, "size": q.size, "rows": rows}));
                }
                None => json_ok(stream, serde_json::json!({"ok": false, "error": "内容太长，二维码装不下"})),
            }
        }
        ("GET", "/api/friends") => {
            let list: Vec<serde_json::Value> = store
                .contacts()
                .unwrap_or_default()
                .into_iter()
                .map(|c| {
                    // 在线状态直接用最近一次成功通信时间判断：后台自动同步每 4~12 秒
                    // 成功连接一次就会刷新 last_seen；不再每次刷新都对每个好友做 300ms TCP 探测，
                    // 避免 4 秒一次的界面轮询反复建连接、吵醒对方 accept 线程。
                    let now = crate::now();
                    let online = c.last_seen.map(|t| t >= now - 15).unwrap_or(false);
                    let unread = store.conv_cursor(&c.peer_id);
                    let sealed = store.contact_pub_sealed(&c.peer_id);
                    let pubkey = if sealed.is_empty() { String::new() } else { id.self_open(&sealed).unwrap_or_default() };
                    serde_json::json!({
                        "peer_id": c.peer_id,
                        "name": c.name.unwrap_or_else(|| "未命名".into()),
                        "addr": c.addr,
                        "last_seen": c.last_seen,
                        "online": online,
                        "short": c.peer_id.chars().take(8).collect::<String>(),
                        "messages": unread,
                        "verified": store.contact_verified(&c.peer_id),
                        "public_key": pubkey,
                        "avatar_hash": store.config_get(&format!("avatar_hash:{}", c.peer_id)).unwrap_or_default(),
                        "avatar_url": format!("/api/avatar?peer={}&t={}", c.peer_id, store.config_get(&format!("avatar_hash:{}", c.peer_id)).unwrap_or_default())
                    })
                })
                .collect();
            json_ok(stream, serde_json::json!({"ok": true, "friends": list}));
        }
        ("POST", "/api/friends/add") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mut pid = {
                let a = jstr(Some(&v), "peer_id").trim().to_string();
                if a.is_empty() { jstr(Some(&v), "id").trim().to_string() } else { a }
            };
            let mut addr = jstr(Some(&v), "addr").trim().to_string();
            let name = jstr(Some(&v), "name");
            // 允许直接粘二维码里的 fxqe://add/xxx?v=2&fp=...&addr=...
            let mut want_fp = jstr(Some(&v), "fp").trim().to_string();
            let mut want_wp = jstr(Some(&v), "wp").trim().to_string();
            pid = crate::norm_qr(&pid);
            if pid.starts_with("fxqe://add/") {
                let rest = pid.trim_start_matches("fxqe://add/").to_string();
                let (p, q) = match rest.split_once('?') {
                    Some((p, q)) => (p.to_string(), q.to_string()),
                    None => (rest, String::new()),
                };
                pid = p;
                for kv in q.split('&') {
                    if let Some(a) = kv.strip_prefix("addr=") {
                        if addr.is_empty() {
                            addr = url_decode(a);
                        }
                    } else if let Some(f) = kv.strip_prefix("fp=") {
                        if want_fp.is_empty() {
                            want_fp = url_decode(f);
                        }
                    } else if let Some(w) = kv.strip_prefix("wp=") {
                        if want_wp.is_empty() {
                            want_wp = url_decode(w);
                        }
                    }
                }
            } else {
                // 裸 ID 里如果还粘着查询串，去掉
                if let Some((p0, _)) = pid.split_once('?') {
                    pid = p0.to_string();
                }
            }
            // 二维码里的公钥指纹（fxqe://add/<id>?v=2&fp=XXXX-XXXX）或显式传入的 fp
            if want_fp.is_empty() {
                if let Some(rest) = pid.split_once('?').map(|x| x.1.to_string()) {
                    if let Some(f) = rest.split('&').find_map(|kv| kv.strip_prefix("fp=")) {
                        want_fp = url_decode(f);
                    }
                }
            }
            if pid.is_empty() && addr.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "请填网络 ID 或地址"}));
                return;
            }
            // 只给了网络 ID：先问发现服务（同网段广播过就能查到）
            // 多传输候选收集：手填/二维码地址（可逗号分隔）+ 局域网发现 + 汇聚服务器按 peer_id 解析
            let mut cands: Vec<String> = addr.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
            if !pid.is_empty() {
                if let Some(found) = crate::discovery::lookup(home, &pid) {
                    cands.push(found.addr);
                }
                let rdv = store.config_get("rendezvous_server").unwrap_or_default();
                if !rdv.is_empty() {
                    if let Some(a) = crate::punch::lookup(&rdv, &pid, 1200) {
                        store.log("info", "rendezvous_resolved", &format!("{pid} -> {a}"));
                        cands.push(a);
                    }
                }
                if store.config_get("public_mesh").map(|v| v == "1").unwrap_or(false)
                    && crate::easytier::is_peer_id(&pid)
                {
                    cands.push(crate::easytier::public_mesh_addr(&pid));
                }
            }
            cands.sort();
            cands.dedup();
            if cands.is_empty() {
                json_ok(stream, serde_json::json!({
                    "ok": false,
                    "error": "只拿到网络 ID，但没在局域网/汇聚服务器里找到它。可双方都开启「公网直连」（fxqe run --public 或界面里勾选）后只凭 ID 加好友；或者让对方发二维码/直接填地址 ip:端口"
                }));
                return;
            }
            match link::dial_first_peer(&cands, id, if pid.is_empty() { None } else { Some(pid.as_str()) }, 4000) {
                Ok((addr, mut session)) => {
                    let peer_id = session.peer.peer_id.clone();
                    let pub_hex = hex::encode(&session.peer.public_key);
                    if !pid.is_empty() && pid != peer_id {
                        json_ok(stream, serde_json::json!({
                            "ok": false,
                            "error": format!("网络 ID 对不上：对方实际是 {}", peer_id)
                        }));
                        return;
                    }
                    let mut display = if name.is_empty() {
                        crate::discovery::lookup(home, &peer_id)
                            .map(|s| s.name)
                            .filter(|n| !n.is_empty())
                            .unwrap_or_else(|| peer_id.chars().take(8).collect())
                    } else {
                        name
                    };
                    // SecureJoin 式互验：二维码/参数里的指纹必须和连接里拿到的公钥一致，否则拒绝
                    let verified = if want_fp.is_empty() {
                        false
                    } else {
                        let real_fp = crate::identity::fingerprint_of(&pub_hex);
                        if crate::sync::norm_fp(&want_fp) != crate::sync::norm_fp(&real_fp) {
                            store.log("warn", "friend_add_fp_mismatch", &format!("{} claim={} real={}", peer_id, want_fp, real_fp));
                            json_ok(stream, serde_json::json!({
                                "ok": false,
                                "error": "指纹对不上：对方实际公钥的指纹和二维码里的不一致，可能是中间人替换"
                            }));
                            return;
                        }
                        true
                    };
                    store.upsert_contact(&peer_id, &pub_hex, &addr, Some(&display)).ok();
                    store.upsert_public_key(&pub_hex, &peer_id, Some(&display)).ok();
                    store.set_contact_pub_sealed(&peer_id, &id.self_seal(&pub_hex));
                    if verified {
                        store.mark_contact_verified(&peer_id);
                    }
                    if !want_wp.is_empty() {
                        store.set_contact_wrap_pub(&peer_id, &want_wp);
                    }
                    // 告诉对方我叫什么，顺手也让对方把我加进去（带指纹，供对方核对）
                    // 同时自动把自己的虚拟局域网邀请（网络名+密钥）放进加密握手：对方加我好友时自动获知，
                    // 对方必须用他自己的私钥加密保存，不需要双方手动填成一样的参数。
                    crate::lan::ensure_own(&store, id);
                    let my_lan = crate::lan::own_invite(&store, id);
                    let _ = session.send_value(&frame(
                        "friend_hello",
                        serde_json::json!({
                            "peer_id": id.peer_id(),
                            "name": store.config_get("nickname").unwrap_or_else(|| "我".into()),
                            "addr_hint": store.config_get("listen_addr").unwrap_or_default(),
                            "fp": id.fingerprint(),
                            "wp": crate::simplex::wrap_public_hex(id),
                            "avatar": crate::profile::avatar_b64(home, None).unwrap_or_default(),
                            "lan_invite": my_lan
                        }),
                    ));
                    if let Ok(ack) = session.recv_value(3) {
                        if let Some(p) = ack.get("p") {
                            // 以对方握手回包里的当前昵称为准（比局域网发现广播里的旧名字更新）
                            if let Some(nm) = p.get("name").and_then(|x| x.as_str()).map(|x| x.trim()).filter(|x| !x.is_empty()) {
                                display = nm.to_string();
                                let _ = store.upsert_contact(&peer_id, &pub_hex, &addr, Some(&display));
                                let _ = store.upsert_public_key(&pub_hex, &peer_id, Some(&display));
                            }
                            if let Some(wp) = p.get("wp").and_then(|x| x.as_str()) {
                                if !wp.is_empty() { store.set_contact_wrap_pub(&peer_id, wp); }
                            }
                            if let Some(av) = p.get("avatar").and_then(|x| x.as_str()) {
                                crate::profile::store_remote_avatar(&store, home, &peer_id, av);
                            }
                            // 对方也自动回了他的虚拟局域网邀请 → 绑定连接对端身份校验后，用本机私钥加密保存
                            if let Some(inv) = p.get("lan_invite") {
                                if let Some(j) = crate::lan::accept_invite_from(&store, id, inv, &peer_id) {
                                    store.log("info", "lan_joined", &format!("{} 的虚拟局域网（已加密保存）", j.owner));
                                    // 告诉对方：我也加入了你的局域网（带知情证明，对方据此记入成员列表）
                                    let proof = crate::lan::join_proof(&j.network, &id.peer_id(), &j.secret);
                                    let _ = session.send_value(&frame("lan_joined", serde_json::json!({
                                        "owner": j.owner,
                                        "network": j.network,
                                        "name": store.config_get("nickname").unwrap_or_else(|| "我".into()),
                                        "proof": proof
                                    })));
                                }
                            }
                            // 对方确认已加入我的局域网 → 校验知情证明后记入本网成员列表
                            if let Some(joined) = p.get("lan_joined").and_then(|x| x.as_str()) {
                                if let Some(o) = crate::lan::own(&store, id) {
                                    if !joined.is_empty() && joined == o.network {
                                        let proof = p.get("lan_joined_proof").and_then(|x| x.as_str()).unwrap_or("");
                                        if proof == crate::lan::join_proof(&o.network, &peer_id, &o.secret) {
                                            let nm = p
                                                .get("name")
                                                .and_then(|x| x.as_str())
                                                .filter(|x| !x.is_empty())
                                                .unwrap_or(&display);
                                            crate::lan::add_member(&store, &o.network, &peer_id, nm, crate::now());
                                        }
                                    }
                                }
                            }
                        }
                    }
                    store.log("info", "friend_add", &format!("{peer_id} @ {addr}"));
                    json_ok(stream, serde_json::json!({"ok": true, "peer_id": peer_id, "name": display, "addr": addr}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("连不上 {}：{e}", cands.join(" / "))})),
            }
        }
        ("POST", "/api/friends/rm") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let pid = jstr(Some(&v), "peer_id");
            store.remove_contact(&pid).ok();
            // 同时忘掉对方的虚拟局域网邀请（含加密密钥）和成员记录，避免删好友后仍自动加入对方网络
            crate::lan::forget_peer(&store, &pid);
            crate::profile::delete_remote_avatar(home, &pid);
            let _ = store.config_del(&format!("avatar_hash:{pid}"));
            store.log("info", "friend_rm", &pid);
            json_ok(stream, serde_json::json!({"ok": true, "note": "已删除好友及其虚拟局域网记录；重启 FXQE 后生效"}));
        }
        ("GET", "/api/discover") => {
            let list: Vec<serde_json::Value> = crate::discovery::load_seen(home)
                .into_iter()
                .map(|s| {
                    let age = crate::now() - s.last_seen;
                    serde_json::json!({
                        "peer_id": s.peer_id, "name": s.name, "addr": s.addr,
                        "online": age < 90, "age": age
                    })
                })
                .collect();
            json_ok(stream, serde_json::json!({"ok": true, "seen": list}));
        }
        ("GET", "/api/groups") => {
            let list: Vec<serde_json::Value> = store
                .groups()
                .into_iter()
                .map(|g| {
                    let meta = serde_json::from_str::<crate::group::GroupMeta>(&g.meta_json).ok();
                    let mine = meta.as_ref().map(|m| m.owner == id.public_hex()).unwrap_or(false);
                    // 群二维码必须指向群主地址（只有群主会收人）；群主不在本机时从成员表里取群主的地址
                    let owner_addr = if mine {
                        store.config_get("listen_addr").unwrap_or_default()
                    } else {
                        meta.as_ref().and_then(|m| {
                            store.members(&g.id).into_iter()
                                .find(|mem| mem.public_key == m.owner)
                                .and_then(|mem| mem.addr)
                        }).unwrap_or_else(|| store.config_get("listen_addr").unwrap_or_default())
                    };
                    let rules_j = group_rules_json(&meta.as_ref().map(|m| m.rules.clone()).unwrap_or_default());
                    let rules_text = rules_j.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let custom_rules = rules_j.get("custom_rules").cloned().unwrap_or_else(|| json!([]));
                    let rules_summary = rules_j.get("summary").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let rules_notes = rules_j.get("notes").cloned().unwrap_or_else(|| json!([]));
                    serde_json::json!({
                        "id": g.id, "number": meta.as_ref().map(|m| m.number.clone()).unwrap_or_default(),
                        "name": g.name, "version": g.version, "mode": g.mode,
                        "members": store.members(&g.id).len(),
                        "owner": mine, "short": g.id.chars().take(8).collect::<String>(),
                        "notice": meta.as_ref().map(|m| m.notice.clone()).unwrap_or_default(),
                        "rules": rules_text, "custom_rules": custom_rules,
                        "rules_summary": rules_summary, "rules_notes": rules_notes,
                        "rules_compiled": rules_j.get("compiled").cloned().unwrap_or(serde_json::Value::Null),
                        "i_am_admin": meta.as_ref().map(|m| m.owner == id.public_hex() || m.admins.iter().any(|a| a == &id.public_hex())).unwrap_or(false),
                        "key_ready": store.group_content_key(&g.id).len() == 64,
                        "key_wraps": store.group_wrap_count(&g.id),
                        "qr": format!("fxqe://group/{}?addr={}", g.id, owner_addr)
                    })
                })
                .collect();
            json_ok(stream, serde_json::json!({"ok": true, "groups": list}));
        }
        ("POST", "/api/groups/add_members") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let gid = jstr(Some(&v), "group");
            let Some(g) = store.groups().into_iter().find(|g| g.id == gid) else {
                json_ok(stream, serde_json::json!({"ok": false, "error": "没有这个群"}));
                return;
            };
            let meta: crate::group::GroupMeta = match serde_json::from_str(&g.meta_json) {
                Ok(m) => m,
                Err(_) => { json_ok(stream, serde_json::json!({"ok": false, "error": "群元数据损坏"})); return; }
            };
            if meta.owner != id.public_hex() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "只有群主能直接把好友拉进群"}));
                return;
            }
            let peers: Vec<String> = match v.get("peers") {
                Some(serde_json::Value::Array(a)) => a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                Some(serde_json::Value::String(t)) => t.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                _ => vec![],
            };
            if peers.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "先选择要拉进群的好友"}));
                return;
            }
            let contacts = store.contacts().unwrap_or_default();
            let existing: Vec<String> = store.members(&gid).into_iter().map(|m| m.peer_id).collect();
            let mut added: Vec<String> = Vec::new();
            let mut results: Vec<serde_json::Value> = Vec::new();
            let mut targets: Vec<(crate::store::Contact, String)> = Vec::new();
            for key in &peers {
                let Some(c) = contacts.iter().find(|c| c.peer_id == *key || c.peer_id.starts_with(key.as_str())) else {
                    results.push(serde_json::json!({"peer": key, "ok": false, "error": "不是你的好友"}));
                    continue;
                };
                if c.peer_id == id.peer_id() || existing.contains(&c.peer_id) || targets.iter().any(|(t, _)| t.peer_id == c.peer_id) {
                    results.push(serde_json::json!({"peer": key, "name": c.name.clone().unwrap_or_default(), "ok": false, "error": "已经在群里"}));
                    continue;
                }
                let Some(addr) = resolve_addr(&store, home, &c.peer_id) else {
                    results.push(serde_json::json!({"peer": c.peer_id, "name": c.name.clone().unwrap_or_default(), "ok": false, "error": "好友没有可用地址"}));
                    continue;
                };
                targets.push((c.clone(), addr));
            }
            // 若好友还没交换过 X448 包裹公钥，先握一次手拿到 wp；拿不到就明确报错
            for (c, addr) in targets.iter_mut() {
                if store.contact_wrap_pub(&c.peer_id).len() >= 100 { continue; }
                if let Ok(mut sess) = link::dial(addr, id) {
                    let _ = sess.send_value(&frame("friend_hello", serde_json::json!({
                        "peer_id": id.peer_id(),
                        "name": store.config_get("nickname").unwrap_or_else(|| "我".into()),
                        "addr_hint": store.config_get("listen_addr").unwrap_or_default(),
                        "fp": id.fingerprint(),
                        "wp": crate::simplex::wrap_public_hex(id),
                        "avatar": crate::profile::avatar_b64(home, None).unwrap_or_default(),
                        "lan_invite": crate::lan::own_invite(&store, id)
                    })));
                    if let Ok(ack) = sess.recv_value(3) {
                        if let Some(p) = ack.get("p") {
                            if let Some(wp) = p.get("wp").and_then(|x| x.as_str()) {
                                if !wp.is_empty() { store.set_contact_wrap_pub(&c.peer_id, wp); }
                            }
                            if let Some(av) = p.get("avatar").and_then(|x| x.as_str()) {
                                crate::profile::store_remote_avatar(&store, home, &c.peer_id, av);
                            }
                            if let Some(inv) = p.get("lan_invite") {
                                if let Some(j) = crate::lan::accept_invite_from(&store, id, inv, &c.peer_id) {
                                    let proof = crate::lan::join_proof(&j.network, &id.peer_id(), &j.secret);
                                    let _ = sess.send_value(&frame("lan_joined", serde_json::json!({
                                        "owner": j.owner,
                                        "network": j.network,
                                        "name": store.config_get("nickname").unwrap_or_else(|| "我".into()),
                                        "proof": proof
                                    })));
                                }
                            }
                        }
                    }
                }
            }
            for (c, addr) in &targets {
                if store.contact_wrap_pub(&c.peer_id).len() < 100 {
                    results.push(serde_json::json!({"peer": c.peer_id, "name": c.name.clone().unwrap_or_default(), "ok": false, "error": "好友尚未交换加密公钥：请让对方在线后重新扫一次好友二维码"}));
                    continue;
                }
                store.add_member(&gid, &crate::store::MemberRow {
                    peer_id: c.peer_id.clone(),
                    public_key: c.public_key.clone(),
                    title: c.name.clone(),
                    role: "member".into(),
                    addr: Some(addr.clone()),
                });
                store.upsert_contact_soft(&c.peer_id, &c.public_key, addr, c.name.as_deref()).ok();
                added.push(c.peer_id.clone());
            }
            if added.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "没有成功加入的好友", "results": results}));
                return;
            }
            // 名册变了：重新按名册给每个成员包一份群密钥
            crate::simplex::distribute_group_key(&store, id, &gid);
            let members_json: Vec<serde_json::Value> = store.members(&gid).into_iter().map(|m| serde_json::json!({
                "peer_id": m.peer_id, "public_key": m.public_key, "role": m.role, "title": m.title, "addr": m.addr,
                "muted": store.member_muted(&gid, &m.peer_id)
            })).collect();
            let signed = crate::group::SignedGroupMeta { meta: meta.clone(), signature: g.signature.clone() };
            let mut notified = 0usize;
            for (c, addr) in &targets {
                if !added.contains(&c.peer_id) { continue; }
                let wrapped_key = store.group_wrap_for(&gid, &c.peer_id).unwrap_or_default();
                let mut ok = false; let mut err = String::new();
                match link::dial(addr, id) {
                    Ok(mut sess) => {
                        let _ = sess.send_value(&frame("group_invite", serde_json::json!({
                            "signed": signed, "members": members_json, "wrapped_key": wrapped_key
                        })));
                        match sess.recv_value(4) {
                            Ok(ack) => {
                                let good = ack.get("p").and_then(|p| p.get("ok")).and_then(|x| x.as_bool()).unwrap_or(false);
                                if good { ok = true; notified += 1; } else { err = ack.get("p").and_then(|p| p.get("reason")).and_then(|x| x.as_str()).unwrap_or("对方拒绝").to_string(); }
                            }
                            Err(e) => err = format!("等待确认失败: {e}"),
                        }
                    }
                    Err(e) => err = format!("连不上对方: {e}"),
                }
                results.push(serde_json::json!({"peer": c.peer_id, "name": c.name.clone().unwrap_or_default(), "ok": ok, "notified": ok, "error": err}));
            }
            store.log("info", "group_add_members", &format!("{gid} added={} notified={}", added.len(), notified));
            json_ok(stream, serde_json::json!({
                "ok": true, "added": added, "notified": notified, "members": store.members(&gid).len(), "results": results
            }));
        }
        ("POST", "/api/groups/join") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let raw = {
                let a = jstr(Some(&v), "group");
                if a.is_empty() { jstr(Some(&v), "id").to_string() } else { a.to_string() }
            };
            let mut addr = jstr(Some(&v), "addr");
            // 支持直接粘群二维码里的 fxqe://group/xxx?addr=...（老的 fxqe:// 前缀也认）
            let gid_norm = crate::norm_qr(&raw);
            let mut gid_owned = String::new();
            let mut gid = gid_norm.as_str();
            if gid.starts_with("fxqe://group/") {
                let rest = gid.trim_start_matches("fxqe://group/").to_string();
                let (g, q) = match rest.split_once('?') {
                    Some((g, q)) => (g.to_string(), q.to_string()),
                    None => (rest, String::new()),
                };
                gid_owned = g;
                gid = gid_owned.as_str();
                if addr.is_empty() {
                    if let Some(a) = q.split('&').find_map(|kv| kv.strip_prefix("addr=")) {
                        addr = url_decode(a);
                    }
                }
            }
            if gid.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "填群号、群 ID 或粘贴群二维码内容"}));
                return;
            }
            // 纯数字群号：先看本机是否已经在群里（或本机就是群主）
            if valid_group_number(gid) {
                let local_hit = store.groups().into_iter().find(|g| {
                    g.id == gid
                        || serde_json::from_str::<crate::group::GroupMeta>(&g.meta_json)
                            .map(|m| m.number == gid)
                            .unwrap_or(false)
                });
                if let Some(g) = local_hit {
                    let name = g.name.clone().unwrap_or_default();
                    let num = serde_json::from_str::<crate::group::GroupMeta>(&g.meta_json)
                        .map(|m| m.number)
                        .unwrap_or_default();
                    json_ok(stream, serde_json::json!({
                        "ok": true, "already": true, "id": g.id, "number": num, "name": name,
                        "note": "你已经在群里了，已直接打开"
                    }));
                    return;
                }
            }
            let addr = match resolve_addr(&store, home, &addr) {
                Some(a) => a,
                None => {
                    // 没给地址：挨个问已知联系人「这个群在不在你这」
                    let mut hit = None;
                    for c in store.contacts().unwrap_or_default() {
                        let Some(a) = c.addr.filter(|a| !a.trim().is_empty()) else { continue };
                        if let Some((meta, members)) = try_join(&store, &a, id, &gid) {
                            hit = Some((c.peer_id, a, meta, members));
                            break;
                        }
                    }
                    match hit {
                        Some((_, a, meta, members)) => {
                            let real_id = meta.get("meta").and_then(|m| m.get("id")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let name = store_group(&store, id, &meta, &members);
                            json_ok(stream, serde_json::json!({
                                "ok": true, "id": real_id, "name": name, "addr": a,
                                "members": members.len(),
                                "note": "已通过已知联系人拿到群信息"
                            }));
                            return;
                        }
                        None => {
                            json_ok(stream, serde_json::json!({
                                "ok": false,
                                "error": "不知道这个群在哪台机器上：填群主地址 ip:端口，或扫群二维码（自带地址）；也可以把群号+群主地址一起填上"
                            }));
                            return;
                        }
                    }
                }
            };
            match try_join(&store, &addr, id, &gid) {
                Some((meta, members)) => {
                    let real_id = meta.get("meta").and_then(|m| m.get("id")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let real_id = if real_id.is_empty() { gid.to_string() } else { real_id };
                    let name = store_group(&store, id, &meta, &members);
                    store.log("info", "group_join_ui", &format!("{real_id} @ {addr}"));
                    json_ok(stream, serde_json::json!({
                        "ok": true, "id": real_id, "name": name, "addr": addr,
                        "members": members.len()
                    }));
                }
                None => json_ok(stream, serde_json::json!({
                    "ok": false,
                    "error": format!("{addr} 那边没给出这个群的信息（群不存在，或它不是群主）")
                })),
            }
        }
        ("GET", "/api/groups/members") => {
            let gid = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("group="))
                .unwrap_or("")
                .to_string();
            let list: Vec<serde_json::Value> = store
                .members(&gid)
                .into_iter()
                .map(|m| {
                    serde_json::json!({
                        "peer_id": m.peer_id,
                        "name": m.title.clone().unwrap_or_else(|| m.peer_id.chars().take(8).collect()),
                        "role": m.role,
                        "muted": store.member_muted(&gid, &m.peer_id),
                        "me": m.peer_id == id.peer_id()
                    })
                })
                .collect();
            json_ok(stream, serde_json::json!({"ok": true, "members": list}));
        }
        ("POST", "/api/groups/mute") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let gid = jstr(Some(&v), "group");
            let target = jstr(Some(&v), "peer");
            let muted = v.get("muted").and_then(|x| x.as_bool()).unwrap_or(true);
            let minutes = v.get("minutes").and_then(|x| x.as_i64()).unwrap_or(0);
            let Some(g) = store.groups().into_iter().find(|g| g.id == gid) else {
                json_ok(stream, serde_json::json!({"ok": false, "error": "没有这个群"}));
                return;
            };
            let meta: crate::group::GroupMeta =
                serde_json::from_str(&g.meta_json).unwrap_or_else(|_| crate::group::GroupMeta {
                    id: g.id.clone(), name: g.name.clone().unwrap_or_default(), owner: g.owner_pub.clone(),
                    version: g.version, ts: g.ts, mode: g.mode.clone(), admins: vec![],
                    sensitive_words: vec![], revoke_clock: "member_delivery".into(), admin_editable: vec![],
                    notice: String::new(), rules: Default::default(), number: String::new(),
                });
            if !crate::group::can_mute(&meta, &id.public_hex()) {
                json_ok(stream, serde_json::json!({"ok": false, "error": "只有群主或管理员能禁言"}));
                return;
            }
            let order = crate::group::MuteOrder::create(id, &gid, &target, muted, minutes);
            store.set_member_muted(&gid, &target, muted, order.until).ok();
            store.log("info", "group_mute", &format!("{gid} {target} muted={muted}"));

            // 尽量把指令广播给组里的每个成员（连不上就跳过，下次同步会带上）
            let mut sent = 0;
            for m in store.members(&gid) {
                if m.peer_id == id.peer_id() {
                    continue;
                }
                let addr = m
                    .addr
                    .clone()
                    .filter(|a| !a.trim().is_empty())
                    .or_else(|| {
                        store
                            .contacts()
                            .unwrap_or_default()
                            .into_iter()
                            .find(|c| c.peer_id == m.peer_id)
                            .and_then(|c| c.addr)
                    });
                let Some(addr) = addr else { continue };
                if let Ok(mut sess) = link::dial(&addr, id) {
                    let _ = sess.send_value(&frame("mute_order", serde_json::to_value(&order).unwrap_or(serde_json::Value::Null)));
                    if sess.recv_value(3).is_ok() {
                        sent += 1;
                    }
                }
            }
            json_ok(stream, serde_json::json!({"ok": true, "until": order.until, "notified": sent}));
        }
        ("POST", "/api/groups/leave") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let gid = jstr(Some(&v), "group");
            store.remove_member(&gid, &id.peer_id()).ok();
            store.delete_group(&gid);
            json_ok(stream, serde_json::json!({"ok": true}));
        }
        // ---------------- 2.2.0 群管理：改名/公告/模式/管理员/敏感词/踢人/转让群主 ----------------
        ("POST", "/api/groups/update") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let gid = jstr(Some(&v), "group");
            let Some(g) = store.groups().into_iter().find(|g| g.id == gid) else {
                json_ok(stream, serde_json::json!({"ok": false, "error": "没有这个群"}));
                return;
            };
            let mut meta: crate::group::GroupMeta = serde_json::from_str(&g.meta_json).unwrap_or_else(|_| crate::group::GroupMeta {
                id: g.id.clone(), name: g.name.clone().unwrap_or_default(), owner: g.owner_pub.clone(),
                version: g.version, ts: g.ts, mode: g.mode.clone(), admins: vec![],
                sensitive_words: vec![], revoke_clock: "member_delivery".into(), admin_editable: vec!["name".into(), "notice".into(), "rules".into()], notice: String::new(), rules: Default::default(), number: String::new(),
            });
            let mypub = id.public_hex();
            let is_owner = meta.owner == mypub;
            let is_admin = meta.admins.iter().any(|a| a == &mypub);
            if !is_owner && !is_admin {
                json_ok(stream, serde_json::json!({"ok": false, "error": "只有群主或管理员能改群设置"}));
                return;
            }
            let mut changed: Vec<&str> = Vec::new();
            if let Some(x) = v.get("name").and_then(|x| x.as_str()) {
                let x = x.trim();
                if !x.is_empty() && x != meta.name {
                    if !is_owner && !(meta.mode == "B" && meta.admin_editable.iter().any(|f| f == "name")) {
                        json_ok(stream, serde_json::json!({"ok": false, "error": "当前权限不允许改名（模式 A 或管理员无权限）"}));
                        return;
                    }
                    meta.name = x.to_string(); changed.push("name");
                }
            }
            if let Some(x) = v.get("notice").and_then(|x| x.as_str()) {
                let x = x.trim();
                if x != meta.notice {
                    if !is_owner && !(meta.mode == "B" && meta.admin_editable.iter().any(|f| f == "notice")) {
                        json_ok(stream, serde_json::json!({"ok": false, "error": "当前权限不允许改群公告"}));
                        return;
                    }
                    meta.notice = x.to_string(); changed.push("notice");
                }
            }
            // 群规则：自然语言原文 + 自定义规则；随签名元数据一起分发给所有成员，由各端本地解释执行
            if v.get("rules").is_some() || v.get("custom_rules").is_some() || v.get("custom_text").is_some() {
                let mut nr = meta.rules.clone();
                if let Some(x) = v.get("rules").and_then(|x| x.as_str()) {
                    let x = x.trim().chars().take(4000).collect::<String>();
                    nr.text = x;
                }
                if let Some(arr) = v.get("custom_rules").and_then(|x| x.as_array()) {
                    nr.custom = arr.iter().filter_map(|x| x.as_str()).map(|x| x.trim().chars().take(200).collect::<String>())
                        .filter(|x| !x.is_empty()).take(60).collect();
                } else if let Some(txt) = v.get("custom_text").and_then(|x| x.as_str()) {
                    nr.custom = txt.lines().map(|x| x.trim().chars().take(200).collect::<String>())
                        .filter(|x| !x.is_empty()).take(60).collect();
                }
                if nr != meta.rules {
                    if !is_owner && !(meta.mode == "B" && meta.admin_editable.iter().any(|f| f == "rules")) {
                        json_ok(stream, serde_json::json!({"ok": false, "error": "当前权限不允许改群规则（需群主，或模式 B 下管理员且白名单含 rules）"}));
                        return;
                    }
                    meta.rules = nr; changed.push("rules");
                }
            }
            if let Some(m) = v.get("mode").and_then(|x| x.as_str()) {
                let m = if m == "B" { "B" } else { "A" };
                if m != meta.mode {
                    if !is_owner { json_ok(stream, serde_json::json!({"ok": false, "error": "切换权限模式需要群主操作"})); return; }
                    meta.mode = m.to_string(); changed.push("mode");
                }
            }
            if let Some(x) = v.get("number").and_then(|x| x.as_str()) {
                let x = x.trim();
                if x != meta.number {
                    if !is_owner {
                        json_ok(stream, serde_json::json!({"ok": false, "error": "改群号需要群主操作"}));
                        return;
                    }
                    if !valid_group_number(x) {
                        json_ok(stream, serde_json::json!({"ok": false, "error": "群号只能是 5-12 位数字，且不能以 0 开头"}));
                        return;
                    }
                    if group_numbers(&store, &gid).contains(&x.to_string()) {
                        json_ok(stream, serde_json::json!({"ok": false, "error": "这个群号已被本机另一个群使用，换一个"}));
                        return;
                    }
                    meta.number = x.to_string(); changed.push("number");
                }
            }
            if let Some(arr) = v.get("admins").and_then(|x| x.as_array()) {
                if !is_owner { json_ok(stream, serde_json::json!({"ok": false, "error": "改管理员需要群主操作"})); return; }
                let members = store.members(&gid);
                let mut pubs: Vec<String> = Vec::new();
                for item in arr {
                    let key = item.as_str().unwrap_or("");
                    if let Some(m) = members.iter().find(|m| m.peer_id == key || m.public_key == key || (!key.is_empty() && m.peer_id.starts_with(key))) {
                        if m.public_key != meta.owner && !pubs.contains(&m.public_key) { pubs.push(m.public_key.clone()); }
                    }
                }
                if pubs != meta.admins { meta.admins = pubs; changed.push("admins"); }
            }
            if let Some(arr) = v.get("sensitive_words").and_then(|x| x.as_array()) {
                if !is_owner { json_ok(stream, serde_json::json!({"ok": false, "error": "敏感词表需要群主操作"})); return; }
                let words: Vec<String> = arr.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
                if words != meta.sensitive_words { meta.sensitive_words = words; changed.push("sensitive_words"); }
            }
            if changed.is_empty() {
                json_ok(stream, serde_json::json!({"ok": true, "changed": [], "note": "没有字段变化"}));
                return;
            }
            meta.version += 1;
            meta.ts = crate::now();
            let signature = id.sign_canonical(&meta);
            let signed = crate::group::SignedGroupMeta { meta: meta.clone(), signature: signature.clone() };
            store.upsert_group(&crate::store::GroupRow {
                id: gid.clone(), name: Some(meta.name.clone()), owner_pub: meta.owner.clone(),
                version: meta.version, ts: meta.ts, mode: meta.mode.clone(),
                meta_json: serde_json::to_string(&meta).unwrap_or_default(), signature,
            }).ok();
            let mut sent = 0u32;
            for m in store.members(&gid) {
                if m.peer_id == id.peer_id() { continue; }
                let Some(addr) = member_addr(&store, &m) else { continue };
                if let Ok(mut sess) = link::dial(&addr, id) {
                    let _ = sess.send_value(&frame("group_update", serde_json::json!({"signed": signed})));
                    let _ = sess.recv_value(3);
                    sent += 1;
                }
            }
            store.log("info", "group_update_ui", &format!("{gid} v{} changed={:?}", meta.version, changed));
            let rules_compiled = crate::group_rules::compile(&meta.rules);
            json_ok(stream, serde_json::json!({"ok": true, "version": meta.version, "changed": changed, "notified": sent,
                "name": meta.name, "number": meta.number, "notice": meta.notice, "mode": meta.mode, "admins": meta.admins,
                "rules": meta.rules.text, "custom_rules": meta.rules.custom,
                "rules_summary": rules_compiled.summary(), "rules_notes": rules_compiled.notes}));
        }
        ("POST", "/api/groups/rules/preview") => {
            // 群规则实时预览：把自然语言 + 自定义规则解释成可执行规则摘要，不落库、不要求群主
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let rules = crate::group_rules::GroupRules {
                text: jstr(Some(&v), "rules").to_string(),
                custom: v.get("custom_rules").and_then(|x| x.as_array()).map(|arr| arr.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
                    .or_else(|| v.get("custom_text").and_then(|x| x.as_str()).map(|t| t.lines().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()))
                    .unwrap_or_default(),
            };
            let compiled = crate::group_rules::compile(&rules);
            json_ok(stream, serde_json::json!({"ok": true, "summary": compiled.summary(), "compiled": compiled, "notes": compiled.notes}));
        }
        ("POST", "/api/groups/kick") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let gid = jstr(Some(&v), "group");
            let target = jstr(Some(&v), "peer");
            let Some(g) = store.groups().into_iter().find(|g| g.id == gid) else {
                json_ok(stream, serde_json::json!({"ok": false, "error": "没有这个群"}));
                return;
            };
            let meta: crate::group::GroupMeta = serde_json::from_str(&g.meta_json).unwrap_or_else(|_| crate::group::GroupMeta {
                id: g.id.clone(), name: g.name.clone().unwrap_or_default(), owner: g.owner_pub.clone(),
                version: g.version, ts: g.ts, mode: g.mode.clone(), admins: vec![],
                sensitive_words: vec![], revoke_clock: "member_delivery".into(), admin_editable: vec![], notice: String::new(), rules: Default::default(), number: String::new(),
            });
            if !crate::group::can_mute(&meta, &id.public_hex()) {
                json_ok(stream, serde_json::json!({"ok": false, "error": "只有群主或管理员能移出成员"}));
                return;
            }
            let target_m = store.members(&gid).into_iter().find(|m| m.peer_id == target || m.peer_id.starts_with(&target));
            let Some(target_m) = target_m else { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到该成员"})); return; };
            if target_m.public_key == meta.owner {
                json_ok(stream, serde_json::json!({"ok": false, "error": "不能移出群主"}));
                return;
            }
            let order = crate::group::KickOrder::create(id, &gid, &target_m.peer_id);
            // 先快照全体成员（包含被踢的人），否则被踢端收不到通知、本地名册会残留
            let recipients = store.members(&gid);
            store.remove_member(&gid, &target_m.peer_id).ok();
            let mut sent = 0u32;
            for m in recipients {
                if m.peer_id == id.peer_id() { continue; }
                let Some(addr) = member_addr(&store, &m) else { continue };
                if let Ok(mut sess) = link::dial(&addr, id) {
                    let _ = sess.send_value(&frame("group_kick", serde_json::to_value(&order).unwrap_or_default()));
                    let _ = sess.recv_value(3);
                    sent += 1;
                }
            }
            store.log("info", "group_kick_ui", &format!("{gid} kicked {}", target_m.peer_id));
            json_ok(stream, serde_json::json!({"ok": true, "kicked": target_m.peer_id, "notified": sent}));
        }
        ("POST", "/api/groups/transfer") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let gid = jstr(Some(&v), "group");
            let target = jstr(Some(&v), "peer");
            let Some(g) = store.groups().into_iter().find(|g| g.id == gid) else {
                json_ok(stream, serde_json::json!({"ok": false, "error": "没有这个群"}));
                return;
            };
            let mut meta: crate::group::GroupMeta = serde_json::from_str(&g.meta_json).unwrap_or_else(|_| crate::group::GroupMeta {
                id: g.id.clone(), name: g.name.clone().unwrap_or_default(), owner: g.owner_pub.clone(),
                version: g.version, ts: g.ts, mode: g.mode.clone(), admins: vec![],
                sensitive_words: vec![], revoke_clock: "member_delivery".into(), admin_editable: vec![], notice: String::new(), rules: Default::default(), number: String::new(),
            });
            if meta.owner != id.public_hex() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "只有群主能转让群主"}));
                return;
            }
            let target_m = store.members(&gid).into_iter().find(|m| m.peer_id == target || m.peer_id.starts_with(&target));
            let Some(target_m) = target_m else { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到该成员"})); return; };
            if target_m.peer_id == id.peer_id() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "目标已经是自己"}));
                return;
            }
            let old_pub = meta.owner.clone();
            meta.owner = target_m.public_key.clone();
            meta.admins.retain(|a| a != &target_m.public_key && a != &old_pub);
            meta.version += 1;
            meta.ts = crate::now();
            let signature = id.sign_canonical(&meta);
            let signed = crate::group::SignedGroupMeta { meta: meta.clone(), signature: signature.clone() };
            store.upsert_group(&crate::store::GroupRow {
                id: gid.clone(), name: Some(meta.name.clone()), owner_pub: meta.owner.clone(),
                version: meta.version, ts: meta.ts, mode: meta.mode.clone(),
                meta_json: serde_json::to_string(&meta).unwrap_or_default(), signature,
            }).ok();
            for m in store.members(&gid) {
                if m.public_key == meta.owner { store.set_member_role(&gid, &m.peer_id, "owner").ok(); }
                else if m.public_key == old_pub { store.set_member_role(&gid, &m.peer_id, "admin").ok(); }
            }
            let mut sent = 0u32;
            for m in store.members(&gid) {
                if m.peer_id == id.peer_id() { continue; }
                let Some(addr) = member_addr(&store, &m) else { continue };
                if let Ok(mut sess) = link::dial(&addr, id) {
                    let _ = sess.send_value(&frame("group_update", serde_json::json!({"signed": signed})));
                    let _ = sess.recv_value(3);
                    sent += 1;
                }
            }
            store.log("info", "group_transfer", &format!("{gid} -> {}", target_m.peer_id));
            json_ok(stream, serde_json::json!({"ok": true, "new_owner": target_m.peer_id, "notified": sent}));
        }
        // ---------------- 2.2.0 远控：发起请求 + 控制输入（含真实注入） ----------------
        ("POST", "/api/remote/request") => {
            use crate::remote::Invite;
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let addr = match remote_target_addr(&store, home, &v, "") {
                Some(a) => a,
                None => { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到被控端地址：先选好友或填地址"})); return; }
            };
            let inv: Invite = match v.get("invite") {
                Some(serde_json::Value::String(t)) => match serde_json::from_str(t) { Ok(i) => i, Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("邀请 JSON 解析失败: {e}")})); return; } },
                Some(obj) => match serde_json::from_value::<Invite>(obj.clone()) { Ok(i) => i, Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("邀请格式不对: {e}")})); return; } },
                None => { json_ok(stream, serde_json::json!({"ok": false, "error": "缺少 invite（对方生成的邀请 JSON）"})); return; }
            };
            if !inv.verify() { json_ok(stream, serde_json::json!({"ok": false, "error": "邀请签名校验失败"})); return; }
            if inv.expired() { json_ok(stream, serde_json::json!({"ok": false, "error": "邀请已过期"})); return; }
            let mut sess = match link::dial(&addr, id) {
                Ok(s) => s,
                Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("连不上 {addr}: {e}")})); return; }
            };
            accept_remote_session(stream, &store, id, &mut sess, inv, "remote_request_ok", "");
        }
        ("POST", "/api/remote/input") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let session_id = jstr(Some(&v), "session");
            if session_id.is_empty() { json_ok(stream, serde_json::json!({"ok": false, "error": "缺少 session"})); return; }
            let addr = match remote_target_addr(&store, home, &v, &session_id) {
                Some(a) => a,
                None => { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到被控端地址：先选会话或填地址"})); return; }
            };
            let mut payload = v.clone();
            payload["session_id"] = serde_json::json!(session_id);
            let _ = payload.as_object_mut().map(|o| { o.remove("to"); o.remove("conv"); o.remove("session"); });
            let mut sess = match link::dial(&addr, id) {
                Ok(s) => s,
                Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("连不上 {addr}: {e}")})); return; }
            };
            let _ = sess.send_value(&frame("remote_input", payload));
            match sess.recv_value(8) {
                Ok(r) if crate::proto::frame_kind(&r) == Some("remote_input_ack") => {
                    let p = crate::proto::frame_payload(&r).unwrap_or_default();
                    if p.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                        json_ok(stream, serde_json::json!({"ok": true, "session": session_id}));
                    } else {
                        json_ok(stream, serde_json::json!({"ok": false, "error": p.get("error").and_then(|x| x.as_str()).or_else(|| p.get("reason").and_then(|x| x.as_str())).unwrap_or("被拒绝")}));
                    }
                }
                Ok(_) => json_ok(stream, serde_json::json!({"ok": false, "error": "对方返回了意外响应"})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("等待输入确认失败：{e}")})),
            }
        }
        ("POST", "/api/remote/screenshot") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let session_id = jstr(Some(&v), "session");
            if session_id.is_empty() { json_ok(stream, serde_json::json!({"ok": false, "error": "缺少 session"})); return; }
            let addr = match remote_target_addr(&store, home, &v, &session_id) {
                Some(a) => a,
                None => { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到被控端地址：先选会话或填地址"})); return; }
            };
            let mut sess = match link::dial(&addr, id) {
                Ok(s) => s,
                Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("连不上 {addr}: {e}")})); return; }
            };
            let max_side = v.get("max").and_then(|x| x.as_u64()).unwrap_or(1280).clamp(320, 1920);
            let _ = sess.send_value(&frame("remote_screenshot", serde_json::json!({"session_id": session_id, "max": max_side})));
            match sess.recv_value(20) {
                Ok(r) if crate::proto::frame_kind(&r) == Some("remote_screenshot_resp") => {
                    let p = crate::proto::frame_payload(&r).unwrap_or_default();
                    if p.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                        json_ok(stream, serde_json::json!({"ok": true, "width": p.get("width"), "height": p.get("height"), "format": "bmp", "data": p.get("data")}));
                    } else {
                        let err = p.get("error").and_then(|x| x.as_str()).or_else(|| p.get("reason").and_then(|x| x.as_str())).unwrap_or("截屏被拒绝");
                        json_ok(stream, serde_json::json!({"ok": false, "error": err}));
                    }
                }
                Ok(_) => json_ok(stream, serde_json::json!({"ok": false, "error": "对方返回了意外响应"})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("等待截屏结果失败：{e}")})),
            }
        }
        ("POST", "/api/remote/frames") => {
            // RustDesk 编码帧：主控端轮询取一批 VP8 编码帧（protobuf Message.video_frame.vp8s）
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let sid = jstr(Some(&v), "session");
            if sid.is_empty() { json_ok(stream, serde_json::json!({"ok": false, "error": "先选远控会话"})); return; }
            let addr = match remote_target_addr(&store, home, &v, &sid) {
                Some(a) => a,
                None => { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到被控端地址"})); return; }
            };
            let max = v.get("max").and_then(|x| x.as_u64()).unwrap_or(800).clamp(320, 1280);
            let mut sess = match link::dial(&addr, id) {
                Ok(s) => s,
                Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("连不上 {addr}: {e}")})); return; }
            };
            let want_key = v.get("key").and_then(|x| x.as_bool()).unwrap_or(false);
            let _ = sess.send_value(&frame("rc_frames", serde_json::json!({"session_id": sid, "max": max, "key": want_key})));
            match sess.recv_value(10) {
                Ok(r) if crate::proto::frame_kind(&r) == Some("rc_frames_resp") => {
                    let p = crate::proto::frame_payload(&r).unwrap_or_default();
                    if p.get("ok").and_then(|x| x.as_bool()) != Some(true) {
                        let reason = p.get("error").and_then(|x| x.as_str()).or_else(|| p.get("reason").and_then(|x| x.as_str())).unwrap_or("取帧失败");
                        json_ok(stream, serde_json::json!({"ok": false, "error": reason}));
                    } else {
                        json_ok(stream, p.clone());
                    }
                }
                Ok(_) => json_ok(stream, serde_json::json!({"ok": false, "error": "对方返回了意外响应"})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("等待编码帧失败：{e}")})),
            }
        }
        // 分块增量帧：给应用内全屏观看窗口（Windows 原生）用；纯 Rust 抓屏，无 ffmpeg 依赖
        ("POST", "/api/remote/tiles") | ("POST", "/api/rc/dfr") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let sid = { let s = jstr(Some(&v), "session"); if s.is_empty() { jstr(Some(&v), "session_id") } else { s } };
            if sid.is_empty() { json_ok(stream, serde_json::json!({"ok": false, "error": "先选远控会话"})); return; }
            let addr = match remote_target_addr(&store, home, &v, &sid) {
                Some(a) => a,
                None => { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到被控端地址"})); return; }
            };
            let max = v.get("max").and_then(|x| x.as_u64()).unwrap_or(960).clamp(320, 1600);
            let mut sess = match link::dial(&addr, id) {
                Ok(s) => s,
                Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("连不上 {addr}: {e}")})); return; }
            };
            let force = v.get("full").and_then(|x| x.as_bool()).unwrap_or(false);
            let _ = sess.send_value(&frame("rc_dfr", serde_json::json!({"session_id": sid, "max": max, "full": force})));
            match sess.recv_value(10) {
                Ok(r) if crate::proto::frame_kind(&r) == Some("rc_dfr_resp") => {
                    let p = crate::proto::frame_payload(&r).unwrap_or_default();
                    if p.get("ok").and_then(|x| x.as_bool()) == Some(true) {
                        json_ok(stream, p.clone())
                    } else {
                        let reason = p.get("error").and_then(|x| x.as_str()).or_else(|| p.get("reason").and_then(|x| x.as_str())).unwrap_or("取帧失败");
                        json_ok(stream, serde_json::json!({"ok": false, "error": reason}))
                    }
                }
                Ok(_) => json_ok(stream, serde_json::json!({"ok": false, "error": "对方返回了意外响应"})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("等待画面帧失败：{e}")})),
            }
        }
        ("POST", "/api/remote/join") => {
            // 短码加入：只填 6 位邀请码 → 到主机取签名邀请 → 发起远控会话
            use crate::remote::Invite;
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let addr = match remote_target_addr(&store, home, &v, "") {
                Some(a) => a,
                None => { json_ok(stream, serde_json::json!({"ok": false, "error": "先选对方/好友，或填对方地址"})); return; }
            };
            let code = jstr(Some(&v), "code").trim().to_uppercase();
            if code.len() != 6 {
                json_ok(stream, serde_json::json!({"ok": false, "error": "邀请码是 6 位字母数字"}));
                return;
            }
            let mut sess = match link::dial(&addr, id) {
                Ok(s) => s,
                Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("连不上 {addr}: {e}")})); return; }
            };
            let _ = sess.send_value(&frame("rc_inv_fetch", serde_json::json!({"code": code})));
            let inv: Invite = match sess.recv_value(10) {
                Ok(r) if crate::proto::frame_kind(&r) == Some("rc_inv_resp") => {
                    let p = crate::proto::frame_payload(&r).unwrap_or_default();
                    if p.get("ok").and_then(|x| x.as_bool()) != Some(true) {
                        let reason = p.get("reason").and_then(|x| x.as_str()).unwrap_or("not_found");
                        let msg = match reason { "expired" => "邀请码已过期", "not_found" => "邀请码不存在或已失效", "bad_code" => "邀请码格式不对", _ => "取邀请失败" };
                        json_ok(stream, serde_json::json!({"ok": false, "error": msg}));
                        return;
                    }
                    match serde_json::from_value::<Invite>(p.get("invite").cloned().unwrap_or_default()) {
                        Ok(i) => i,
                        Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("邀请解析失败：{e}")})); return; }
                    }
                }
                Ok(_) => { json_ok(stream, serde_json::json!({"ok": false, "error": "对方返回了意外响应"})); return; }
                Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("等待邀请失败：{e}")})); return; }
            };
            if !inv.verify() { json_ok(stream, serde_json::json!({"ok": false, "error": "邀请签名校验失败"})); return; }
            if inv.expired() { json_ok(stream, serde_json::json!({"ok": false, "error": "邀请已过期"})); return; }
            accept_remote_session(stream, &store, id, &mut sess, inv, "remote_join_ok", &format!(" code={code}"));
        }
        ("GET", "/api/remote/inproc") => {
            let mode = store.config_get("remote_engine_mode").unwrap_or_else(|| crate::rd::inproc::MODE_DEFAULT.to_string());
            json_ok(stream, crate::rd::inproc::info(&mode));
        }
        ("POST", "/api/remote/mode") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mode = crate::rd::inproc::normalize_mode(jstr(Some(&v), "mode").as_str());
            let _ = store.config_set("remote_engine_mode", mode);
            store.log("info", "remote_mode", mode);
            json_ok(stream, crate::rd::inproc::info(mode));
        }
        ("GET", "/api/remote/engine") => {
            json_ok(stream, crate::rdengine::info(&home));
        }
        ("POST", "/api/remote/engine/install") => {
            match crate::rdengine::install(&home) {
                Ok(p) => json_ok(stream, serde_json::json!({
                    "ok": true, "path": p.to_string_lossy(), "info": crate::rdengine::info(&home)
                })),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/remote/engine/start") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let fullscreen = v.get("fullscreen").and_then(|x| x.as_bool()).unwrap_or(true);
            // 默认改为应用内内置远控：只有用户显式切到 external 才允许启动外部 RustDesk 窗口
            let mode = store.config_get("remote_engine_mode").unwrap_or_else(|| crate::rd::inproc::MODE_DEFAULT.to_string());
            if crate::rd::inproc::normalize_mode(&mode) != crate::rd::inproc::MODE_EXTERNAL {
                json_ok(stream, serde_json::json!({"ok": false, "mode": crate::rd::inproc::MODE_INTERNAL,
                    "error": "已启用应用内内置远控：请在「远控」面板里生成/输入 6 位码联机，不再打开外部 RustDesk 窗口"}));
                return;
            }
            match crate::rdengine::start_with_options(&home, fullscreen) {
                Ok(pid) => json_ok(stream, serde_json::json!({
                    "ok": true, "pid": pid, "fullscreen": fullscreen,
                    "mode": crate::rd::inproc::MODE_EXTERNAL,
                    "info": crate::rdengine::info(&home)
                })),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/remote/engine/stop") => {
            match crate::rdengine::stop() {
                Ok(k) => json_ok(stream, serde_json::json!({
                    "ok": true, "stopped": k, "info": crate::rdengine::info(&home)
                })),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/remote/invite") => {
            use crate::remote::{Invite, Permission};
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            // 安全整改：默认只给「仅观看」，键鼠注入权限必须显式选择 control/temp 才授予
            let perm = match jstr(Some(&v), "perm").as_str() {
                "control" => Permission::Control,
                "temp" => Permission::TempControl,
                _ => Permission::ViewOnly,
            };
            let ttl = v.get("ttl").and_then(|x| x.as_i64()).unwrap_or(600);
            let inv = Invite::create(id, perm, ttl);
            let path = home.join(format!("{}.json", inv.invite_id));
            let inv_json = serde_json::to_string(&inv).unwrap_or_default();
            let _ = std::fs::write(&path, &inv_json);
            // 6 位短邀请码：映射文件 rc_code_<CODE>.json，对方只报码，主机经加密会话回传完整签名邀请
            use rand::RngCore;
            let alphabet = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
            let mut rng = rand::thread_rng();
            let mut code = String::new();
            for _ in 0..6 { code.push(alphabet[(rng.next_u32() as usize) % alphabet.len()] as char); }
            let _ = std::fs::write(home.join(format!("rc_code_{code}.json")), &inv_json);
            store.log("info", "remote_invite", &format!("{} {} code={code}", inv.invite_id, inv.permission.as_str()));
            json_ok(stream, serde_json::json!({
                "ok": true,
                "code": code,
                "invite_id": inv.invite_id,
                "permission": inv.permission.as_str(),
                "expires_at": inv.expires_at,
                "file": path.to_string_lossy(),
                "invite": inv,
            }));
        }
        ("POST", "/api/remote/clip") => {
            // 远控剪贴板：读/写被控端系统剪贴板（文本，上限 64KB；写入遵循会话权限）
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let sid = jstr(Some(&v), "session");
            let op = jstr(Some(&v), "op").trim().to_ascii_lowercase();
            if sid.is_empty() { json_ok(stream, serde_json::json!({"ok": false, "error": "缺少 session"})); return; }
            if op != "get" && op != "set" { json_ok(stream, serde_json::json!({"ok": false, "error": "op 只能是 get 或 set"})); return; }
            let addr = match remote_target_addr(&store, home, &v, &sid) {
                Some(a) => a,
                None => { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到被控端地址：先选会话或填地址"})); return; }
            };
            let mut sess = match link::dial(&addr, id) {
                Ok(s) => s,
                Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("连不上 {addr}: {e}")})); return; }
            };
            let (kind, payload) = if op == "get" {
                ("rc_clip_get", serde_json::json!({"session_id": sid}))
            } else {
                let text = v.get("text").and_then(|x| x.as_str()).unwrap_or("");
                use crate::rd::proto::{Clipboard, Message};
                let wire = crate::rd::capture::base64(&Message::Clipboard(Clipboard::text(text)).encode());
                ("rc_clip_set", serde_json::json!({"session_id": sid, "text": text, "m": wire}))
            };
            let _ = sess.send_value(&frame(kind, payload));
            match sess.recv_value(10) {
                Ok(r) if crate::proto::frame_kind(&r) == Some("rc_clip_resp") => {
                    let p = crate::proto::frame_payload(&r).unwrap_or_default();
                    if p.get("ok").and_then(|x| x.as_bool()) == Some(true) {
                        json_ok(stream, p.clone());
                    } else {
                        let reason = p.get("reason").and_then(|x| x.as_str()).unwrap_or("failed");
                        let msg = p.get("error").and_then(|x| x.as_str()).map(|x| x.to_string()).unwrap_or_else(|| match reason {
                            "permission_denied" => "没有权限或会话已失效".to_string(),
                            "no_session" => "会话不存在或已过期".to_string(),
                            other => format!("剪贴板操作失败：{other}"),
                        });
                        json_ok(stream, serde_json::json!({"ok": false, "error": msg}));
                    }
                }
                Ok(_) => json_ok(stream, serde_json::json!({"ok": false, "error": "对方返回了意外响应"})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("等待剪贴板结果失败：{e}")})),
            }
        }
        ("GET", "/api/remote/sessions") => {
            let list: Vec<serde_json::Value> = store
                .remote_sessions()
                .into_iter()
                .map(|(sid, host, guest, perm, state, expire, consumed, actions)| {
                    serde_json::json!({"session_id": sid, "host": host, "guest": guest,
                        "permission": perm, "state": state, "expires_at": expire,
                        "consumed": consumed, "input_actions": actions})
                })
                .collect();
            json_ok(stream, serde_json::json!({"ok": true, "sessions": list}));
        }
        ("POST", "/api/remote/end") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let to = jstr(Some(&v), "to");
            let sid = jstr(Some(&v), "session");
            if sid.is_empty() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "会话 ID 不能为空"}));
                return;
            }
            let mut sent = false;
            if !to.is_empty() {
                if let Ok(mut s) = link::dial(&to, id) {
                    sent = s
                        .send_value(&json!({"t": "remote_bye", "p": {"session_id": sid}, "ts": crate::now()}))
                        .is_ok();
                }
            }
            store.log("info", "remote_end_ui", &format!("{sid} sent={sent}"));
            json_ok(stream, serde_json::json!({"ok": true, "sent": sent, "session": sid}));
        }
        // ---------------- 3.3.1 文件夹共享（远控对方文件夹） ----------------
        ("GET", "/api/shares") => {
            let list: Vec<serde_json::Value> = store.shares().into_iter().map(|(sid, path, name, mode, allowed, ts)| {
                let allowed_v: serde_json::Value = serde_json::from_str(&allowed).unwrap_or_else(|_| serde_json::json!([]));
                serde_json::json!({"id": sid, "path": path, "name": name, "mode": mode, "allowed": allowed_v, "created_at": ts})
            }).collect();
            json_ok(stream, serde_json::json!({"ok": true, "shares": list}));
        }
        ("POST", "/api/shares") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let path = jstr(Some(&v), "path");
            let mode = if jstr(Some(&v), "mode") == "rw" { "rw" } else { "ro" };
            let mut name = jstr(Some(&v), "name");
            let p = std::path::Path::new(&path);
            if path.is_empty() || !p.is_dir() {
                json_ok(stream, serde_json::json!({"ok": false, "error": "共享路径不存在或不是文件夹"}));
                return;
            }
            if name.is_empty() {
                name = p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "共享文件夹".into());
            }
            let allowed: Vec<String> = match v.get("allowed") {
                Some(serde_json::Value::Array(a)) => a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                Some(serde_json::Value::String(t)) => t.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                _ => vec![],
            };
            // 允许用户填 ID 前缀：解析成完整 peer_id
            let contacts = store.contacts().unwrap_or_default();
            let full: Vec<String> = allowed.into_iter().map(|a| contacts.iter().find(|c| c.peer_id == a || c.peer_id.starts_with(&a)).map(|c| c.peer_id.clone()).unwrap_or(a)).collect();
            let abs = std::fs::canonicalize(p).map(|x| x.to_string_lossy().to_string()).unwrap_or(path);
            let id_hex = format!("sh-{:08x}", (crate::now() as u32) ^ (std::process::id().wrapping_mul(2654435761)));
            store.save_share(&id_hex, &abs, &name, mode, &serde_json::to_string(&full).unwrap_or_else(|_| "[]".into()));
            store.log("info", "share_add", &format!("{} {} {} {:?}", id_hex, abs, mode, full));
            json_ok(stream, serde_json::json!({"ok": true, "id": id_hex, "path": abs, "name": name, "mode": mode, "allowed": full}));
        }
        ("POST", "/api/shares/delete") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let sid = jstr(Some(&v), "id");
            if sid.is_empty() { json_ok(stream, serde_json::json!({"ok": false, "error": "缺少 id"})); return; }
            store.remove_share(&sid);
            json_ok(stream, serde_json::json!({"ok": true}));
        }
        ("GET", "/api/shares/remote") => {
            let conv = query.split('&').find_map(|kv| kv.strip_prefix("conv=")).map(|x| url_decode(x)).unwrap_or_default();
            let Some(addr) = resolve_addr(&store, home, &conv) else { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到对方地址"})); return; };
            match crate::folder::list_shares(&addr, id) {
                Ok(list) => json_ok(stream, serde_json::json!({"ok": true, "shares": list})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/share/list") => {
            let qv = |k: &str| -> String { query.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(|x| url_decode(x)).unwrap_or_default() };
            let (conv, share, rel) = (qv("conv"), qv("share"), qv("path"));
            let Some(addr) = resolve_addr(&store, home, &conv) else { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到对方地址"})); return; };
            match crate::folder::list_dir(&addr, id, &share, &rel) {
                Ok(v) => json_ok(stream, v),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/share/download") => {
            let qv = |k: &str| -> String { query.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(|x| url_decode(x)).unwrap_or_default() };
            let (conv, share, rel) = (qv("conv"), qv("share"), qv("path"));
            let Some(addr) = resolve_addr(&store, home, &conv) else { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到对方地址"})); return; };
            match crate::folder::download(&addr, id, home, &share, &rel) {
                Ok((local, orig, size)) => {
                    store.log("info", "share_download", &format!("{share} {rel} -> {local} {size}B"));
                    json_ok(stream, serde_json::json!({"ok": true, "local": local, "name": orig, "size": size,
                        "url": format!("/api/file/get?name={}", url_encode(&local))}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/share/upload") => {
            let qv = |k: &str| -> String { query.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(|x| url_decode(x)).unwrap_or_default() };
            let (conv, share, rel, name) = (qv("conv"), qv("share"), qv("path"), qv("name"));
            if name.is_empty() { json_ok(stream, serde_json::json!({"ok": false, "error": "缺少文件名"})); return; }
            let Some(addr) = resolve_addr(&store, home, &conv) else { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到对方地址"})); return; };
            let target = if rel.trim().is_empty() { name.clone() } else { format!("{}/{}", rel.trim_end_matches('/'), name) };
            match crate::folder::upload(&addr, id, &share, &target, &body) {
                Ok(v) => { store.log("info", "share_upload", &format!("{share} {target} {}B", body.len())); json_ok(stream, v); }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/share/mkdir") | ("POST", "/api/share/delete") | ("POST", "/api/share/rename") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let (conv, share, rel) = (jstr(Some(&v), "conv"), jstr(Some(&v), "share"), jstr(Some(&v), "path"));
            let Some(addr) = resolve_addr(&store, home, &conv) else { json_ok(stream, serde_json::json!({"ok": false, "error": "找不到对方地址"})); return; };
            let res = if path == "/api/share/mkdir" { crate::folder::mkdir(&addr, id, &share, &rel) }
                else if path == "/api/share/delete" { crate::folder::delete(&addr, id, &share, &rel) }
                else { crate::folder::rename(&addr, id, &share, &rel, &jstr(Some(&v), "to")) };
            match res {
                Ok(v) => json_ok(stream, v),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        // ---------------- 3.3.1 共享文件夹挂载到本地 ----------------
        ("GET", "/api/mounts") => {
            let list: Vec<serde_json::Value> = crate::mount::load(home).iter().map(crate::mount::view).collect();
            json_ok(stream, serde_json::json!({"ok": true, "mounts": list, "root": crate::mount::default_root(home).to_string_lossy()}));
        }
        // 把好友的某个共享文件夹挂载到本地：建目录（Windows 再映射盘符）→ 后台立刻开始首轮同步
        ("POST", "/api/mounts") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let conv = { let c = jstr(Some(&v), "conv"); if c.is_empty() { jstr(Some(&v), "to") } else { c } };
            let share = jstr(Some(&v), "share");
            if share.is_empty() { json_ok(stream, serde_json::json!({"ok": false, "error": "缺少共享 ID（share）"})); return; }
            let Some(addr) = resolve_addr(&store, home, &conv).or_else(|| { if conv.contains(':') { Some(conv.clone()) } else { None } }) else {
                json_ok(stream, serde_json::json!({"ok": false, "error": "找不到对方地址（请先选好友并保持在线）"})); return;
            };
            // 从远端共享列表取名字与读写能力；取不到就用界面传来的
            let mut share_name = jstr(Some(&v), "name");
            let mut rw = v.get("rw").and_then(|x| x.as_bool()).unwrap_or(false);
            if let Ok(list) = crate::folder::list_shares(&addr, id) {
                if let Some(it) = list.iter().find(|x| x.get("id").and_then(|y| y.as_str()) == Some(share.as_str())) {
                    if share_name.is_empty() { share_name = it.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(); }
                    rw = it.get("mode").and_then(|x| x.as_str()) == Some("rw");
                }
            }
            if share_name.is_empty() { share_name = "共享文件夹".into(); }
            let peer_name = jstr(Some(&v), "peer_name");
            match crate::mount::create(home, id, &conv, &addr, &peer_name, &share, &share_name, rw) {
                Ok(m) => {
                    // 首轮同步放后台线程，接口立刻返回
                    let id2 = id.clone(); let home2 = home.to_path_buf(); let mid = m.id.clone();
                    let _ = std::thread::Builder::new().name("fxqe-mount-first".into()).stack_size(16 * 1024 * 1024).spawn(move || {
                        let _ = crate::mount::sync_by_id(&home2, &id2, &mid);
                    });
                    store.log("info", "mount_add", &format!("{} {} -> {}", m.share, m.share_name, m.local_dir));
                    json_ok(stream, serde_json::json!({"ok": true, "mount": crate::mount::view(&m), "syncing": true}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/mounts/sync") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mid = jstr(Some(&v), "id");
            if mid.is_empty() { json_ok(stream, serde_json::json!({"ok": false, "error": "缺少挂载 id"})); return; }
            match crate::mount::sync_by_id(home, id, &mid) {
                Ok(r) => json_ok(stream, r),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        // 取消挂载：卸掉 Windows 盘符；remove=true 时同时删除挂载记录（本地已同步下来的文件默认保留）
        ("POST", "/api/mounts/unmount") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mid = jstr(Some(&v), "id");
            let remove = v.get("remove").and_then(|x| x.as_bool()).unwrap_or(false);
            if mid.is_empty() { json_ok(stream, serde_json::json!({"ok": false, "error": "缺少挂载 id"})); return; }
            match crate::mount::unmount(home, &mid, remove) {
                Ok(()) => json_ok(stream, serde_json::json!({"ok": true})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        // 在系统文件管理器里打开挂载目录（Windows 会打开映射的盘符）
        ("POST", "/api/mounts/open") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mid = jstr(Some(&v), "id");
            let Some(m) = crate::mount::load(home).into_iter().find(|m| m.id == mid) else {
                json_ok(stream, serde_json::json!({"ok": false, "error": "没有这个挂载"})); return;
            };
            let target = if cfg!(windows) && !m.letter.is_empty() { std::path::PathBuf::from(format!("{}:\\", m.letter)) } else { std::path::PathBuf::from(&m.local_dir) };
            match crate::call::open_external(&target) {
                Ok(()) => json_ok(stream, serde_json::json!({"ok": true, "path": target.to_string_lossy()})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": format!("打开失败：{e}")})),
            }
        }
        ("POST", "/api/mounts/auto") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mid = jstr(Some(&v), "id");
            let on = v.get("on").and_then(|x| x.as_bool()).unwrap_or(true);
            match crate::mount::set_auto_sync(home, &mid, on) {
                Ok(()) => json_ok(stream, serde_json::json!({"ok": true})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/nodes") => {
            let list = crate::nodes::load(home);
            json_ok(stream, serde_json::json!({"ok": true, "nodes": list}));
        }
        ("POST", "/api/nodes") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let Some(arr) = v.get("nodes").and_then(|x| x.as_array()) else {
                json_ok(stream, serde_json::json!({"ok": false, "error": "缺少 nodes"}));
                return;
            };
            let mut list: Vec<crate::nodes::NodeEntry> = Vec::new();
            for it in arr {
                if let Ok(n) = serde_json::from_value::<crate::nodes::NodeEntry>(it.clone()) {
                    list.push(n);
                }
            }
            match crate::nodes::save(&home, &list) {
                Ok(_) => {
                    store.log("info", "nodes_saved_ui", &format!("{} 条", list.len()));
                    let issues = crate::nodes::validate(&home);
                    json_ok(stream, serde_json::json!({"ok": true, "count": list.len(), "issues": issues}));
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e.to_string()})),
            }
        }
        ("POST", "/api/nodes/probe") => {
            let rows = crate::nodes::probe_all(&home, 1200);
            let list: Vec<serde_json::Value> = rows
                .iter()
                .map(|r| {
                    serde_json::json!({
                        "url": r.url,
                        "tcp": r.scheme_tcp,
                        "rtt": r.rtt,
                        "state": match (r.scheme_tcp, r.rtt) {
                            (false, _) => "unknown",
                            (true, Some(_)) => "ok",
                            (true, None) => "down",
                        }
                    })
                })
                .collect();
            json_ok(stream, serde_json::json!({"ok": true, "probe": list}));
        }
        ("GET", "/api/sos") => {
            let items: Vec<serde_json::Value> = crate::sos::list(home, 30).into_iter().map(|e| {
                serde_json::json!({"id": e.id, "lat": e.lat, "lon": e.lon, "accuracy": e.accuracy, "note": e.note, "ts": e.ts, "name": e.name, "map_url": crate::sos::amap_url(e.lat, e.lon)})
            }).collect();
            json_ok(stream, serde_json::json!({"ok": true, "items": items}));
        }
        ("POST", "/api/sos") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let lat = v.get("lat").and_then(|x| x.as_f64()).unwrap_or(f64::NAN);
            let lon = v.get("lon").and_then(|x| x.as_f64()).unwrap_or(f64::NAN);
            let acc = v.get("accuracy").and_then(|x| x.as_f64());
            let note = v.get("note").and_then(|x| x.as_str()).unwrap_or("");
            let my_name = store.config_get("nickname").unwrap_or_else(|| "我".into());
            let ev = match crate::sos::new_event(&my_name, lat, lon, acc, note) {
                Ok(e) => e, Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": e})); return; }
            };
            let text = crate::sos::format_text(&ev);
            if let Err(e) = crate::sos::save(home, &ev) { store.log("warn", "sos_save_fail", &e); }
            let target = jstr(Some(&v), "target");
            let target = if target.is_empty() { "__all__".to_string() } else { target };
            let mut sent = Vec::new();
            let mut failed = Vec::new();
            let mut ok_count = 0usize;
            let contacts = store.contacts().unwrap_or_default();
            if target == "__all__" || !target.starts_with("g:") {
                let only_friend = target != "__all__" && !target.is_empty();
                for c in &contacts {
                    if only_friend && c.peer_id != target { continue; }
                    let nm = c.name.clone().unwrap_or_else(|| c.peer_id[..c.peer_id.len().min(8)].to_string());
                    match sos_send_friend(&store, home, id, c, &text) {
                        Ok(u) => { ok_count += 1; sent.push(serde_json::json!({"kind":"friend","id":c.peer_id,"name":nm,"uuid":u,"state":"delivered"})); }
                        Err(e) => { failed.push(serde_json::json!({"kind":"friend","id":c.peer_id,"name":nm,"error":e})); }
                    }
                }
                if only_friend && !contacts.iter().any(|c| c.peer_id == target) {
                    failed.push(serde_json::json!({"kind":"friend","id":target,"error":"不在好友列表里"}));
                }
            }
            if target == "__all__" || target.starts_with("g:") {
                let gid = if target == "__all__" { String::new() } else { target.trim_start_matches("g:").to_string() };
                for g in store.groups() {
                    if !gid.is_empty() && g.id != gid { continue; }
                    let nm = g.name.clone().unwrap_or_else(|| g.id.clone());
                    match sos_send_group(&store, id, &g.id, &text) {
                        Ok(u) => { ok_count += 1; sent.push(serde_json::json!({"kind":"group","id":g.id,"name":nm,"uuid":u,"state":"queued"})); }
                        Err(e) => failed.push(serde_json::json!({"kind":"group","id":g.id,"name":nm,"error":e})),
                    }
                }
            }
            store.log("warn", "sos", &format!("{} ok={} fail={}", ev.id, ok_count, failed.len()));
            json_ok(stream, serde_json::json!({"ok": true, "event": ev, "text": text, "map_url": crate::sos::amap_url(ev.lat, ev.lon),
                "ok_count": ok_count, "failed": failed, "sent": sent}));
        }
        ("GET", "/api/search") => {
            let _ = store.purge_expired();
            // 全局聊天记录搜索（对标 QQ/微信/Telegram 搜一搜）：解密后在本地内存过滤，只读不落盘
            let q = query.split('&').find_map(|kv| kv.strip_prefix("q=")).map(|x| url_decode(x)).unwrap_or_default();
            let conv_filter = query.split('&').find_map(|kv| kv.strip_prefix("conv=")).map(|x| url_decode(x)).unwrap_or_default();
            let kw = q.trim().to_lowercase();
            if kw.is_empty() { json_ok(stream, serde_json::json!({"ok": true, "items": [], "query": ""})); return; }
            let me = id.peer_id();
            let mut targets: Vec<(String, String, String)> = Vec::new();
            let mut sender_names: std::collections::HashMap<String, String> = std::collections::HashMap::new();
            for c in store.contacts().unwrap_or_default() {
                let nm = c.name.clone().unwrap_or_else(|| c.peer_id.chars().take(8).collect());
                sender_names.insert(c.peer_id.clone(), nm.clone());
                targets.push((c.peer_id.clone(), "friend".into(), nm));
            }
            for g in store.groups() {
                let nm = g.name.clone().unwrap_or_else(|| g.id.clone());
                targets.push((g.id.clone(), "group".into(), nm));
            }
            let mut items: Vec<serde_json::Value> = Vec::new();
            'outer: for (conv, ctype, cname) in targets {
                if !conv_filter.is_empty() && conv_filter != conv { continue; }
                let is_group = ctype == "group";
                let rows = store.messages_recent(&conv, 2000);
                for (uuid, body, _sig, sender, _pub, seq, ts, _state) in rows.into_iter().rev() {
                    let (raw, kind) = match serde_json::from_str::<crate::proto::MessageBody>(&body) {
                        Ok(b) => (b.text, if b.kind.is_empty() { "text".to_string() } else { b.kind }),
                        Err(_) => (String::new(), "text".to_string()),
                    };
                    let text = if kind == "file" {
                        format!("[文件] {raw}")
                    } else if is_group {
                        crate::simplex::display_group_text(&store.group_content_key(&conv), &conv, &raw)
                    } else if raw.starts_with(crate::doubleratchet::PREFIX) {
                        let dec = store.plain_cache_get(id, &uuid).or_else(|| crate::doubleratchet::decrypt_message(&store, id, &conv, &raw));
                        if let Some(p) = &dec { store.plain_cache_put(id, &uuid, p); }
                        dec.unwrap_or_default()
                    } else if raw.starts_with("qr1:") {
                        "[旧版加密消息：已下线]".to_string()
                    } else { raw.clone() };
                    if text.is_empty() || text.starts_with("[加密消息") { continue; }
                    if text.to_lowercase().contains(&kw) {
                        let sname = if sender == me { "我".to_string() } else { sender_names.get(&sender).cloned().unwrap_or_else(|| sender.chars().take(8).collect()) };
                        items.push(serde_json::json!({
                            "conv": conv, "type": ctype, "conv_name": cname, "uuid": uuid,
                            "sender": sender, "sender_name": sname, "mine": sender == me,
                            "text": text.chars().take(160).collect::<String>(), "ts": ts
                        }));
                        if items.len() >= 60 { break 'outer; }
                    }
                }
            }
            items.sort_by(|a, b| b["ts"].as_i64().unwrap_or(0).cmp(&a["ts"].as_i64().unwrap_or(0)));
            json_ok(stream, serde_json::json!({"ok": true, "items": items, "query": q}));
        }
        ("GET", "/api/calendar") => {
            json_ok(stream, serde_json::json!({"ok": true, "items": crate::calendar::list(home)}));
        }
        ("POST", "/api/calendar/add") => {
            let ev: crate::calendar::Event = serde_json::from_slice(&body).unwrap_or_default();
            match crate::calendar::add(home, ev) {
                Ok(e) => json_ok(stream, serde_json::json!({"ok": true, "event": e})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/calendar/update") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let id = jstr(Some(&v), "id");
            let ev: crate::calendar::Event = serde_json::from_value(v.get("event").cloned().unwrap_or_default()).unwrap_or_default();
            match crate::calendar::update(home, &id, ev) {
                Ok(e) => json_ok(stream, serde_json::json!({"ok": true, "event": e})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/calendar/remove") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            match crate::calendar::remove(home, &jstr(Some(&v), "id")) {
                Ok(()) => json_ok(stream, serde_json::json!({"ok": true})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/matrix") => {
            let c = crate::matrix::load_cfg(home);
            json_ok(stream, serde_json::json!({"ok": true, "homeserver": c.homeserver, "user_id": c.user_id, "room_id": c.room_id,
                "token_set": !c.token.is_empty(), "since": c.since}));
        }
        ("POST", "/api/matrix/config") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let old = crate::matrix::load_cfg(home);
            let token_in = jstr(Some(&v), "token");
            let token = if token_in.is_empty() { old.token.clone() } else { token_in };
            let hs = match v.get("homeserver").and_then(|x| x.as_str()) { Some(x) => x.to_string(), None => old.homeserver.clone() };
            match crate::matrix::set_config(home, &hs, &token, &jstr(Some(&v), "user_id"), &jstr(Some(&v), "room_id")) {
                Ok(c) => json_ok(stream, serde_json::json!({"ok": true, "homeserver": c.homeserver, "user_id": c.user_id, "room_id": c.room_id, "token_set": !c.token.is_empty()})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/matrix/test") => {
            match crate::matrix::whoami(home) {
                Ok(uid) => json_ok(stream, serde_json::json!({"ok": true, "user_id": uid})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/matrix/join") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            match crate::matrix::join_room(home, &jstr(Some(&v), "room")) {
                Ok(rid) => json_ok(stream, serde_json::json!({"ok": true, "room_id": rid})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/matrix/send") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            match crate::matrix::send_text(home, &jstr(Some(&v), "room"), &jstr(Some(&v), "text")) {
                Ok(eid) => json_ok(stream, serde_json::json!({"ok": true, "event_id": eid})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/matrix/sync") => {
            match crate::matrix::sync(home) {
                Ok(v) => json_ok(stream, v),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/matrix/history") => {
            json_ok(stream, serde_json::json!({"ok": true, "items": crate::matrix::history(home)}));
        }
        ("POST", "/api/matrix/clear") => {
            match crate::matrix::clear(home) {
                Ok(()) => json_ok(stream, serde_json::json!({"ok": true})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/clipboard") => {
            match crate::clipboard::get_text() {
                Ok(text) => json_ok(stream, serde_json::json!({"ok": true, "text": text})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/clipboard") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let text = v.get("text").and_then(|x| x.as_str()).unwrap_or("");
            match crate::clipboard::set_text(text) {
                Ok(()) => json_ok(stream, serde_json::json!({"ok": true})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/miniapps/sdk.js") => {
            respond(stream, "200 OK", "application/javascript; charset=utf-8", crate::miniapp::SDK_JS.as_bytes());
        }
        ("GET", "/api/miniapps") => {
            let apps: Vec<serde_json::Value> = crate::miniapp::list(home).into_iter().map(|m| {
                let has_wasm = crate::miniapp::list_files(home, &m.id).map(|fs| fs.iter().any(|f| f.path.ends_with(".wasm"))).unwrap_or(false);
                serde_json::json!({"id": m.id, "name": m.name, "version": m.version, "description": m.description,
                    "author": m.author, "entry": m.entry, "permissions": m.permissions, "icon": m.icon, "builtin": m.builtin,
                    "category": m.category, "domains": m.domains, "tab_bar": m.tab_bar, "has_wasm": has_wasm,
                    "url": format!("/miniapps/{}/{}", m.id, m.entry)})
            }).collect();
            json_ok(stream, serde_json::json!({"ok": true, "apps": apps, "api_version": "2.1",
                "api": {"sdk": "/api/miniapps/sdk.js", "list": "GET /api/miniapps", "register": "POST /api/miniapps/register",
                    "remove": "POST /api/miniapps/remove", "storage": "POST /api/miniapps/storage",
                    "files": "GET /api/miniapps/files?id= / POST /api/miniapps/file / POST /api/miniapps/file/delete",
                    "wasm": "GET /api/miniapps/file_b64?id=&path= / POST /api/miniapps/file_b64",
                    "export": "GET /api/miniapps/export?id=", "import": "POST /api/miniapps/import"},
                "permissions": ["chat.read", "chat.send", "sos", "storage", "network", "clipboard", "location", "media"],
                "capabilities": ["host_info", "me", "friends", "groups", "theme", "system_info", "send_message", "sos",
                    "storage_get", "storage_set", "storage_keys", "storage_clear", "toast", "ui_toast", "modal", "action_sheet",
                    "loading", "nav_title", "navigate", "route_info", "get_location", "open_location", "clipboard_get", "clipboard_set",
                    "choose_image", "choose_file", "ui_preview", "request", "wasm_file", "loadWasm",
                    "event:theme", "event:appShow", "event:appHide", "event:resize"]}));
        }
        ("POST", "/api/miniapps/register") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mval = v.get("manifest").cloned().unwrap_or_else(|| v.clone());
            let mut m: crate::miniapp::Manifest = match serde_json::from_value(mval) {
                Ok(x) => x, Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("manifest 格式不对：{e}")})); return; }
            };
            if m.id.is_empty() { m.id = jstr(Some(&v), "id"); }
            if m.name.is_empty() { m.name = jstr(Some(&v), "name"); }
            let html = v.get("html").and_then(|x| x.as_str());
            let extra_files = v.get("files").cloned();
            match crate::miniapp::register(home, m, html) {
                Ok(saved) => {
                    let mut file_err: Option<String> = None;
                    if let Some(serde_json::Value::Object(map)) = extra_files {
                        for (path, val) in map {
                            if let Some(txt) = val.as_str() {
                                if let Err(e) = crate::miniapp::write_file(home, &saved.id, &path, txt) { file_err = Some(format!("{path}：{e}")); break; }
                            }
                        }
                    }
                    if file_err.is_none() {
                        if let Some(serde_json::Value::Object(map)) = v.get("binary_files").cloned() {
                            for (path, val) in map {
                                if let Some(b64) = val.as_str() {
                                    if let Err(e) = crate::miniapp::write_wasm_b64(home, &saved.id, &path, b64) { file_err = Some(format!("{path}：{e}")); break; }
                                }
                            }
                        }
                    }
                    if let Some(e) = file_err { json_ok(stream, serde_json::json!({"ok": false, "error": e})); return; }
                    store.log("info", "miniapp_register", &format!("{} v{}", saved.id, saved.version));
                    json_ok(stream, serde_json::json!({"ok": true, "app": saved, "url": format!("/miniapps/{}/{}", saved.id, saved.entry)})) }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/miniapps/files") => {
            let id = query.split('&').find_map(|kv| kv.strip_prefix("id=")).map(|x| url_decode(x)).unwrap_or_default();
            match crate::miniapp::list_files(home, &id) {
                Ok(files) => json_ok(stream, serde_json::json!({"ok": true, "files": files})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/miniapps/file") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let id = jstr(Some(&v), "id"); let path = jstr(Some(&v), "path");
            let content = v.get("content").and_then(|x| x.as_str()).unwrap_or("");
            match crate::miniapp::write_file(home, &id, &path, content) {
                Ok(()) => json_ok(stream, serde_json::json!({"ok": true})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/miniapps/file_b64") => {
            let id = query.split('&').find_map(|kv| kv.strip_prefix("id=")).map(|x| url_decode(x)).unwrap_or_default();
            let path = query.split('&').find_map(|kv| kv.strip_prefix("path=")).map(|x| url_decode(x)).unwrap_or_default();
            match crate::miniapp::read_wasm(home, &id, &path) {
                Ok(bytes) => json_ok(stream, serde_json::json!({"ok": true, "data": crate::miniapp::b64_encode(&bytes), "size": bytes.len()})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/miniapps/file_b64") => {
            // 上传 WASM 二进制（Base64）：{id,path,data}；单个 ≤ 2MB
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let id = jstr(Some(&v), "id"); let path = jstr(Some(&v), "path");
            let data = v.get("data").or_else(|| v.get("b64")).and_then(|x| x.as_str()).unwrap_or("");
            match crate::miniapp::write_wasm_b64(home, &id, &path, data) {
                Ok(size) => json_ok(stream, serde_json::json!({"ok": true, "size": size})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/miniapps/file/delete") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let id = jstr(Some(&v), "id"); let path = jstr(Some(&v), "path");
            match crate::miniapp::delete_file(home, &id, &path) {
                Ok(()) => json_ok(stream, serde_json::json!({"ok": true})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("GET", "/api/miniapps/export") => {
            let id = query.split('&').find_map(|kv| kv.strip_prefix("id=")).map(|x| url_decode(x)).unwrap_or_default();
            match crate::miniapp::export_bundle(home, &id) {
                Ok(b) => json_ok(stream, serde_json::json!({"ok": true, "bundle": b})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/miniapps/import") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let b = v.get("bundle").cloned().unwrap_or(v);
            let mval = b.get("manifest").cloned().unwrap_or(serde_json::Value::Null);
            let mut m: crate::miniapp::Manifest = match serde_json::from_value(mval) {
                Ok(x) => x, Err(e) => { json_ok(stream, serde_json::json!({"ok": false, "error": format!("导入包 manifest 格式不对：{e}")})); return; }
            };
            m.builtin = false;
            let files = b.get("files").cloned().unwrap_or(serde_json::Value::Null);
            let binary_files = b.get("binary_files").cloned().unwrap_or(serde_json::Value::Null);
            match crate::miniapp::register(home, m, None) {
                Ok(saved) => {
                    let mut file_err: Option<String> = None;
                    if let serde_json::Value::Object(map) = files {
                        for (path, val) in map {
                            if let Some(txt) = val.as_str() {
                                if let Err(e) = crate::miniapp::write_file(home, &saved.id, &path, txt) { file_err = Some(format!("{path}：{e}")); break; }
                            }
                        }
                    }
                    if file_err.is_none() {
                        if let serde_json::Value::Object(map) = binary_files {
                            for (path, val) in map {
                                if let Some(b64) = val.as_str() {
                                    if let Err(e) = crate::miniapp::write_wasm_b64(home, &saved.id, &path, b64) { file_err = Some(format!("{path}：{e}")); break; }
                                }
                            }
                        }
                    }
                    if let Some(e) = file_err { json_ok(stream, serde_json::json!({"ok": false, "error": e})); return; }
                    store.log("info", "miniapp_import", &format!("{} v{}", saved.id, saved.version));
                    json_ok(stream, serde_json::json!({"ok": true, "app": saved, "url": format!("/miniapps/{}/{}", saved.id, saved.entry)}))
                }
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/miniapps/remove") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let id = jstr(Some(&v), "id");
            match crate::miniapp::remove(home, &id) {
                Ok(()) => json_ok(stream, serde_json::json!({"ok": true})),
                Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
            }
        }
        ("POST", "/api/miniapps/storage") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let id = jstr(Some(&v), "id");
            let key = jstr(Some(&v), "key");
            let Some(m) = crate::miniapp::load_manifest(home, &id) else { json_ok(stream, serde_json::json!({"ok": false, "error": "小程序不存在"})); return; };
            if !m.permissions.iter().any(|p| p == "storage") { json_ok(stream, serde_json::json!({"ok": false, "error": "该小程序没有 storage 权限"})); return; }
            let act = jstr(Some(&v), "action");
            match act.as_str() {
                "set" => match crate::miniapp::storage_set(home, &id, &key, v.get("value").cloned().unwrap_or(serde_json::Value::Null)) {
                    Ok(()) => json_ok(stream, serde_json::json!({"ok": true})),
                    Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
                },
                "keys" => match crate::miniapp::storage_keys(home, &id) {
                    Ok(keys) => json_ok(stream, serde_json::json!({"ok": true, "keys": keys})),
                    Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
                },
                "clear" => match crate::miniapp::storage_clear(home, &id) {
                    Ok(()) => json_ok(stream, serde_json::json!({"ok": true})),
                    Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
                },
                _ => match crate::miniapp::storage_get(home, &id, &key) {
                    Ok(val) => json_ok(stream, serde_json::json!({"ok": true, "value": val})),
                    Err(e) => json_ok(stream, serde_json::json!({"ok": false, "error": e})),
                },
            }
        }
        ("GET", "/api/events") => {
            let list: Vec<serde_json::Value> = store
                .recent_events(50)
                .into_iter()
                .map(|(kind, detail, ts)| serde_json::json!({"kind": kind, "detail": detail, "ts": ts}))
                .collect();
            json_ok(stream, serde_json::json!({"ok": true, "events": list}));
        }
        _ => {
            if method == "GET" && path.starts_with("/miniapps/") {
                let rest = &path["/miniapps/".len()..];
                let mut it = rest.splitn(2, '/');
                let id = it.next().unwrap_or("");
                let rel = it.next().unwrap_or("");
                match crate::miniapp::read_file(home, id, rel) {
                    Ok((bytes, ct)) => respond(stream, "200 OK", ct, &bytes),
                    Err(e) => respond(stream, "404 Not Found", "text/plain; charset=utf-8", e.as_bytes()),
                }
            } else {
                respond(stream, "404 Not Found", "text/plain", b"not found")
            }
        }
    }
}

#[cfg(test)]
mod security_gateway_tests {
    use super::*;

    #[test]
    fn token_compare_constant_time() {
        assert!(token_eq("abcdef", "abcdef"));
        assert!(!token_eq("abcdef", "abcdeg"));
        assert!(!token_eq("", ""));
        assert!(!token_eq("abc", "abcd"));
        assert!(!token_eq("", "abc"));
    }

    #[test]
    fn origin_whitelist_only_loopback_same_port() {
        assert!(origin_allowed("http://127.0.0.1:8737", 8737));
        assert!(origin_allowed("http://localhost:8737", 8737));
        assert!(origin_allowed("http://[::1]:8737", 8737));
        assert!(!origin_allowed("http://evil.example", 8737));
        assert!(!origin_allowed("http://127.0.0.1:9999", 8737));
        assert!(!origin_allowed("https://127.0.0.1:8737", 8737));
        assert!(!origin_allowed("null", 8737));
    }

    #[test]
    fn sensitive_ops_need_second_confirm() {
        for p in ["/api/remote/invite", "/api/remote/input", "/api/friends/rm", "/api/settings", "/api/file/delete"] {
            assert!(is_sensitive_api(p), "{p} should be sensitive");
        }
        for p in ["/api/send", "/api/group/send", "/api/status", "/api/messages"] {
            assert!(!is_sensitive_api(p), "{p} should not be sensitive");
        }
    }

    /// 端到端验证本机 HTTP 网关：无令牌 401、跨站 Origin 403、敏感操作无二次确认 428、带齐才放行。
    #[test]
    fn http_gateway_requires_token_origin_and_confirm() {
        let dir = std::env::temp_dir().join(format!("fxqe_gw_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let tok = ensure_api_token(&dir);
        let id = Identity::generate();
        let home = dir.clone();
        std::thread::spawn(move || {
            let _ = serve_listener(listener, id, home);
        });
        std::thread::sleep(std::time::Duration::from_millis(150));
        let raw = |req: String| -> String {
            use std::io::{Read, Write};
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out);
            String::from_utf8_lossy(&out).to_string()
        };
        // 1) 无令牌 POST → 401
        let r1 = raw("POST /api/settings HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{}".into());
        assert!(r1.starts_with("HTTP/1.1 401"), "expected 401, got {}", &r1[..40.min(r1.len())]);
        // 2) 恶意网页跨站 Origin + 正确令牌 → 403
        let r2 = raw(format!("POST /api/send HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://evil.example\r\nX-FXQE-Token: {tok}\r\nContent-Length: 2\r\n\r\n{{}}"));
        assert!(r2.starts_with("HTTP/1.1 403"), "expected 403, got {}", &r2[..40.min(r2.len())]);
        // 3) 令牌正确但敏感操作没带二次确认头 → 428
        let body = r#"{"remote_accept_enabled":false}"#;
        let r3 = raw(format!("POST /api/settings HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://127.0.0.1:{port}\r\nX-FXQE-Token: {tok}\r\nContent-Length: {}\r\n\r\n{body}", body.len()));
        assert!(r3.starts_with("HTTP/1.1 428"), "expected 428, got {}", &r3[..40.min(r3.len())]);
        // 4) 带齐令牌 + 同源 Origin + 二次确认头 → 200
        let r4 = raw(format!("POST /api/settings HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://127.0.0.1:{port}\r\nX-FXQE-Token: {tok}\r\nX-FXQE-Confirm: 1\r\nContent-Length: {}\r\n\r\n{body}", body.len()));
        assert!(r4.starts_with("HTTP/1.1 200"), "expected 200, got {}", &r4[..40.min(r4.len())]);
        // 5) 首页 HTML 注入了令牌占位符
        let r5 = raw("GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".into());
        assert!(r5.contains(&tok), "token should be injected into page");
        assert!(!r5.contains("__FXQE_TOKEN__"), "placeholder must be replaced");
        // 6) 令牌落盘文件权限 0600（unix）
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let p = dir.join("api_token");
            let md = std::fs::metadata(&p).unwrap();
            assert_eq!(md.permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
