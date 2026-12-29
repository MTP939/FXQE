//! UDP 打洞 / 按 peer_id（公钥派生）拨号 —— iroh 式思路的最小自研实现。
//!
//! 流程：
//! 1. 双方各自向 汇聚服务器(rendezvous) 发 `REG <peer_id>`，服务器记下各自公网看到的 UDP 地址；
//! 2. 拨号方发 `PUNCH <目标peer_id> <nonce>`，服务器一方面把目标地址 `PEER <addr>` 回给拨号方，
//!    一方面给被拨方推 `PING <来自peer_id> <对方地址> <nonce>`；
//! 3. 双方同时向对方地址打 UDP `HOLE <nonce>`，收到对方任何 `HOLE`/`HOLEACK` 即认为直连通道打通，
//!    之后 fxqe 自己的加密会话（身份握手）照常在这对地址上做 TCP 连接。
//!
//! 安全说明：打洞阶段只解决“地址发现”，不认证身份；真正的身份认证由后续 link 会话握手完成。
use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn parse(s: &str) -> Vec<&str> {
    s.split_whitespace().collect()
}

/// 汇聚服务器主循环（阻塞）。支持线程内优雅退出由调用方控制 socket 超时。
pub fn serve_rendezvous(bind: &str) -> std::io::Result<()> {
    let sock = UdpSocket::bind(bind)?;
    let table: Arc<Mutex<HashMap<String, SocketAddr>>> = Arc::new(Mutex::new(HashMap::new()));
    let addrs: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
    println!("[rendezvous] 监听 {bind}");
    let mut buf = [0u8; 2048];
    loop {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        let msg = String::from_utf8_lossy(&buf[..n]).to_string();
        let t = parse(&msg);
        match t.first().copied() {
            Some("REG") if t.len() >= 2 => {
                table.lock().unwrap_or_else(|e| e.into_inner()).insert(t[1].to_string(), from);
                let _ = sock.send_to(format!("OK {from}\n").as_bytes(), from);
            }
            Some("PUB") if t.len() >= 3 => {
                // 发布「peer_id → 我的 fxqe TCP 地址」，实现按公钥/peer_id 拨号
                addrs.lock().unwrap_or_else(|e| e.into_inner()).insert(t[1].to_string(), t[2].to_string());
                let _ = sock.send_to(b"OK\n", from);
            }
            Some("LOOKUP") if t.len() >= 2 => {
                let rec = addrs.lock().unwrap_or_else(|e| e.into_inner()).get(t[1]).cloned();
                match rec {
                    Some(a) => { let _ = sock.send_to(format!("ADDR {a}\n").as_bytes(), from); }
                    None => { let _ = sock.send_to(b"NOPE\n", from); }
                }
            }
            Some("PUNCH") if t.len() >= 3 => {
                let target = t[1];
                let nonce = t[2];
                let me = t.get(3).copied().unwrap_or("anon");
                let addr = table.lock().unwrap_or_else(|e| e.into_inner()).get(target).copied();
                match addr {
                    Some(ta) => {
                        let _ = sock.send_to(format!("PING {me} {from} {nonce}\n").as_bytes(), ta);
                        let _ = sock.send_to(format!("PEER {ta}\n").as_bytes(), from);
                    }
                    None => {
                        let _ = sock.send_to(b"NOPE\n", from);
                    }
                }
            }
            _ => {}
        }
    }
}

/// 注册到汇聚服务器（带重试）
pub fn register(server: &str, me: &str, timeout_ms: u64) -> Result<UdpSocket, String> {
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    let _ = sock.set_read_timeout(Some(Duration::from_millis(timeout_ms)));
    let mut buf = [0u8; 1024];
    for _ in 0..3 {
        sock.send_to(format!("REG {me}\n").as_bytes(), server).map_err(|e| e.to_string())?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            if let Ok((n, _)) = sock.recv_from(&mut buf) {
                let s = String::from_utf8_lossy(&buf[..n]);
                if s.starts_with("OK") {
                    return Ok(sock);
                }
            }
        }
    }
    Err(format!("连不上汇聚服务器 {server}"))
}

/// 打洞：返回 Some(对方可达地址) 表示双方互相收到了 UDP 包，通道已打通
pub fn punch(sock: &UdpSocket, server: &str, target: &str, me: &str, nonce: &str, timeout_ms: u64) -> Option<SocketAddr> {
    let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = sock.send_to(format!("PUNCH {target} {nonce} {me}\n").as_bytes(), server);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut peer_addr: Option<SocketAddr> = None;
    let mut buf = [0u8; 1024];
    while Instant::now() < deadline {
        // 没拿到地址前继续催服务器
        if peer_addr.is_none() {
            let _ = sock.send_to(format!("PUNCH {target} {nonce} {me}\n").as_bytes(), server);
        } else if let Some(pa) = peer_addr {
            let _ = sock.send_to(format!("HOLE {nonce}\n").as_bytes(), pa);
        }
        match sock.recv_from(&mut buf) {
            Ok((n, from)) => {
                let s = String::from_utf8_lossy(&buf[..n]).to_string();
                let t = parse(&s);
                match t.first().copied() {
                    Some("PEER") if t.len() >= 2 => {
                        if let Ok(a) = t[1].parse::<SocketAddr>() {
                            peer_addr = Some(a);
                        }
                    }
                    Some("PING") if t.len() >= 4 => {
                        if let Ok(a) = t[2].parse::<SocketAddr>() {
                            peer_addr = Some(a);
                            let _ = sock.send_to(format!("HOLE {}\n", t[3]).as_bytes(), a);
                        }
                    }
                    Some("HOLE") => {
                        let _ = sock.send_to(format!("HOLEACK {}\n", t.get(1).copied().unwrap_or("")).as_bytes(), from);
                        if peer_addr.is_none() {
                            peer_addr = Some(from);
                        }
                        println!("[punch] 收到对方打洞包（来自 {from}），UDP 直连已打通");
                        return peer_addr;
                    }
                    Some("HOLEACK") => {
                        println!("[punch] 收到对方确认（来自 {from}），UDP 直连已打通");
                        return peer_addr.or(Some(from));
                    }
                    _ => {}
                }
            }
            Err(_) => {}
        }
    }
    peer_addr
}

/// 被拨方：等待有人来打洞，收到 PING 就回打；返回发起方地址
pub fn wait_incoming(sock: &UdpSocket, timeout_ms: u64) -> Option<SocketAddr> {
    let _ = sock.set_read_timeout(Some(Duration::from_millis(300)));
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut buf = [0u8; 1024];
    while Instant::now() < deadline {
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            let s = String::from_utf8_lossy(&buf[..n]).to_string();
            let t = parse(&s);
            match t.first().copied() {
                Some("PING") if t.len() >= 4 => {
                    if let Ok(a) = t[2].parse::<SocketAddr>() {
                        let _ = sock.send_to(format!("HOLE {}\n", t[3]).as_bytes(), a);
                        continue;
                    }
                }
                Some("HOLE") => {
                    let _ = sock.send_to(format!("HOLEACK {}\n", t.get(1).copied().unwrap_or("")).as_bytes(), from);
                    return Some(from);
                }
                _ => {}
            }
        }
    }
    None
}


/// 向汇聚服务器发布自己的 fxqe TCP 地址（peer_id → addr）
pub fn publish(server: &str, me: &str, addr: &str, timeout_ms: u64) -> Result<String, String> {
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    let _ = sock.set_read_timeout(Some(Duration::from_millis(timeout_ms)));
    let mut buf = [0u8; 1024];
    for _ in 0..2 {
        sock.send_to(format!("PUB {me} {addr}\n").as_bytes(), server).map_err(|e| e.to_string())?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            if let Ok((n, _)) = sock.recv_from(&mut buf) {
                if String::from_utf8_lossy(&buf[..n]).starts_with("OK") {
                    return Ok(addr.to_string());
                }
            }
        }
    }
    Err("发布地址失败：汇聚服务器无响应".into())
}

/// 按 peer_id（公钥派生）向汇聚服务器查对方的 fxqe 地址
pub fn lookup(server: &str, target: &str, timeout_ms: u64) -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    let _ = sock.set_read_timeout(Some(Duration::from_millis(timeout_ms)));
    let mut buf = [0u8; 1024];
    for _ in 0..2 {
        sock.send_to(format!("LOOKUP {target}\n").as_bytes(), server).ok()?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            if let Ok((n, _)) = sock.recv_from(&mut buf) {
                let s = String::from_utf8_lossy(&buf[..n]).to_string();
                if let Some(a) = s.trim().strip_prefix("ADDR ") {
                    return Some(a.to_string());
                }
            }
        }
    }
    None
}
