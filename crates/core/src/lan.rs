//! 每台 FXQE 自己的虚拟局域网（EasyTier）。
//!
//! 设计要点：
//! - 每台机器首次启动时设置一个自己的局域网（名称 + 随机密钥）；不同人的网络参数彼此独立。
//! - 加好友握手时自动交换局域网邀请（对方只需要对方的配置，不需要手动填一样的参数）。
//! - 收到的邀请（包括其中的网络密钥）**只用本机自己的私钥加密后落盘**（`Identity::self_seal`），
//!   数据库/配置文件里不留明文；界面和接口也只显示脱敏信息。
//! - 自己的网络密钥同样用本机私钥封装保存，只有持有本机私钥（启动口令解开身份）才能读出。
//! - 一个 EasyTier 进程可以同时加载多份配置（`-c a.toml -c b.toml`）：本机启动时自动同时运行
//!   「自己的局域网 + 所有好友的局域网」。每个网络使用独立 /20 网段与独立监听端口，避免路由冲突。

use crate::easytier::{self, EtConfig, EtFlags};
use crate::identity::Identity;
use crate::store::Store;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;

pub const KEY_CONFIGURED: &str = "lan_configured";
pub const KEY_NAME: &str = "lan_name";
pub const KEY_NETWORK: &str = "lan_network";
pub const KEY_SECRET_SEALED: &str = "lan_secret_sealed";
pub const KEY_ENABLED: &str = "lan_enabled";
pub const KEY_JOIN_PREFIX: &str = "lan_join_";
pub const KEY_MEMBER_PREFIX: &str = "lan_mem_";
pub const KEY_ET_FLAGS: &str = "lan_et_flags";
pub const RUNTIME_DIR: &str = "easytier-runtime";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OwnLan {
    pub name: String,
    pub network: String,
    pub ip: String,
    pub port: u16,
    #[serde(skip_serializing)]
    pub secret: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanInvite {
    #[serde(default = "one")]
    pub v: u8,
    pub owner: String,
    #[serde(default)]
    pub owner_name: String,
    pub name: String,
    pub network: String,
    pub secret: String,
    #[serde(default)]
    pub ip: String,
    #[serde(default)]
    pub port: u16,
}

fn one() -> u8 { 1 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinedLan {
    pub owner: String,
    pub owner_name: String,
    pub name: String,
    pub network: String,
    pub ip: String,
    pub port: u16,
    #[serde(skip_serializing)]
    pub secret: String,
    pub joined_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanMember {
    pub peer_id: String,
    pub name: String,
    pub ip: String,
    pub joined_at: i64,
}

fn fnv64(s: &[u8], seed: u64) -> u64 {
    let mut h = seed;
    for b in s {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 随机生成 32 位十六进制网络密钥（128 bit 熵）
pub fn generate_secret() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

fn default_network(peer_id: &str) -> String {
    let s: String = peer_id.trim().to_ascii_lowercase().chars().take(12).collect();
    format!("fxqe-lan-{s}")
}

/// 每个网络由网络名确定性推导一个独立 /20 私有网段：`10.A.B.C/20`
/// （A + B 高 4 位 = 20 bit 网络号，约 100 万个网段互不冲突；B 低 4 位 + C = 12 bit 主机号）
pub fn lan_ip_in(network: &str, peer_id: &str) -> String {
    let hnet = fnv64(network.trim().as_bytes(), 0xcbf29ce484222325);
    let net20 = (hnet % (1u64 << 20)) as u32;
    let a = ((net20 >> 12) & 0xff) as u8;
    let b_hi = ((net20 >> 8) & 0x0f) as u8;
    let hpeer = fnv64(peer_id.trim().to_ascii_lowercase().as_bytes(), 0xa0761d6478bd642f);
    let host12 = (hpeer % 4094) as u16 + 1; // 1..=4094，避开网络地址与广播地址
    let b = (b_hi << 4) | (((host12 >> 8) & 0x0f) as u8);
    let c = (host12 & 0xff) as u8;
    format!("10.{a}.{b}.{c}")
}

/// EasyTier 配置里使用的带前缀写法（网卡地址 + /20 掩码）
pub fn lan_cidr_in(network: &str, peer_id: &str) -> String {
    format!("{}/20", lan_ip_in(network, peer_id))
}

/// 本机在「自己的局域网」中的确定性虚拟 IP（按自己的网络名推导）
pub fn lan_ip(peer_id: &str) -> String {
    lan_ip_in(&default_network(peer_id), peer_id)
}

/// FXQE 应用监听端口（确定性 14000-32999；与 EasyTier 监听端口段完全分开，不会抢端口）
pub fn lan_port(peer_id: &str) -> u16 {
    easytier::public_mesh_port(peer_id)
}

/// 本机在某个虚拟局域网里的 EasyTier 监听端口（确定性 34000-59999，按 网络+本机ID 推导）
pub fn et_listen_port(network: &str, peer_id: &str) -> u16 {
    let key = format!("{}|{}", network.trim(), peer_id.trim().to_ascii_lowercase());
    let h = fnv64(key.as_bytes(), 0x9e3779b97f4a7c15);
    34000 + (h % 26000) as u16
}

pub fn lan_addr(peer_id: &str) -> String {
    format!("{}:{}", lan_ip(peer_id), lan_port(peer_id))
}

/// 加入某个网络的「知情证明」：不暴露网络密钥，但只有真正拿到邀请（密钥）的一方能算出来。
pub fn join_proof(network: &str, peer_id: &str, secret: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"fxqe-lan-join-v1|");
    h.update(network.trim().as_bytes());
    h.update(b"|");
    h.update(peer_id.trim().to_ascii_lowercase().as_bytes());
    h.update(b"|");
    h.update(secret.as_bytes());
    hex::encode(h.finalize())
}

fn default_name() -> String {
    "我的虚拟局域网".into()
}

fn clean_name(s: &str) -> Option<String> {
    let t: String = s.trim().chars().filter(|c| !c.is_control()).take(32).collect();
    if t.is_empty() { None } else { Some(t) }
}

fn valid_network(s: &str) -> bool {
    let n = s.len();
    (4..=64).contains(&n) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_secret(s: &str) -> bool {
    (6..=128).contains(&s.len()) && s.chars().all(|c| !c.is_control() && !c.is_whitespace())
}

fn valid_peer_id(s: &str) -> bool {
    s.len() == 32 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn default_network_of(peer_id: &str) -> String {
    default_network(peer_id)
}

/// 首次启动向导 / 设置接口：保存「我的虚拟局域网」。
pub fn setup_own(store: &Store, id: &Identity, name: &str, secret: &str) -> Result<OwnLan, String> {
    let name = clean_name(name).ok_or_else(|| "局域网名称不能为空（最多 32 字）".to_string())?;
    let secret = secret.trim();
    if !valid_secret(secret) {
        return Err("网络密钥需为 6-128 位、不含空白/控制字符".into());
    }
    let sealed = id.self_seal(secret);
    if sealed.is_empty() || id.self_open(&sealed).as_deref() != Some(secret) {
        return Err("本机私钥封装网络密钥失败".into());
    }
    // 网络标识永远由本机 ID 确定性推导（改名只改显示名，不影响好友已保存的加入记录）
    let network = default_network(&id.peer_id());
    store.config_set(KEY_NETWORK, &network).map_err(|e| e.to_string())?;
    store.config_set(KEY_NAME, &name).map_err(|e| e.to_string())?;
    store.config_set(KEY_SECRET_SEALED, &sealed).map_err(|e| e.to_string())?;
    store.config_set(KEY_CONFIGURED, "1").map_err(|e| e.to_string())?;
    let on = match store.config_get(KEY_ENABLED).as_deref() {
        Some("1") => true,
        Some("0") => false,
        _ => true,
    };
    store.config_set(KEY_ENABLED, if on { "1" } else { "0" }).ok();
    // 兼容旧设置接口
    store.config_set("public_mesh", if on { "1" } else { "0" }).ok();
    own(store, id).ok_or_else(|| "保存后读取失败".into())
}

/// 读取自己的局域网（用本机私钥解封密钥）
pub fn own(store: &Store, id: &Identity) -> Option<OwnLan> {
    let sealed = store.config_get(KEY_SECRET_SEALED)?;
    let secret = id.self_open(&sealed)?;
    let network = default_network(&id.peer_id());
    let name = store.config_get(KEY_NAME).unwrap_or_else(default_name);
    let enabled = enabled(store);
    Some(OwnLan {
        name,
        network: network.clone(),
        ip: lan_ip_in(&network, &id.peer_id()),
        port: lan_port(&id.peer_id()),
        secret,
        enabled,
    })
}

/// 老用户升级：没配置过就自动生成默认名称和随机密钥，保证功能开箱可用
pub fn ensure_own(store: &Store, id: &Identity) -> Option<OwnLan> {
    if let Some(o) = own(store, id) {
        return Some(o);
    }
    let nick = store.config_get("nickname").unwrap_or_default();
    let nick: String = nick.trim().chars().filter(|c| !c.is_control()).take(12).collect();
    let name = if nick.is_empty() { default_name() } else { format!("{}的虚拟局域网", nick) };
    let secret = generate_secret();
    if setup_own(store, id, &name, &secret).is_ok() {
        own(store, id)
    } else {
        None
    }
}

pub fn enabled(store: &Store) -> bool {
    match store.config_get(KEY_ENABLED).as_deref() {
        Some("1") => true,
        Some("0") => false,
        _ => store.config_get("public_mesh").map(|v| v == "1").unwrap_or(false),
    }
}

pub fn set_enabled(store: &Store, on: bool) -> Result<(), String> {
    store.config_set(KEY_ENABLED, if on { "1" } else { "0" }).map_err(|e| e.to_string())?;
    store.config_set("public_mesh", if on { "1" } else { "0" }).ok();
    Ok(())
}

pub fn rename(store: &Store, name: &str) -> Result<String, String> {
    let name = clean_name(name).ok_or_else(|| "局域网名称不能为空（最多 32 字）".to_string())?;
    store.config_set(KEY_NAME, &name).map_err(|e| e.to_string())?;
    Ok(name)
}

/// 生成自己的局域网邀请（只在加密链路里发给好友，不写公开文件）
pub fn own_invite(store: &Store, id: &Identity) -> Option<Value> {
    let o = own(store, id)?;
    let owner_name = store.config_get("nickname").unwrap_or_else(|| "我".into());
    Some(json!({
        "v": 1,
        "owner": id.peer_id(),
        "owner_name": owner_name,
        "name": o.name,
        "network": o.network,
        "secret": o.secret,
        "ip": o.ip,
        "port": o.port,
    }))
}

fn parse_invite(v: &Value) -> Option<LanInvite> {
    let mut inv: LanInvite = serde_json::from_value(v.clone()).ok()?;
    inv.owner = inv.owner.trim().to_ascii_lowercase();
    if !valid_peer_id(&inv.owner) {
        return None;
    }
    inv.network = inv.network.trim().to_string();
    inv.secret = inv.secret.trim().to_string();
    if !valid_network(&inv.network) || !valid_secret(&inv.secret) {
        return None;
    }
    // 网络标识必须等于该 owner 自己的确定性网络名，防止伪造/错配
    if inv.network != default_network_of(&inv.owner) {
        return None;
    }
    inv.name = clean_name(&inv.name)?;
    inv.owner_name = inv.owner_name.trim().chars().take(32).collect();
    // IP 与端口一律由网络名 + owner ID 推导，不信任邀请里自填的值
    inv.ip = lan_ip_in(&inv.network, &inv.owner);
    inv.port = lan_port(&inv.owner);
    Some(inv)
}

fn save_joined(store: &Store, id: &Identity, inv: &LanInvite) -> Option<JoinedLan> {
    if inv.owner == id.peer_id() {
        return None;
    }
    let key = format!("{KEY_JOIN_PREFIX}{}", inv.owner);
    let joined_at = store
        .config_get(&key)
        .and_then(|sealed| id.self_open(&sealed))
        .and_then(|plain| serde_json::from_str::<Value>(&plain).ok())
        .and_then(|v| v.get("joined_at").and_then(|x| x.as_i64()))
        .unwrap_or_else(crate::now);
    let rec = json!({
        "owner": inv.owner,
        "owner_name": inv.owner_name,
        "name": inv.name,
        "network": inv.network,
        "secret": inv.secret,
        "ip": inv.ip,
        "port": inv.port,
        "joined_at": joined_at,
    });
    let sealed = id.self_seal(&rec.to_string());
    if sealed.is_empty() {
        return None;
    }
    let _ = store.config_set(&key, &sealed);
    Some(JoinedLan {
        owner: inv.owner.clone(),
        owner_name: inv.owner_name.clone(),
        name: inv.name.clone(),
        network: inv.network.clone(),
        ip: inv.ip.clone(),
        port: inv.port,
        secret: inv.secret.clone(),
        joined_at,
    })
}

/// 收到好友的局域网邀请：用**本机自己的私钥**加密后保存（数据库里只有密文）
pub fn accept_invite(store: &Store, id: &Identity, invite: &Value) -> Option<JoinedLan> {
    let inv = parse_invite(invite)?;
    save_joined(store, id, &inv)
}

/// 握手专用：除了格式校验，还要求邀请的 owner 必须就是当前连接的对端 peer_id，
/// 防止恶意好友冒用第三方 owner 把「伪造/投毒」的邀请写进本机记录。
pub fn accept_invite_from(store: &Store, id: &Identity, invite: &Value, expected_owner: &str) -> Option<JoinedLan> {
    let inv = parse_invite(invite)?;
    if inv.owner != expected_owner.trim().to_ascii_lowercase() {
        return None;
    }
    save_joined(store, id, &inv)
}

/// 已保存的好友局域网（用本机私钥解封）
pub fn joined(store: &Store, id: &Identity) -> Vec<JoinedLan> {
    let mut out = Vec::new();
    for (k, sealed) in store.config_prefix(KEY_JOIN_PREFIX) {
        let Some(owner) = k.strip_prefix(KEY_JOIN_PREFIX) else { continue };
        let Some(plain) = id.self_open(&sealed) else { continue };
        let Ok(rec) = serde_json::from_str::<Value>(&plain) else { continue };
        let Some(inv) = parse_invite(&rec) else { continue };
        if inv.owner != owner.trim().to_ascii_lowercase() {
            continue;
        }
        let joined_at = rec.get("joined_at").and_then(|x| x.as_i64()).unwrap_or(0);
        out.push(JoinedLan {
            owner: inv.owner,
            owner_name: inv.owner_name,
            name: inv.name,
            network: inv.network,
            ip: inv.ip,
            port: inv.port,
            secret: inv.secret,
            joined_at,
        });
    }
    out.sort_by(|a, b| b.joined_at.cmp(&a.joined_at));
    out
}

/// 好友的局域网改名后，更新本机保存的（已加密）记录；只接受该局域网主人发来的改名
pub fn update_joined_name(store: &Store, id: &Identity, from_owner: &str, network: &str, new_name: &str) -> bool {
    let Some(new_name) = clean_name(new_name) else { return false };
    let from_owner = from_owner.trim().to_ascii_lowercase();
    let key = format!("{KEY_JOIN_PREFIX}{from_owner}");
    let Some(sealed) = store.config_get(&key) else { return false };
    let Some(plain) = id.self_open(&sealed) else { return false };
    let Ok(mut rec) = serde_json::from_str::<Value>(&plain) else { return false };
    let same = rec.get("network").and_then(|x| x.as_str()) == Some(network)
        && rec.get("owner").and_then(|x| x.as_str()) == Some(from_owner.as_str());
    if !same {
        return false;
    }
    rec["name"] = json!(new_name);
    let sealed2 = id.self_seal(&rec.to_string());
    if sealed2.is_empty() { return false; }
    store.config_set(&key, &sealed2).is_ok()
}

/// 记录「谁加入了我的局域网」（只存昵称/虚拟 IP，不含任何密钥）
pub fn add_member(store: &Store, network: &str, peer_id: &str, name: &str, joined_at: i64) -> bool {
    let peer_id = peer_id.trim().to_ascii_lowercase();
    if !valid_peer_id(&peer_id) {
        return false;
    }
    let rec = LanMember {
        peer_id: peer_id.clone(),
        name: name.chars().filter(|c| !c.is_control()).take(32).collect(),
        ip: lan_ip_in(network, &peer_id),
        joined_at,
    };
    store
        .config_set(&format!("{KEY_MEMBER_PREFIX}{peer_id}"), &serde_json::to_string(&rec).unwrap_or_default())
        .is_ok()
}

/// 删除好友时一并忘掉对方的局域网邀请（连同加密密钥）和成员记录，
/// 避免删了好友后启动时仍然自动加入对方的虚拟网。
pub fn forget_peer(store: &Store, peer_id: &str) -> bool {
    let p = peer_id.trim().to_ascii_lowercase();
    if !valid_peer_id(&p) {
        return false;
    }
    let a = store.config_del(&format!("{KEY_JOIN_PREFIX}{p}")).is_ok();
    let b = store.config_del(&format!("{KEY_MEMBER_PREFIX}{p}")).is_ok();
    a || b
}

pub fn members(store: &Store) -> Vec<LanMember> {
    let mut out: Vec<LanMember> = store
        .config_prefix(KEY_MEMBER_PREFIX)
        .into_iter()
        .filter_map(|(_, v)| serde_json::from_str::<LanMember>(&v).ok())
        .collect();
    out.sort_by(|a, b| b.joined_at.cmp(&a.joined_at));
    out
}

/// 读取本机虚拟网 EasyTier 参数（P2P / UDP 打洞 / IPv6 / 协议 / MTU 等）
pub fn et_flags(store: &Store) -> EtFlags {
    store
        .config_get(KEY_ET_FLAGS)
        .and_then(|raw| serde_json::from_str::<EtFlags>(&raw).ok())
        .unwrap_or_default()
}

/// 保存 EasyTier 参数（重启或重新组网后生效）
pub fn set_et_flags(store: &Store, flags: &EtFlags) -> Result<EtFlags, String> {
    let mut f = flags.clone();
    f.default_protocol = f.default_protocol.trim().to_ascii_lowercase();
    if !matches!(f.default_protocol.as_str(), "tcp" | "udp" | "ws" | "wss" | "quic") {
        return Err("协议只能是 tcp / udp / ws / wss / quic".into());
    }
    f.mtu = f.mtu.clamp(1200, 1500);
    f.enable_encryption = true; // 不提供关闭加密，避免误关
    let raw = serde_json::to_string(&f).map_err(|e| e.to_string())?;
    store.config_set(KEY_ET_FLAGS, &raw).map_err(|e| e.to_string())?;
    Ok(f)
}

/// 给界面/API 的脱敏参数视图（字段名偏友好，方便前端/原生面板直接绑定）
pub fn params_view(f: &EtFlags) -> Value {
    json!({
        "ipv6": f.enable_ipv6,
        "p2p": !f.disable_p2p,
        "p2p_only": f.p2p_only,
        "udp_hole": !f.disable_udp_hole_punching,
        "tcp_hole": !f.disable_tcp_hole_punching,
        "protocol": f.default_protocol,
        "mtu": f.mtu,
        "latency_first": f.latency_first,
        "udp_broadcast": f.enable_udp_broadcast_relay,
        "upnp": !f.disable_upnp,
        "multi_thread": f.multi_thread,
        "dns": f.accept_dns,
        "private_mode": f.private_mode,
        "encryption": f.enable_encryption,
        "disable_p2p": f.disable_p2p,
        "disable_udp_hole_punching": f.disable_udp_hole_punching,
        "disable_tcp_hole_punching": f.disable_tcp_hole_punching,
        "enable_ipv6": f.enable_ipv6,
        "enable_udp_broadcast_relay": f.enable_udp_broadcast_relay,
        "disable_upnp": f.disable_upnp,
        "default_protocol": f.default_protocol,
    })
}

/// 从 POST JSON 更新参数：同时接受友好字段（p2p/udp/ipv6/...）和 EasyTier 原始字段名
pub fn update_params_from_json(store: &Store, v: &Value) -> Result<EtFlags, String> {
    let mut f = et_flags(store);
    let as_bool = |k: &str| v.get(k).and_then(|x| x.as_bool());
    if let Some(x) = as_bool("p2p") { f.disable_p2p = !x; }
    if let Some(x) = as_bool("disable_p2p") { f.disable_p2p = x; }
    if let Some(x) = as_bool("p2p_only") { f.p2p_only = x; }
    if let Some(x) = as_bool("udp_hole") { f.disable_udp_hole_punching = !x; }
    if let Some(x) = as_bool("disable_udp_hole_punching") { f.disable_udp_hole_punching = x; }
    if let Some(x) = as_bool("tcp_hole") { f.disable_tcp_hole_punching = !x; }
    if let Some(x) = as_bool("disable_tcp_hole_punching") { f.disable_tcp_hole_punching = x; }
    if let Some(x) = as_bool("ipv6") { f.enable_ipv6 = x; }
    if let Some(x) = as_bool("enable_ipv6") { f.enable_ipv6 = x; }
    if let Some(x) = as_bool("latency_first") { f.latency_first = x; }
    if let Some(x) = as_bool("udp_broadcast") { f.enable_udp_broadcast_relay = x; }
    if let Some(x) = as_bool("enable_udp_broadcast_relay") { f.enable_udp_broadcast_relay = x; }
    if let Some(x) = as_bool("upnp") { f.disable_upnp = !x; }
    if let Some(x) = as_bool("disable_upnp") { f.disable_upnp = x; }
    if let Some(x) = as_bool("multi_thread") { f.multi_thread = x; }
    if let Some(x) = as_bool("dns") { f.accept_dns = x; }
    if let Some(x) = as_bool("accept_dns") { f.accept_dns = x; }
    if let Some(x) = as_bool("private_mode") { f.private_mode = x; }
    if let Some(p) = v.get("protocol").or_else(|| v.get("default_protocol")).and_then(|x| x.as_str()) {
        f.default_protocol = p.to_string();
    }
    if let Some(m) = v.get("mtu").and_then(|x| x.as_u64()) {
        f.mtu = (m as u32).clamp(1200, 1500);
    }
    set_et_flags(store, &f)
}

/// 用某个网络的邀请生成一份 EasyTier 配置对象（本机在对方网络里的 IP 由 网络名 + 本机 ID 推导）
pub fn et_config_for_invite(inv: &LanInvite, my_peer_id: &str, hostname: &str, home: &std::path::Path) -> EtConfig {
    let listen = et_listen_port(&inv.network, my_peer_id);
    let nh = fnv64(inv.network.as_bytes(), 0x517cc1b727220a95);
    let inst = format!("fxqe-{}-{:04x}", my_peer_id.chars().take(6).collect::<String>(), (nh & 0xffff) as u16);
    EtConfig {
        inst_name: inst,
        network: inv.network.clone(),
        network_secret: inv.secret.clone(),
        ipv4: Some(lan_cidr_in(&inv.network, my_peer_id)),
        dhcp: false,
        listeners: vec![format!("tcp://0.0.0.0:{listen}"), format!("udp://0.0.0.0:{listen}")],
        peers: easytier::peers_for_config(home),
        hostname: Some(hostname.to_string()),
        flags: EtFlags::default(),
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeNet {
    pub network: String,
    pub secret: String,
    pub name: String,
    pub own: bool,
}

/// 本机 EasyTier 一次要同时加入的所有网络：自己的 + 所有已加密保存的好友网络（按网络名去重）。
pub fn runtime_networks(store: &Store, id: &Identity) -> Vec<RuntimeNet> {
    let mut out: Vec<RuntimeNet> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    if let Some(o) = own(store, id) {
        seen.insert(o.network.clone());
        out.push(RuntimeNet { network: o.network, secret: o.secret, name: o.name, own: true });
    }
    for j in joined(store, id) {
        if seen.insert(j.network.clone()) {
            out.push(RuntimeNet { network: j.network, secret: j.secret, name: j.name, own: false });
        }
    }
    out
}

pub fn runtime_dir(home: &std::path::Path) -> std::path::PathBuf {
    home.join(RUNTIME_DIR)
}

/// 删除运行期临时配置（里面含解封后的网络密钥，EasyTier 读完后马上删）
pub fn cleanup_runtime_configs(home: &std::path::Path) {
    let _ = std::fs::remove_dir_all(runtime_dir(home));
}

/// 写出本机要同时加入的全部网络的 EasyTier 配置到 `<home>/easytier-runtime/net-*.toml`。
/// 返回按顺序排列的配置路径；没有任何可用网络时返回 None。
/// 每个网络独立 /20 网段、独立 instance_name、独立监听端口（本机内若端口撞车会自动顺延）。
pub fn write_runtime_configs(
    home: &std::path::Path,
    store: &Store,
    id: &Identity,
    hostname: &str,
) -> Option<Vec<std::path::PathBuf>> {
    let nets = runtime_networks(store, id);
    if nets.is_empty() {
        return None;
    }
    cleanup_runtime_configs(home);
    let dir = runtime_dir(home);
    std::fs::create_dir_all(&dir).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let me = id.peer_id();
    let mut used_ports: HashSet<u16> = HashSet::new();
    let mut paths = Vec::new();
    for (i, net) in nets.iter().enumerate() {
        let inv = LanInvite {
            v: 1,
            owner: me.clone(),
            owner_name: String::new(),
            name: net.name.clone(),
            network: net.network.clone(),
            secret: net.secret.clone(),
            ip: String::new(),
            port: 0,
        };
        let mut cfg = et_config_for_invite(&inv, &me, hostname, home);
        // 本机同时跑多个网络时，EasyTier 监听端口必须互不相同
        let mut port = et_listen_port(&net.network, &me);
        let mut tries = 0u16;
        while used_ports.contains(&port) && tries < 26000 {
            port = 34000 + ((port - 34000 + 1) % 26000);
            tries += 1;
        }
        used_ports.insert(port);
        cfg.listeners = vec![format!("tcp://0.0.0.0:{port}"), format!("udp://0.0.0.0:{port}")];
        cfg.flags = et_flags(store);
        let mut text = cfg.to_toml();
        // 多实例同进程时管理端口随机分配，避免互相占用
        text.push_str("rpc_portal = \"0\"\n");
        let path = dir.join(format!("net-{i}.toml"));
        if std::fs::write(&path, text).is_err() {
            cleanup_runtime_configs(home);
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        paths.push(path);
    }
    Some(paths)
}

/// 在图形界面里展示/接口返回的脱敏信息（绝不带 secret）
pub fn public_view(store: &Store, id: &Identity) -> Value {
    let configured = store.config_get(KEY_CONFIGURED).map(|v| v == "1").unwrap_or(false);
    let own = own(store, id);
    let joined = joined(store, id);
    let mems = members(store);
    let now = crate::now();
    let contacts = store.contacts().unwrap_or_default();
    let joined_out: Vec<Value> = joined
        .iter()
        .map(|j| json!({
            "owner": j.owner,
            "owner_name": j.owner_name,
            "name": j.name,
            "network": j.network,
            "ip": j.ip,
            "port": j.port,
            "joined_at": j.joined_at,
            "encrypted": true,
        }))
        .collect();
    let own_net = own.as_ref().map(|o| o.network.clone()).unwrap_or_default();
    let members_out: Vec<Value> = mems
        .iter()
        .map(|m| {
            let c = contacts.iter().find(|c| c.peer_id == m.peer_id);
            let online = c.and_then(|c| c.last_seen).map(|t| t >= now - 15).unwrap_or(false);
            let ip = if own_net.is_empty() { m.ip.clone() } else { lan_ip_in(&own_net, &m.peer_id) };
            json!({
                "peer_id": m.peer_id,
                "name": c.and_then(|c| c.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| m.name.clone()),
                "ip": ip,
                "online": online,
                "joined_at": m.joined_at,
            })
        })
        .collect();
    let joined_count = joined_out.len();
    match own {
        Some(o) => json!({
            "ok": true,
            "configured": configured,
            "enabled": o.enabled,
            "running": false,
            "name": o.name,
            "network": o.network,
            "ip": o.ip,
            "port": o.port,
            "addr": format!("{}:{}", o.ip, o.port),
            "secret_set": !o.secret.is_empty(),
            "secret_masked": "已用本机私钥加密保存",
            "members": members_out,
            "joined": joined_out,
            "joined_count": joined_count,
            "networks": 1 + joined_count,
            "params": params_view(&et_flags(store)),
            "no_port_forward": true,
        }),
        None => json!({
            "ok": true,
            "configured": configured,
            "enabled": false,
            "running": false,
            "name": "",
            "network": "",
            "ip": "",
            "port": 0,
            "addr": "",
            "secret_set": false,
            "members": members_out,
            "joined": joined_out,
            "joined_count": joined_count,
            "networks": joined_count,
            "params": params_view(&et_flags(store)),
            "no_port_forward": true,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp_home(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("fxqe-lan-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn own_setup_encrypts_secret_at_rest() {
        let home = tmp_home("own");
        let store = Store::open(&home.join("fxqe.db")).unwrap();
        let id = Identity::generate();
        let secret = generate_secret();
        let o = setup_own(&store, &id, "小明的局域网", &secret).unwrap();
        assert_eq!(o.name, "小明的局域网");
        assert!(o.network.starts_with("fxqe-lan-"));
        assert_eq!(o.network, default_network(&id.peer_id()));
        assert_eq!(o.ip, lan_ip_in(&o.network, &id.peer_id()));
        // 数据库里没有明文密钥
        let raw = store.config_get(KEY_SECRET_SEALED).unwrap();
        assert!(!raw.contains(&secret));
        assert_ne!(raw, secret);
        // 解密后一致
        assert_eq!(own(&store, &id).unwrap().secret, secret);
        // 另一把身份解不开
        let other = Identity::generate();
        assert!(own(&store, &other).is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn invite_is_stored_sealed_with_receiver_key() {
        let home_a = tmp_home("a");
        let home_b = tmp_home("b");
        let sa = Store::open(&home_a.join("fxqe.db")).unwrap();
        let sb = Store::open(&home_b.join("fxqe.db")).unwrap();
        let a = Identity::generate();
        let b = Identity::generate();
        let secret_a = generate_secret();
        setup_own(&sa, &a, "A 的网", &secret_a).unwrap();
        let inv = own_invite(&sa, &a).unwrap();
        let j = accept_invite(&sb, &b, &inv).unwrap();
        assert_eq!(j.network, own(&sa, &a).unwrap().network);
        assert_eq!(j.ip, own(&sa, &a).unwrap().ip);
        assert_eq!(j.port, own(&sa, &a).unwrap().port);
        // 数据库里只有密文
        let raw = sb.config_get(&format!("{KEY_JOIN_PREFIX}{}", a.peer_id())).unwrap();
        assert!(!raw.contains(&secret_a));
        assert!(!raw.contains("A 的网"));
        // B 自己能解出完整记录
        let list = joined(&sb, &b);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].secret, secret_a);
        assert_eq!(list[0].name, "A 的网");
        // 换一把身份/另一台机器解不开
        let c = Identity::generate();
        assert!(joined(&sb, &c).is_empty());
        // 握手来源绑定：别人转发的 A 邀请不能冒充成 C 发来的
        assert!(accept_invite_from(&sb, &b, &inv, &c.peer_id()).is_none());
        assert!(accept_invite_from(&sb, &b, &inv, &a.peer_id()).is_some());
        let _ = std::fs::remove_dir_all(&home_a);
        let _ = std::fs::remove_dir_all(&home_b);
    }

    #[test]
    fn invite_validation_rejects_bad_input() {
        let home = tmp_home("bad");
        let store = Store::open(&home.join("fxqe.db")).unwrap();
        let b = Identity::generate();
        let a = Identity::generate();
        // 非法 owner
        let bad = json!({"owner":"xyz","name":"x","network":"fxqe-lan-x","secret":"123456"});
        assert!(accept_invite(&store, &b, &bad).is_none());
        // 自己发来的/自己的邀请不接受
        setup_own(&store, &b, "我自己", "abcdef123456").unwrap();
        let self_inv = own_invite(&store, &b).unwrap();
        assert!(accept_invite(&store, &b, &self_inv).is_none());
        // 空密钥
        let bad2 = json!({"owner": a.peer_id(), "name": "x", "network": default_network(&a.peer_id()), "secret": ""});
        assert!(accept_invite(&store, &b, &bad2).is_none());
        // 网络名不是 owner 的确定性网络 → 拒绝
        let bad3 = json!({"owner": a.peer_id(), "name": "x", "network": "fxqe-lan-000000000000", "secret": "1234567890"});
        assert!(accept_invite(&store, &b, &bad3).is_none());
        // 邀请里伪造的 ip/port 会被忽略，按 owner 重新推导
        let ok = json!({"owner": a.peer_id(), "name": "x", "network": default_network(&a.peer_id()), "secret": "1234567890", "ip": "8.8.8.8", "port": 1});
        let j = accept_invite(&store, &b, &ok).unwrap();
        assert_eq!(j.ip, lan_ip(&a.peer_id()));
        assert_eq!(j.port, lan_port(&a.peer_id()));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn runtime_configs_cover_own_and_joined_without_port_or_subnet_conflict() {
        let home_a = tmp_home("ra");
        let home_b = tmp_home("rb");
        let sa = Store::open(&home_a.join("fxqe.db")).unwrap();
        let sb = Store::open(&home_b.join("fxqe.db")).unwrap();
        let a = Identity::generate();
        let b = Identity::generate();
        setup_own(&sa, &a, "A 网", "secret-aaa-111").unwrap();
        setup_own(&sb, &b, "B 网", "secret-bbb-222").unwrap();
        let inv_b = own_invite(&sb, &b).unwrap();
        accept_invite_from(&sa, &a, &inv_b, &b.peer_id()).unwrap();
        let nets = runtime_networks(&sa, &a);
        assert_eq!(nets.len(), 2);
        let paths = write_runtime_configs(&home_a, &sa, &a, "小明").unwrap();
        assert_eq!(paths.len(), 2);
        let mut ips = HashSet::new();
        let mut ports = HashSet::new();
        let mut text_all = String::new();
        for p in &paths {
            let text = std::fs::read_to_string(p).unwrap();
            text_all.push_str(&text);
            let ip_line = text.lines().find(|l| l.starts_with("ipv4 = ")).unwrap();
            let ip = ip_line.split('"').nth(1).unwrap().to_string();
            assert!(ip.ends_with("/20"));
            let subnet = ip.rsplit_once('.').unwrap().0.to_string();
            assert!(ips.insert(subnet), "不同网络必须使用不同 /20 网段");
            let l_line = text.lines().find(|l| l.starts_with("listeners = ")).unwrap();
            let port: u16 = l_line.split("0.0.0.0:").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
            assert!(port >= 34000);
            assert_ne!(port, lan_port(&a.peer_id()), "EasyTier 监听端口不能和 FXQE 应用端口撞车");
            assert!(ports.insert(port), "同一进程里各网络监听端口不能冲突");
            assert!(text.contains("rpc_portal = \"0\""));
            assert!(text.contains("network_secret = "));
        }
        assert!(text_all.contains(&default_network(&a.peer_id())));
        assert!(text_all.contains(&default_network(&b.peer_id())));
        assert!(text_all.contains("secret-aaa-111"));
        assert!(text_all.contains("secret-bbb-222"));
        cleanup_runtime_configs(&home_a);
        assert!(!runtime_dir(&home_a).exists());
        let _ = std::fs::remove_dir_all(&home_a);
        let _ = std::fs::remove_dir_all(&home_b);
    }

    #[test]
    fn renamed_and_proof() {
        let home_a = tmp_home("rna");
        let home_b = tmp_home("rnb");
        let sa = Store::open(&home_a.join("fxqe.db")).unwrap();
        let sb = Store::open(&home_b.join("fxqe.db")).unwrap();
        let a = Identity::generate();
        let b = Identity::generate();
        setup_own(&sa, &a, "旧名字", "secret-aaa-111").unwrap();
        let inv = own_invite(&sa, &a).unwrap();
        accept_invite(&sb, &b, &inv).unwrap();
        let net = own(&sa, &a).unwrap().network;
        assert!(!update_joined_name(&sb, &b, "badowner", &net, "黑客"));
        assert!(update_joined_name(&sb, &b, &a.peer_id(), &net, "新名字"));
        assert_eq!(joined(&sb, &b)[0].name, "新名字");
        // 知情证明：正确密钥能通过，错误密钥过不了，且证明里不包含明文密钥
        let secret = "secret-aaa-111";
        let proof = join_proof(&net, &b.peer_id(), secret);
        assert_eq!(proof, join_proof(&net, &b.peer_id(), secret));
        assert_ne!(proof, join_proof(&net, &b.peer_id(), "wrong-secret"));
        assert!(!proof.contains(secret));
        // 成员 IP 按「我的网络」推导，而不是成员自己的网络
        let net_a = own(&sa, &a).unwrap().network;
        assert!(add_member(&sa, &net_a, &b.peer_id(), "Bob", 1));
        let ms = members(&sa);
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].ip, lan_ip_in(&net_a, &b.peer_id()));
        // 删除好友后忘掉对方网络密钥与成员记录（不再自动加入对方网络）
        assert!(forget_peer(&sa, &b.peer_id()));
        assert!(members(&sa).is_empty());
        assert!(forget_peer(&sb, &a.peer_id()));
        assert!(joined(&sb, &b).is_empty());
        let _ = std::fs::remove_dir_all(&home_a);
        let _ = std::fs::remove_dir_all(&home_b);
    }
}