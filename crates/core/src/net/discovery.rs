//! 局域网 / 虚拟网内发现：UDP 广播自己的节点 ID 与端口。
//!
//! 作用：让「只知道对方网络 ID 就能加好友」这件事成立。
//! 没有中心目录服务器时，唯一能做的就是把「ID → 地址」的映射在同网段广播出来。
//! 跨公网、又不在同一个 EasyTier 网络里的情况仍然需要对方给你地址或二维码，
//! 这一点不假装能做到。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DISCOVERY_PORT: u16 = 11011;
const MAGIC: &str = "FXQE1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Seen {
    pub peer_id: String,
    pub name: String,
    pub addr: String,
    pub last_seen: i64,
}

pub fn seen_path(home: &Path) -> PathBuf {
    home.join("discovered.json")
}

pub fn load_seen(home: &Path) -> Vec<Seen> {
    std::fs::read_to_string(seen_path(home))
        .ok()
        .and_then(|s| serde_json::from_str::<BTreeMap<String, Seen>>(&s).ok())
        .map(|m| m.into_values().collect())
        .unwrap_or_default()
}

fn save_seen_map(home: &Path, map: &BTreeMap<String, Seen>) {
    let _ = std::fs::write(seen_path(home), serde_json::to_string_pretty(map).unwrap_or_default());
}

// ---------- 同机多开兜底 ----------
// UDP 11011 只能被一个进程占用；同一台机器开两个 fxqe（两个账号/测试用）时，
// 后起的那个收不到广播。这里用本机临时目录里的注册表把「ID → 地址」共享出来，
// 只对本机有效，不影响跨机器逻辑。

fn host_registry_path() -> PathBuf {
    std::env::temp_dir().join("fxqe-host-registry.json")
}

fn registry_update(peer_id: &str, name: &str, port: u16) {
    let path = host_registry_path();
    let mut map: BTreeMap<String, Seen> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    map.retain(|_, v| crate::now() - v.last_seen < 120);
    map.insert(
        peer_id.to_string(),
        Seen {
            peer_id: peer_id.to_string(),
            name: name.to_string(),
            addr: format!("127.0.0.1:{port}"),
            last_seen: crate::now(),
        },
    );
    let _ = std::fs::write(&path, serde_json::to_string(&map).unwrap_or_default());
}

fn registry_lookup(peer_id: &str) -> Option<Seen> {
    let path = host_registry_path();
    let map: BTreeMap<String, Seen> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())?;
    map.get(peer_id).filter(|s| crate::now() - s.last_seen < 120).cloned()
}

/// 按网络 ID 查地址（只认 5 分钟内见过的）
pub fn lookup(home: &Path, peer_id: &str) -> Option<Seen> {
    load_seen(home)
        .into_iter()
        .find(|s| s.peer_id == peer_id && crate::now() - s.last_seen < 300)
        .or_else(|| registry_lookup(peer_id))
}

#[derive(Serialize, Deserialize)]
struct Packet {
    magic: String,
    peer_id: String,
    name: String,
    port: u16,
}

/// 广播线程：一直跑到进程结束。返回 JoinHandle 便于调用方决定是否 detach。
pub fn spawn_announcer(peer_id: String, name: String, listen_port: u16, home: PathBuf) -> std::io::Result<std::thread::JoinHandle<()>> {
    // 先登记到同机注册表，这样同一台机器上另一个 fxqe 也能查到我
    registry_update(&peer_id, &name, listen_port);

    // 11011 被同机另一个实例占用时不报错退出，改用临时端口照常广播（仍能被别人发现）
    let sock = match UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) {
        Ok(s) => s,
        Err(_) => UdpSocket::bind(("0.0.0.0", 0))?,
    };
    sock.set_broadcast(true)?;
    let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = sock.set_write_timeout(Some(Duration::from_millis(800)));

    let handle = std::thread::spawn(move || {
        let packet = serde_json::to_string(&Packet {
            magic: MAGIC.to_string(),
            peer_id: peer_id.clone(),
            name: name.clone(),
            port: listen_port,
        })
        .unwrap_or_default();
        let mut last_announce = 0i64;
        let mut last_registry = 0i64;
        let mut map: BTreeMap<String, Seen> =
            serde_json::from_str(&std::fs::read_to_string(seen_path(&home)).unwrap_or_default())
                .unwrap_or_default();
        loop {
            // 定期广播：全网段 + 本机回环（本机多开时也能互相看见）
            if crate::now() - last_registry >= 20 {
                registry_update(&peer_id, &name, listen_port);
                last_registry = crate::now();
            }
            if crate::now() - last_announce >= 15 {
                let _ = sock.send_to(packet.as_bytes(), ("255.255.255.255", DISCOVERY_PORT));
                let _ = sock.send_to(packet.as_bytes(), ("127.0.0.1", DISCOVERY_PORT));
                last_announce = crate::now();
            }
            let mut buf = [0u8; 2048];
            match sock.recv_from(&mut buf) {
                Ok((n, from)) => {
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    let Ok(p) = serde_json::from_str::<Packet>(&text) else { continue };
                    if p.magic != MAGIC || p.peer_id == peer_id || p.peer_id.is_empty() {
                        continue;
                    }
                    let addr = match from {
                        SocketAddr::V4(v4) => format!("{}:{}", v4.ip(), p.port),
                        SocketAddr::V6(v6) => format!("[{}]:{}", v6.ip(), p.port),
                    };
                    let changed = map
                        .get(&p.peer_id)
                        .map(|old| old.addr != addr || crate::now() - old.last_seen > 60)
                        .unwrap_or(true);
                    map.insert(
                        p.peer_id.clone(),
                        Seen { peer_id: p.peer_id.clone(), name: p.name.clone(), addr, last_seen: crate::now() },
                    );
                    if changed {
                        save_seen_map(&home, &map);
                    }
                    // 顺手清掉一天以前的记录，避免文件越滚越大
                    let before = map.len();
                    map.retain(|_, v| crate::now() - v.last_seen < 86400);
                    if map.len() != before {
                        save_seen_map(&home, &map);
                    }
                }
                Err(_) => {
                    // 超时也要定期落盘，保证界面看到的是较新的数据
                    save_seen_map(&home, &map);
                }
            }
        }
    });
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_finds_recent_only() {
        let dir = std::env::temp_dir().join(format!("fxqe_disc_{}", crate::now()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut map = BTreeMap::new();
        map.insert(
            "p1".to_string(),
            Seen { peer_id: "p1".into(), name: "A".into(), addr: "10.0.0.2:12000".into(), last_seen: crate::now() },
        );
        map.insert(
            "p2".to_string(),
            Seen { peer_id: "p2".into(), name: "B".into(), addr: "10.0.0.3:12000".into(), last_seen: crate::now() - 1000 },
        );
        save_seen_map(&dir, &map);
        assert!(lookup(&dir, "p1").is_some(), "刚见过要能查到");
        assert!(lookup(&dir, "p2").is_none(), "过期的不该再返回");
        assert_eq!(load_seen(&dir).len(), 2, "列表里保留历史记录");
    }
}