//! “一起玩游戏”：在 FXQE 虚拟局域网里发现好友开服（不映射/转发任何公网端口）。
//!
//! 做法：
//! - 双方加好友时已经交换过 EasyTier 局域网邀请；点「一起玩游戏」后双方进入游戏模式，
//!   各自用虚拟网 IP 直接访问对方机器（EasyTier 负责 P2P/UDP 打洞或公共节点中继）。
//! - 每台 FXQE 监听 UDP 25788 作为“开服播报器”：好友来查询时，本机检查常见游戏端口
//!   （Minecraft / Terraria / Source / Palworld 等）以及用户手动登记的端口并回复。
//! - 发起方同时对本机已知虚拟网 IP 做 TCP 端口探测，即使对方 FXQE 没运行也能发现常见开服端口。
//! - EasyTier 配置默认开启 `enable_udp_broadcast_relay`，局域网广播发现类游戏也能互相看到。

use crate::identity::Identity;
use crate::store::Store;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const GAME_UDP_PORT: u16 = 25788;
pub const KEY_GAME_ACTIVE: &str = "game_active";
pub const KEY_GAME_TARGET: &str = "game_target";
pub const KEY_GAME_SERVERS: &str = "game_servers";

/// 常见局域网开服端口（TCP 可直接 connect 探测；UDP 通过本机端口占用启发式判断）
pub const KNOWN_GAMES: &[(&str, u16, &str)] = &[
    ("Minecraft Java", 25565, "tcp"),
    ("Minecraft 基岩版", 19132, "udp"),
    ("Terraria", 7777, "tcp"),
    ("CS / Source 引擎", 27015, "udp"),
    ("Palworld 幻兽帕鲁", 8211, "udp"),
    ("Stardew Valley", 24642, "udp"),
    ("Don't Starve Together", 10999, "udp"),
    ("Project Zomboid", 16261, "udp"),
    ("Valheim", 2456, "udp"),
    ("Rust", 28015, "udp"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameServer {
    #[serde(default)]
    pub game: String,
    pub port: u16,
    #[serde(default = "d_tcp")]
    pub proto: String,
    #[serde(default)]
    pub name: String,
}

fn d_tcp() -> String { "tcp".into() }

#[derive(Debug, Clone)]
struct Candidate {
    peer_id: String,
    name: String,
    ip: String,
}

pub fn active(store: &Store) -> bool {
    store.config_get(KEY_GAME_ACTIVE).map(|v| v == "1").unwrap_or(false)
}

pub fn set_active(store: &Store, on: bool, target: &str) -> Result<(), String> {
    store.config_set(KEY_GAME_ACTIVE, if on { "1" } else { "0" }).map_err(|e| e.to_string())?;
    if on {
        store.config_set(KEY_GAME_TARGET, target.trim()).ok();
    } else {
        store.config_del(KEY_GAME_TARGET).ok();
    }
    Ok(())
}

pub fn advertised_servers(store: &Store) -> Vec<GameServer> {
    store
        .config_get(KEY_GAME_SERVERS)
        .and_then(|raw| serde_json::from_str::<Vec<GameServer>>(&raw).ok())
        .unwrap_or_default()
}

fn save_servers(store: &Store, list: &[GameServer]) -> Result<(), String> {
    store
        .config_set(KEY_GAME_SERVERS, &serde_json::to_string(list).unwrap_or_else(|_| "[]".into()))
        .map_err(|e| e.to_string())
}

fn clean_text(s: &str, max: usize) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(max).collect()
}

/// 手动登记一个“我开服了”的端口（UDP 游戏或非默认端口用）
pub fn register_server(store: &Store, game: &str, port: u16, proto: &str, name: &str) -> Result<Vec<GameServer>, String> {
    if port == 0 { return Err("端口必须为 1-65535".into()); }
    let proto = match proto.trim().to_ascii_lowercase().as_str() {
        "" | "tcp" => "tcp".to_string(),
        "udp" => "udp".to_string(),
        _ => return Err("协议只能是 tcp 或 udp".into()),
    };
    let mut game = clean_text(game, 32);
    if game.is_empty() { game = "自定义服务".into(); }
    let name = clean_text(name, 32);
    let mut list = advertised_servers(store);
    let mut found = false;
    for s in &mut list {
        if s.port == port && s.proto == proto {
            s.game = game.clone();
            s.name = name.clone();
            found = true;
        }
    }
    if !found {
        list.push(GameServer { game, port, proto, name });
    }
    save_servers(store, &list)?;
    Ok(list)
}

pub fn remove_server(store: &Store, port: u16, proto: &str) -> Result<Vec<GameServer>, String> {
    let proto = if proto.trim().is_empty() { "tcp" } else { proto.trim() };
    let mut list = advertised_servers(store);
    list.retain(|s| !(s.port == port && s.proto.eq_ignore_ascii_case(proto)));
    save_servers(store, &list)?;
    Ok(list)
}

fn tcp_open(ip: &str, port: u16, timeout_ms: u64) -> bool {
    let addr = match format!("{ip}:{port}").to_socket_addrs().ok().and_then(|mut it| it.next()) {
        Some(a) => a,
        None => return false,
    };
    TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms)).is_ok()
}

/// 本机当前在监听/可播报的服务：用户手动登记的 + 自动探测到的常见游戏端口
pub fn local_servers(store: &Store) -> Vec<GameServer> {
    let mut out = advertised_servers(store);
    for (game, port, proto) in KNOWN_GAMES {
        let detected = if *proto == "tcp" {
            tcp_open("127.0.0.1", *port, 120)
        } else {
            // UDP 无法 connect 探测：端口若已被占用（bind 失败）通常说明本机有服务在监听
            UdpSocket::bind(("0.0.0.0", *port)).is_err()
        };
        if detected && !out.iter().any(|s| s.port == *port && s.proto == *proto) {
            out.push(GameServer { game: (*game).into(), port: *port, proto: (*proto).into(), name: String::new() });
        }
    }
    out
}

fn candidates(store: &Store, id: &Identity) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let contacts = store.contacts().unwrap_or_default();
    let disp = |pid: &str, fallback: &str| -> String {
        contacts
            .iter()
            .find(|c| c.peer_id == pid)
            .and_then(|c| c.name.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| fallback.to_string())
    };
    // 1) 加入了我的虚拟局域网的好友（成员表里记录了他们在我的网络里的 IP）
    for m in crate::lan::members(store) {
        if m.peer_id == id.peer_id() { continue; }
        let ip = m.ip.clone();
        if seen.insert(format!("{}|{}", m.peer_id, ip)) {
            out.push(Candidate { peer_id: m.peer_id.clone(), name: disp(&m.peer_id, &m.name), ip });
        }
    }
    // 2) 我加入的好友虚拟局域网：用好友在其自己网络里的 IP 访问对方机器
    for j in crate::lan::joined(store, id) {
        if j.owner == id.peer_id() { continue; }
        let ip = j.ip.clone();
        if seen.insert(format!("{}|{}", j.owner, ip)) {
            out.push(Candidate { peer_id: j.owner.clone(), name: disp(&j.owner, &j.owner_name), ip });
        }
    }
    out
}

fn probe_candidate(c: &Candidate) -> Vec<Value> {
    let mut found: Vec<Value> = Vec::new();
    let mut add = |game: &str, port: u16, proto: &str, source: &str, name: &str| {
        if found.iter().any(|x| x.get("port").and_then(|v| v.as_u64()) == Some(port as u64)
            && x.get("proto").and_then(|v| v.as_str()) == Some(proto)) {
            return;
        }
        found.push(json!({
            "peer_id": c.peer_id,
            "peer_name": c.name,
            "ip": c.ip,
            "game": game,
            "port": port,
            "proto": proto,
            "source": source,
            "name": name,
        }));
    };

    // A) 问对方 FXQE 的“开服播报器”
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        let _ = sock.set_read_timeout(Some(Duration::from_millis(380)));
        let nonce = format!("{:x}", crate::now() as u64 ^ (std::process::id() as u64));
        let q = format!("FXQE-GAME-Q1 {nonce}");
        if sock.send_to(q.as_bytes(), (c.ip.as_str(), GAME_UDP_PORT)).is_ok() {
            let mut buf = [0u8; 4096];
            if let Ok((n, _from)) = sock.recv_from(&mut buf) {
                if let Ok(v) = serde_json::from_slice::<Value>(&buf[..n]) {
                    if let Some(arr) = v.get("ports").and_then(|x| x.as_array()) {
                        for p in arr {
                            let game = p.get("game").and_then(|x| x.as_str()).unwrap_or("游戏服务");
                            let port = p.get("port").and_then(|x| x.as_u64()).unwrap_or(0) as u16;
                            let proto = p.get("proto").and_then(|x| x.as_str()).unwrap_or("tcp");
                            let name = p.get("name").and_then(|x| x.as_str()).unwrap_or("");
                            if port > 0 { add(game, port, proto, "好友播报", name); }
                        }
                    }
                }
            }
        }
    }

    // B) 直接探测对方常见游戏 TCP 端口（对方不开 FXQE 也能看见，例如只开了 Minecraft 服务端）
    for (game, port, proto) in KNOWN_GAMES {
        if *proto == "tcp" && tcp_open(&c.ip, *port, 160) {
            add(game, *port, "tcp", "端口探测", "");
        }
    }
    found
}

/// 扫描虚拟局域网里的好友开服情况。返回 (服务器列表, 扫描候选数)。
pub fn scan(store: &Store, id: &Identity) -> (Vec<Value>, usize) {
    let cands = candidates(store, id);
    let count = cands.len();
    let mut handles = Vec::new();
    for c in cands {
        handles.push(std::thread::spawn(move || probe_candidate(&c)));
    }
    let mut out = Vec::new();
    for h in handles {
        if let Ok(v) = h.join() { out.extend(v); }
    }
    (out, count)
}

fn responder_reply(store: &Store, id: &Identity) -> Value {
    let ports: Vec<Value> = local_servers(store)
        .into_iter()
        .map(|s| json!({"game": s.game, "port": s.port, "proto": s.proto, "name": s.name}))
        .collect();
    json!({
        "fxqe": 1,
        "peer": id.peer_id(),
        "name": store.config_get("nickname").unwrap_or_else(|| "好友".into()),
        "ports": ports,
    })
}

/// 在后台监听 UDP 25788：回答好友的开服查询（只读本机端口状态，不暴露任何密钥）
pub fn spawn_responder(home: PathBuf, id: Identity) {
    let _ = std::thread::Builder::new().name("fxqe-game-udp".into()).spawn(move || loop {
        let sock = match UdpSocket::bind(("0.0.0.0", GAME_UDP_PORT)) {
            Ok(s) => s,
            Err(_) => {
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
        };
        let _ = sock.set_read_timeout(Some(Duration::from_millis(1000)));
        let mut buf = [0u8; 1024];
        loop {
            match sock.recv_from(&mut buf) {
                Ok((n, from)) => {
                    let text = String::from_utf8_lossy(&buf[..n]);
                    if text.trim_start().starts_with("FXQE-GAME-Q1") {
                        let reply = match Store::open(&home.join("fxqe.db")) {
                            Ok(st) => responder_reply(&st, &id),
                            Err(_) => json!({"fxqe": 1, "peer": id.peer_id(), "ports": []}),
                        };
                        let data = reply.to_string();
                        let _ = sock.send_to(data.as_bytes(), from);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => continue,
                Err(_) => break,
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    });
}

pub fn public_view(store: &Store, id: &Identity, fresh_scan: bool) -> Value {
    let cached: Vec<Value> = store
        .config_get("game_last_scan")
        .and_then(|raw| serde_json::from_str::<Vec<Value>>(&raw).ok())
        .unwrap_or_default();
    let (servers, scanned) = if fresh_scan {
        let (list, n) = scan(store, id);
        store.config_set("game_last_scan", &serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())).ok();
        store.config_set("game_scan_at", &crate::now().to_string()).ok();
        (list, n)
    } else {
        (cached, 0)
    };
    let my = local_servers(store);
    let scanned_at = store.config_get("game_scan_at").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    json!({
        "ok": true,
        "active": active(store),
        "target": store.config_get(KEY_GAME_TARGET).unwrap_or_default(),
        "scan_at": scanned_at,
        "candidates": scanned,
        "servers": servers,
        "my_servers": my,
        "my_ip": crate::lan::own(store, id).map(|o| o.ip).unwrap_or_default(),
        "udp_port": GAME_UDP_PORT,
        "no_port_forward": true,
        "hint": "虚拟局域网默认不启用 UPnP/端口转发；点「一起玩游戏」后双方用虚拟网 IP 直连，对方开服会自动出现在这里。",
    })
}

/// 记录一条扫描时间戳（测试/CLI 用）
pub fn last_scan_age() -> Duration {
    let _ = Instant::now();
    Duration::from_secs(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;

    fn tmp_store(tag: &str) -> (Store, PathBuf) {
        let p = std::env::temp_dir().join(format!("fxqe-game-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        let st = Store::open(&p.join("fxqe.db")).unwrap();
        (st, p)
    }

    #[test]
    fn register_and_local_list() {
        let (st, p) = tmp_store("reg");
        let list = register_server(&st, "Minecraft", 25565, "tcp", "朋友的生存服").unwrap();
        assert!(list.iter().any(|s| s.port == 25565 && s.name == "朋友的生存服"));
        assert!(register_server(&st, "x", 0, "tcp", "").is_err());
        assert!(register_server(&st, "x", 25565, "icmp", "").is_err());
        // 同端口同协议覆盖而不是重复
        register_server(&st, "Minecraft 2", 25565, "tcp", "新名字").unwrap();
        assert_eq!(advertised_servers(&st).iter().filter(|s| s.port == 25565).count(), 1);
        remove_server(&st, 25565, "tcp").unwrap();
        assert!(advertised_servers(&st).is_empty());
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn flags_and_active_roundtrip() {
        let (st, p) = tmp_store("flags");
        let id = Identity::generate();
        crate::lan::setup_own(&st, &id, "测试网", "secret-123456").unwrap();
        let mut f = crate::lan::et_flags(&st);
        assert!(f.disable_upnp, "默认不允许 UPnP 自动端口转发");
        assert!(!f.disable_p2p);
        assert!(f.enable_udp_broadcast_relay);
        let v = json!({"p2p": false, "ipv6": false, "udp_hole": false, "protocol": "udp", "mtu": 1300, "upnp": false});
        let f2 = crate::lan::update_params_from_json(&st, &v).unwrap();
        assert!(f2.disable_p2p);
        assert!(!f2.enable_ipv6);
        assert!(f2.disable_udp_hole_punching);
        assert_eq!(f2.default_protocol, "udp");
        assert_eq!(f2.mtu, 1300);
        assert!(f2.disable_upnp);
        let mut cfg = crate::lan::et_config_for_invite(
            &crate::lan::LanInvite {
                v: 1, owner: id.peer_id(), owner_name: "".into(), name: "测试网".into(),
                network: crate::lan::own(&st, &id).unwrap().network,
                secret: "secret-123456".into(), ip: "".into(), port: 0,
            },
            &id.peer_id(), "测试", &p,
        );
        cfg.flags = crate::lan::et_flags(&st);
        let toml = cfg.to_toml();
        assert!(toml.contains("[network_identity]"));
        assert!(toml.contains("[[peer]]"));
        assert!(toml.contains("[flags]"));
        assert!(toml.contains("disable_p2p = true"));
        assert!(toml.contains("enable_ipv6 = false"));
        assert!(toml.contains("disable_upnp = true"));
        set_active(&st, true, "abc").unwrap();
        assert!(active(&st));
        set_active(&st, false, "").unwrap();
        assert!(!active(&st));
        let _ = std::fs::remove_dir_all(&p);
    }
}
