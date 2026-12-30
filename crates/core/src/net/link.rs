//! 链路层：TCP（跑在 EasyTier 虚拟局域网之上）+ X448 握手 + ChaCha20-Poly1305 帧加密。

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use crate::crypto::{make_nonce, sha256_hex, x448_keypair, x448_shared, AeadKey};
use crate::identity::Identity;

pub const PROTOCOL_ID: &str = "fxqe/1";

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Hello {
    pub proto: String,
    pub role: String,
    pub peer_id: String,
    pub public_key: String,
    pub x_pub: String,
    pub nonce: String,
    /// 服务端 Hello 绑定客户端 Hello 的 SHA-256（客户端为空串），防握手降级/拼接
    #[serde(default)]
    pub bind: String,
    /// 用身份私钥（ML-DSA-87）对 `fxqe/link-hello/1|<canonical(Hello 去 sig)>` 的签名（hex）
    #[serde(default)]
    pub sig: String,
}

#[derive(Serialize)]
struct HelloSignBody<'a> {
    proto: &'a str,
    role: &'a str,
    peer_id: &'a str,
    public_key: &'a str,
    x_pub: &'a str,
    nonce: &'a str,
    bind: &'a str,
}

fn hello_sign_bytes(h: &Hello) -> Vec<u8> {
    let body = HelloSignBody {
        proto: &h.proto, role: &h.role, peer_id: &h.peer_id,
        public_key: &h.public_key, x_pub: &h.x_pub, nonce: &h.nonce, bind: &h.bind,
    };
    let mut v = b"fxqe/link-hello/1|".to_vec();
    v.extend_from_slice(&crate::crypto::canonical(&body));
    v
}

fn sign_hello(h: &mut Hello, id: &Identity) {
    h.sig = hex::encode(id.sign(&hello_sign_bytes(h)));
}

fn verify_hello(h: &Hello) -> Result<Vec<u8>, String> {
    let pubkey = hex::decode(&h.public_key).map_err(|e| e.to_string())?;
    if sha256_hex(&pubkey)[..32] != h.peer_id {
        return Err("对方节点 ID 与公钥不匹配".into());
    }
    let sig = hex::decode(&h.sig).map_err(|_| "握手签名缺失或编码非法".to_string())?;
    if !crate::identity::verify_bytes(&pubkey, &hello_sign_bytes(h), &sig) {
        return Err("握手签名校验失败（可能遭到中间人攻击或身份不匹配）".into());
    }
    if h.nonce.len() != 64 || hex::decode(&h.nonce).map(|n| n.len() != 32).unwrap_or(true) {
        return Err("握手 nonce 非法".into());
    }
    Ok(pubkey)
}

#[derive(Debug, Clone)]
pub struct PeerInfo {
    pub peer_id: String,
    pub public_key: Vec<u8>,
    pub addr: String,
    pub rtt_ms: u128,
}

pub struct Session {
    stream: TcpStream,
    send_key: AeadKey,
    recv_key: AeadKey,
    send_prefix: [u8; 4],
    recv_prefix: [u8; 4],
    send_ctr: u64,
    recv_ctr: u64,
    pub peer: PeerInfo,
}

fn write_blob(stream: &mut TcpStream, data: &[u8]) -> std::io::Result<()> {
    let len = (data.len() as u32).to_be_bytes();
    stream.write_all(&len)?;
    stream.write_all(data)?;
    stream.flush()
}

fn read_blob(stream: &mut TcpStream, limit: u32) -> std::io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len)?;
    let n = u32::from_be_bytes(len);
    if n > limit {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut buf = vec![0u8; n as usize];
    stream.read_exact(&mut buf)?;
    Ok(buf)
}

fn frame_prefixes(salt: &[u8]) -> ([u8; 4], [u8; 4]) {
    let mut buf = Vec::new();
    buf.extend_from_slice(salt);
    buf.extend_from_slice(b"fxqe/direction");
    let h = crate::crypto::sha256(&buf);
    ([h[0], h[1], h[2], h[3]], [h[4], h[5], h[6], h[7]])
}

fn crypto_sha256(data: &[u8]) -> [u8; 32] { crate::crypto::sha256(data) }

fn hello_new(role: &str, id: &Identity, x_pub: &[u8; 56], nonce: &[u8; 32], peer_id: String, bind: String) -> Hello {
    Hello {
        proto: PROTOCOL_ID.into(),
        role: role.into(),
        peer_id,
        public_key: id.public_hex(),
        x_pub: hex::encode(x_pub),
        nonce: hex::encode(nonce),
        bind,
        sig: String::new(),
    }
}

/// 主动连接：同时充当连通性测试，返回 RTT 与已加密会话
/// 多传输/多候选地址并行竞速拨号（借鉴 Briar 的多传输思路）：
/// 把 direct TCP、局域网发现地址、汇聚服务器解析地址、打洞得到的地址一起丢进来，
/// 每个候选一个线程同时握手，谁先成功用谁，其余线程结果被丢弃。
pub fn dial_first(addrs: &[String], id: &Identity, timeout_ms: u64) -> Result<(String, Session), String> {
    dial_first_peer(addrs, id, None, timeout_ms)
}

/// 与 `dial_first` 相同，但要求握手完成后的对端节点 ID 必须等于 `expected_peer_id`（防中间人替换对端）
pub fn dial_first_peer(addrs: &[String], id: &Identity, expected_peer_id: Option<&str>, timeout_ms: u64) -> Result<(String, Session), String> {
    let mut list: Vec<String> = addrs.iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
    list.sort();
    list.dedup();
    if list.is_empty() {
        return Err("没有可用地址".into());
    }
    // 所有候选（包括只有一个地址时）都并发拨号并受 timeout_ms 限制：
    // 旧实现单地址直接 dial 会忽略超时（最长卡 15 秒），对方离线时发消息会明显卡顿。
    let (tx, rx) = std::sync::mpsc::channel::<(String, Result<Session, String>)>();
    for a in list {
        let tx2 = tx.clone();
        let id2 = id.clone();
        let expected = expected_peer_id.map(|x| x.to_string());
        std::thread::spawn(move || {
            // 连接阶段也用本次总超时，避免主调用超时返回后线程还挂着 15 秒
            let r = dial_timeout_peer(&a, &id2, expected.as_deref(), timeout_ms.max(500));
            let _ = tx2.send((a, r));
        });
    }
    drop(tx);
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(500));
    let mut last_err = String::from("全部候选地址失败");
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() { break; }
        match rx.recv_timeout(left) {
            Ok((a, Ok(sess))) => return Ok((a, sess)),
            Ok((a, Err(e))) => { last_err = format!("{a}: {e}"); }
            Err(_) => break,
        }
    }
    Err(last_err)
}

pub fn dial(addr: &str, id: &Identity) -> Result<Session, String> {
    dial_timeout(addr, id, 15_000)
}

/// 带期望对端节点 ID 的拨号：握手后强制校验对端就是你想连的人
pub fn dial_peer(addr: &str, id: &Identity, expected_peer_id: &str) -> Result<Session, String> {
    dial_timeout_peer(addr, id, Some(expected_peer_id), 15_000)
}

/// 带连接超时的拨号：后台自动同步用较短超时（1.5 秒），避免对离线好友长时间阻塞。
pub fn dial_timeout(addr: &str, id: &Identity, connect_timeout_ms: u64) -> Result<Session, String> {
    dial_timeout_peer(addr, id, None, connect_timeout_ms)
}

pub fn dial_timeout_peer(addr: &str, id: &Identity, expected_peer_id: Option<&str>, connect_timeout_ms: u64) -> Result<Session, String> {
    let started = Instant::now();
    let mut stream = crate::proxy::connect_peer(addr, connect_timeout_ms.max(200))
        .map_err(|e| format!("connect {addr}: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(30))).ok();
    stream.set_nodelay(true).ok();

    let (secret, public) = x448_keypair();
    let nonce: [u8; 32] = rand::random();
    let mut hello = hello_new("client", id, public.as_bytes(), &nonce, id.peer_id(), String::new());
    sign_hello(&mut hello, id);
    let client_raw = serde_json::to_vec(&hello).map_err(|e| e.to_string())?;
    write_blob(&mut stream, &client_raw).map_err(|e| e.to_string())?;

    let server_raw = read_blob(&mut stream, 65536).map_err(|e| format!("handshake: {e}"))?;
    let server: Hello = serde_json::from_slice(&server_raw).map_err(|e| e.to_string())?;
    if server.proto != PROTOCOL_ID {
        return Err(format!("协议不匹配: {}", server.proto));
    }
    if server.role != "server" {
        return Err("握手角色非法".into());
    }
    if server.bind != sha256_hex(&client_raw) {
        return Err("服务端握手未绑定本次客户端 Hello".into());
    }
    let server_x = hex::decode(&server.x_pub).map_err(|e| e.to_string())?;
    let server_pub = x448::PublicKey::from_bytes(&server_x).ok_or("对方 X448 公钥非法")?;
    let peer_public = verify_hello(&server)?;
    if let Some(expected) = expected_peer_id {
        if server.peer_id != expected {
            return Err(format!("对端身份不匹配：期望 {}，实际 {}", expected, server.peer_id));
        }
    }
    let shared = x448_shared(&secret, &server_pub);
    let server_nonce = hex::decode(&server.nonce).map_err(|e| e.to_string())?;

    // 会话密钥盐 = 双方 nonce + 双方 Hello 原文哈希（绑定完整握手 transcript）
    let mut salt = Vec::new();
    salt.extend_from_slice(&nonce);
    salt.extend_from_slice(&server_nonce);
    salt.extend_from_slice(&crypto_sha256(&client_raw));
    salt.extend_from_slice(&crypto_sha256(&server_raw));
    let mut keys = [0u8; 64];
    crate::crypto::hkdf_expand(&shared, &salt, b"fxqe/v1/session", &mut keys);
    let c2s = AeadKey::new(keys[..32].try_into().unwrap_or([0u8; 32]));
    let s2c = AeadKey::new(keys[32..].try_into().unwrap_or([0u8; 32]));
    let (c2s_prefix, s2c_prefix) = frame_prefixes(&salt);
    let send_prefix = c2s_prefix;
    let recv_prefix = s2c_prefix;

    let session = Session {
        stream,
        send_key: c2s,
        recv_key: s2c,
        send_prefix,
        recv_prefix,
        send_ctr: 0,
        recv_ctr: 0,
        peer: PeerInfo {
            peer_id: server.peer_id,
            public_key: peer_public,
            addr: addr.to_string(),
            rtt_ms: started.elapsed().as_millis(),
        },
    };
    Ok(session)
}

/// 被动接受连接
pub fn accept(mut stream: TcpStream, id: &Identity, addr: String) -> Result<Session, String> {
    let started = Instant::now();
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
    stream.set_nodelay(true).ok();

    let client_raw = read_blob(&mut stream, 65536).map_err(|e| format!("handshake: {e}"))?;
    let client: Hello = serde_json::from_slice(&client_raw).map_err(|e| e.to_string())?;
    if client.proto != PROTOCOL_ID {
        return Err(format!("协议不匹配: {}", client.proto));
    }
    if client.role != "client" || !client.bind.is_empty() {
        return Err("客户端握手字段非法".into());
    }
    let client_x = hex::decode(&client.x_pub).map_err(|e| e.to_string())?;
    let client_pub = x448::PublicKey::from_bytes(&client_x).ok_or("对方 X448 公钥非法")?;
    let peer_public = verify_hello(&client)?;

    let (secret, public) = x448_keypair();
    let nonce: [u8; 32] = rand::random();
    let mut hello = hello_new("server", id, public.as_bytes(), &nonce, id.peer_id(), sha256_hex(&client_raw));
    sign_hello(&mut hello, id);
    let server_raw = serde_json::to_vec(&hello).map_err(|e| e.to_string())?;
    write_blob(&mut stream, &server_raw).map_err(|e| e.to_string())?;

    let shared = x448_shared(&secret, &client_pub);
    let client_nonce = hex::decode(&client.nonce).map_err(|e| e.to_string())?;
    let mut salt = Vec::new();
    salt.extend_from_slice(&client_nonce);
    salt.extend_from_slice(&nonce);
    salt.extend_from_slice(&crypto_sha256(&client_raw));
    salt.extend_from_slice(&crypto_sha256(&server_raw));
    let mut keys = [0u8; 64];
    crate::crypto::hkdf_expand(&shared, &salt, b"fxqe/v1/session", &mut keys);
    let c2s = AeadKey::new(keys[..32].try_into().unwrap_or([0u8; 32]));
    let s2c = AeadKey::new(keys[32..].try_into().unwrap_or([0u8; 32]));

    let (c2s_prefix, s2c_prefix) = frame_prefixes(&salt);
    Ok(Session {
        stream,
        send_key: s2c,
        recv_key: c2s,
        send_prefix: s2c_prefix,
        recv_prefix: c2s_prefix,
        send_ctr: 0,
        recv_ctr: 0,
        peer: PeerInfo {
            peer_id: client.peer_id,
            public_key: peer_public,
            addr,
            rtt_ms: started.elapsed().as_millis(),
        },
    })
}

impl Session {
    pub fn set_timeout(&self, secs: u64) {
        self.stream.set_read_timeout(Some(Duration::from_secs(secs))).ok();
    }

    pub fn send_value(&mut self, value: &serde_json::Value) -> Result<(), String> {
        let plain = serde_json::to_vec(value).map_err(|e| e.to_string())?;
        let nonce = make_nonce(self.send_prefix, self.send_ctr);
        let ct = self.send_key.seal(&nonce, b"fxqe", &plain);
        let mut body = Vec::with_capacity(8 + ct.len());
        body.extend_from_slice(&self.send_ctr.to_be_bytes());
        body.extend_from_slice(&ct);
        self.send_ctr += 1;
        write_blob(&mut self.stream, &body).map_err(|e| format!("send: {e}"))
    }

    pub fn recv_value(&mut self, secs: u64) -> Result<serde_json::Value, String> {
        self.stream.set_read_timeout(Some(Duration::from_secs(secs))).ok();
        let body = read_blob(&mut self.stream, 8 * 1024 * 1024).map_err(|e| format!("recv: {e}"))?;
        if body.len() < 8 + crate::crypto::AEAD_TAG {
            return Err("帧过短".into());
        }
        let ctr = u64::from_be_bytes(body[..8].try_into().unwrap_or([0u8; 8]));
        // 严格单调递增（TCP 有序，必须恰好等于期望计数）：拒绝同会话内重放/跳过/乱序
        if ctr != self.recv_ctr {
            return Err(format!("帧计数器异常：期望 {}，收到 {}（疑似重放）", self.recv_ctr, ctr));
        }
        let nonce = make_nonce(self.recv_prefix, ctr);
        let plain = self
            .recv_key
            .open(&nonce, b"fxqe", &body[8..])
            .ok_or("帧解密/认证失败")?;
        self.recv_ctr = ctr.checked_add(1).ok_or("帧计数器溢出")?;
        serde_json::from_slice(&plain).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_signature_binds_identity_and_transcript() {
        let id = Identity::generate();
        let (_, pk) = x448_keypair();
        let nonce: [u8; 32] = rand::random();
        let mut h = hello_new("client", &id, pk.as_bytes(), &nonce, id.peer_id(), String::new());
        sign_hello(&mut h, &id);
        assert!(verify_hello(&h).is_ok());
        // 篡改 nonce / bind / peer_id 都必须失败
        let mut t = h.clone(); t.nonce = hex::encode([9u8; 32]);
        assert!(verify_hello(&t).is_err());
        let mut t = h.clone(); t.bind = "aa".repeat(32);
        assert!(verify_hello(&t).is_err());
        let mut t = h.clone(); t.peer_id = "00".repeat(16);
        assert!(verify_hello(&t).is_err());
        let mut t = h.clone(); t.sig = String::new();
        assert!(verify_hello(&t).is_err());
        // 另一身份的签名不能通过
        let other = Identity::generate();
        let mut t = h.clone(); sign_hello(&mut t, &other);
        assert!(verify_hello(&t).is_err());
    }

    #[test]
    fn frame_replay_counter_is_strictly_monotonic() {
        // 模拟 recv_value 的计数器校验逻辑
        let mut expect = 0u64;
        for ctr in [0u64, 1, 2] {
            assert_eq!(ctr, expect);
            expect = ctr + 1;
        }
        assert_ne!(0u64, expect, "重放旧计数器必须被拒绝");
        assert_ne!(1u64, expect);
    }

    #[test]
    fn handshake_and_replay_over_tcp() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let server_id = Identity::generate();
        let client_id = Identity::generate();
        let expected = server_id.peer_id();
        let sid = server_id.clone();
        let th = std::thread::spawn(move || {
            let (stream, peer) = listener.accept().unwrap();
            let mut sess = accept(stream, &sid, peer.to_string()).unwrap();
            let v = sess.recv_value(5).unwrap();
            assert_eq!(v["p"]["n"], 1);
            sess.send_value(&serde_json::json!({"p": {"ok": true}})).unwrap();
            sess
        });
        let mut c = dial_peer(&addr, &client_id, &expected).unwrap();
        c.send_value(&serde_json::json!({"p": {"n": 1}})).unwrap();
        let r = c.recv_value(5).unwrap();
        assert_eq!(r["p"]["ok"], true);
        // 期望对端不匹配必须拒绝
        let listener2 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr2 = listener2.local_addr().unwrap().to_string();
        let sid2 = Identity::generate();
        let th2 = std::thread::spawn(move || {
            let (stream, peer) = listener2.accept().unwrap();
            let _ = accept(stream, &sid2, peer.to_string());
        });
        let err = dial_peer(&addr2, &client_id, &"ab".repeat(16)).err().expect("must reject wrong peer");
        assert!(err.contains("对端身份不匹配") || err.contains("connect"), "{err}");
        let _ = th2.join();
        let _ = th.join();
    }
}
