//! EasyTier 集成：公共节点清单、配置生成、进程托管与连通性探测。

use serde::{Deserialize, Serialize};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicNode {
    pub name: &'static str,
    pub url: &'static str,
    /// official = 官方文档/仓库明确列出；community = 社区文档提到，需实测
    pub source: &'static str,
}

/// 已知公共节点全集（tcp/udp 各一份）。
/// 说明：官方仓库内硬编码仅 tcp://public.easytier.top:11010；
/// 其余为官方文档与社区文档中出现过的节点，运行时会逐个实测，不通的自动跳过。
pub const PUBLIC_NODES: &[PublicNode] = &[
    // ---- 官方仓库/文档明确出现的主机名 ----
    PublicNode { name: "top-tcp", url: "tcp://public.easytier.top:11010", source: "official" },
    PublicNode { name: "top-udp", url: "udp://public.easytier.top:11010", source: "official" },
    PublicNode { name: "top-ws", url: "ws://public.easytier.top:11010", source: "protocol-variant" },
    PublicNode { name: "top-wss", url: "wss://public.easytier.top:11010", source: "protocol-variant" },
    PublicNode { name: "top-quic", url: "quic://public.easytier.top:11010", source: "protocol-variant" },
    PublicNode { name: "cn-tcp", url: "tcp://public.easytier.cn:11010", source: "official-doc" },
    PublicNode { name: "cn-udp", url: "udp://public.easytier.cn:11010", source: "official-doc" },
    PublicNode { name: "cn-ws", url: "ws://public.easytier.cn:11010", source: "protocol-variant" },
    PublicNode { name: "cn-wss", url: "wss://public.easytier.cn:11010", source: "protocol-variant" },
    PublicNode { name: "cn-quic", url: "quic://public.easytier.cn:11010", source: "protocol-variant" },
    // ---- 旧版官方 README 里的 1.x 共享节点 ----
    PublicNode { name: "kkr-tcp", url: "tcp://easytier.public.kkrainbow.top:11010", source: "official-old" },
    PublicNode { name: "kkr-udp", url: "udp://easytier.public.kkrainbow.top:11010", source: "official-old" },
    PublicNode { name: "kkr-ws", url: "ws://easytier.public.kkrainbow.top:11010", source: "protocol-variant" },
    PublicNode { name: "kkr-wss", url: "wss://easytier.public.kkrainbow.top:11010", source: "protocol-variant" },
    PublicNode { name: "kkr-quic", url: "quic://easytier.public.kkrainbow.top:11010", source: "protocol-variant" },
    // ---- 社区文档提到的备用域名 ----
    PublicNode { name: "cn2-tcp", url: "tcp://public2.easytier.cn:11010", source: "community" },
    PublicNode { name: "cn2-udp", url: "udp://public2.easytier.cn:11010", source: "community" },
    PublicNode { name: "com-tcp", url: "tcp://public.easytier.com:11010", source: "community" },
    PublicNode { name: "com-udp", url: "udp://public.easytier.com:11010", source: "community" },
    PublicNode { name: "cn2-wss", url: "wss://public2.easytier.cn:11010", source: "protocol-variant" },
    PublicNode { name: "cn2-quic", url: "quic://public2.easytier.cn:11010", source: "protocol-variant" },
];

pub fn host_of(url: &str) -> Option<(String, u16)> {
    let rest = url.split("://").nth(1)?;
    let rest = rest.split('/').next()?;
    let mut parts = rest.rsplitn(2, ':');
    let port = parts.next()?.parse::<u16>().ok()?;
    let host = parts.next()?.to_string();
    Some((host, port))
}

/// 连通性测试：仅对 tcp:// 节点有效，udp 节点标记为 unknown
pub fn probe(url: &str, timeout_ms: u64) -> Option<u128> {
    if !url.starts_with("tcp://") {
        return None;
    }
    let (host, port) = host_of(url)?;
    let addr = format!("{host}:{port}");
    let sock = addr.to_socket_addrs().ok()?.next()?;
    let started = std::time::Instant::now();
    match TcpStream::connect_timeout(&sock, Duration::from_millis(timeout_ms)) {
        Ok(_) => Some(started.elapsed().as_millis()),
        Err(_) => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    pub name: String,
    pub url: String,
    pub source: String,
    pub reachable: bool,
    pub rtt_ms: Option<u128>,
    pub note: String,
}

pub fn probe_all(timeout_ms: u64) -> Vec<ProbeResult> {
    PUBLIC_NODES
        .iter()
        .map(|n| {
            let tcp = n.url.starts_with("tcp://");
            let rtt = probe(n.url, timeout_ms);
            ProbeResult {
                name: n.name.into(),
                url: n.url.into(),
                source: n.source.into(),
                reachable: rtt.is_some(),
                rtt_ms: rtt,
                note: if tcp { "tcp 直测".into() } else { "udp 无法用 connect 判定，留待 EasyTier 实测".into() },
            }
        })
        .collect()
}

/// EasyTier v2.6 [flags] 里与本项目相关的开关。
/// 默认关闭 UPnP（不在路由器上自动开放端口）；UDPS/TCP 打洞默认开启；默认中继局域网 UDP 广播（便于联机大厅/开服发现）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EtFlags {
    #[serde(default = "d_true")]
    pub enable_encryption: bool,
    #[serde(default = "d_true")]
    pub enable_ipv6: bool,
    #[serde(default = "d_mtu")]
    pub mtu: u32,
    #[serde(default)]
    pub latency_first: bool,
    /// true = 关闭 P2P 直连（只走公共/自建中继）
    #[serde(default)]
    pub disable_p2p: bool,
    #[serde(default)]
    pub p2p_only: bool,
    #[serde(default)]
    pub disable_udp_hole_punching: bool,
    #[serde(default)]
    pub disable_tcp_hole_punching: bool,
    #[serde(default = "d_true")]
    pub multi_thread: bool,
    #[serde(default)]
    pub accept_dns: bool,
    #[serde(default)]
    pub private_mode: bool,
    #[serde(default = "d_true")]
    pub enable_udp_broadcast_relay: bool,
    /// true = 禁止 EasyTier 通过 UPnP/NAT-PMP 在路由器上开端口（默认 true，不转发端口）
    #[serde(default = "d_true")]
    pub disable_upnp: bool,
    #[serde(default = "d_proto")]
    pub default_protocol: String,
}

fn d_true() -> bool { true }
fn d_mtu() -> u32 { 1380 }
fn d_proto() -> String { "tcp".to_string() }

impl Default for EtFlags {
    fn default() -> Self {
        Self {
            enable_encryption: true,
            enable_ipv6: true,
            mtu: 1380,
            latency_first: false,
            disable_p2p: false,
            p2p_only: false,
            disable_udp_hole_punching: false,
            disable_tcp_hole_punching: false,
            multi_thread: true,
            accept_dns: false,
            private_mode: false,
            enable_udp_broadcast_relay: true,
            disable_upnp: true,
            default_protocol: "tcp".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EtConfig {
    pub inst_name: String,
    pub network: String,
    pub network_secret: String,
    pub ipv4: Option<String>,
    pub dhcp: bool,
    pub listeners: Vec<String>,
    pub peers: Vec<String>,
    pub hostname: Option<String>,
    #[serde(default)]
    pub flags: EtFlags,
}

fn toml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

impl EtConfig {
    /// 生成 EasyTier v2.6.x 真正能解析的 TOML（network_identity / [[peer]] / [flags]）
    pub fn to_toml(&self) -> String {
        let mut s = String::new();
        s.push_str("# Generated by fxqe (EasyTier v2.6.x config)\n");
        s.push_str(&format!("instance_name = \"{}\"\n", toml_escape(&self.inst_name)));
        if let Some(h) = &self.hostname {
            s.push_str(&format!("hostname = \"{}\"\n", toml_escape(h)));
        }
        if let Some(ip) = &self.ipv4 {
            s.push_str(&format!("ipv4 = \"{}\"\n", toml_escape(ip)));
            s.push_str("dhcp = false\n");
        } else if self.dhcp {
            s.push_str("dhcp = true\n");
        }
        s.push_str(&format!(
            "listeners = [{}]\n",
            self.listeners
                .iter()
                .map(|l| format!("\"{}\"", toml_escape(l)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        s.push_str("\n[network_identity]\n");
        s.push_str(&format!("network_name = \"{}\"\n", toml_escape(&self.network)));
        s.push_str(&format!("network_secret = \"{}\"\n", toml_escape(&self.network_secret)));
        for p in &self.peers {
            s.push_str("\n[[peer]]\n");
            s.push_str(&format!("uri = \"{}\"\n", toml_escape(p)));
        }
        let f = &self.flags;
        s.push_str("\n[flags]\n");
        s.push_str(&format!("default_protocol = \"{}\"\n", toml_escape(&f.default_protocol)));
        s.push_str(&format!("enable_encryption = {}\n", f.enable_encryption));
        s.push_str(&format!("enable_ipv6 = {}\n", f.enable_ipv6));
        s.push_str(&format!("mtu = {}\n", f.mtu.clamp(1200, 1500)));
        s.push_str(&format!("latency_first = {}\n", f.latency_first));
        s.push_str(&format!("disable_p2p = {}\n", f.disable_p2p));
        s.push_str(&format!("p2p_only = {}\n", f.p2p_only));
        s.push_str(&format!("disable_udp_hole_punching = {}\n", f.disable_udp_hole_punching));
        s.push_str(&format!("disable_tcp_hole_punching = {}\n", f.disable_tcp_hole_punching));
        s.push_str(&format!("multi_thread = {}\n", f.multi_thread));
        s.push_str(&format!("accept_dns = {}\n", f.accept_dns));
        s.push_str(&format!("private_mode = {}\n", f.private_mode));
        s.push_str(&format!("enable_udp_broadcast_relay = {}\n", f.enable_udp_broadcast_relay));
        s.push_str(&format!("disable_upnp = {}\n", f.disable_upnp));
        s
    }

    /// 生成配置：公共节点全部加入，自建中继追加在后
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_toml())
    }
}

pub struct EtProcess {
    child: Child,
}

impl EtProcess {
    pub fn spawn(binary: &str, config: &Path, log: &Path) -> std::io::Result<Self> {
        if let Some(parent) = log.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let out = std::fs::File::create(log)?;
        let child = Command::new(binary)
            .arg("-c")
            .arg(config)
            .stdout(Stdio::from(out))
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self { child })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }
}

/// 生成默认节点清单（公共节点在前，自建中继在后）
pub fn default_peers(extra: &[String]) -> Vec<String> {
    let mut peers: Vec<String> = PUBLIC_NODES.iter().map(|n| n.url.to_string()).collect();
    peers.extend(extra.iter().cloned());
    peers
}

/// 用户自填的中继清单：<home>/peers.txt，一行一个，支持 tcp/udp/ws/wss/quic 与注释
pub fn load_user_peers(home: &Path) -> Vec<String> {
    let path = home.join("peers.txt");
    let Ok(text) = std::fs::read_to_string(path) else { return vec![] };
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.to_string())
        .collect()
}

/// 去重后的完整节点清单（内置 + 用户自填），顺序保留
pub fn merged_peers(home: &Path, extra: &[String]) -> Vec<String> {
    let mut all = default_peers(extra);
    all.extend(load_user_peers(home));
    let mut seen = std::collections::HashSet::new();
    all.retain(|p| seen.insert(p.clone()));
    all
}

// ---------------------------------------------------------------------------
// 公共节点实测 → 只把确认在线的写进配置（在线清单缓存到 online_peers.txt）
// ---------------------------------------------------------------------------

/// 实测所有公共节点：返回「确认在线」的 URL 列表。
/// 同一个主机名下只要 tcp 端口能连上，就把该主机的 tcp/udp/ws/wss/quic 变体都算在线。
pub fn online_peers(timeout_ms: u64) -> Vec<String> {
    let mut alive_hosts: std::collections::HashSet<String> = std::collections::HashSet::new();
    for n in PUBLIC_NODES {
        if n.url.starts_with("tcp://") && probe(n.url, timeout_ms).is_some() {
            if let Some((h, _)) = host_of(n.url) {
                alive_hosts.insert(h);
            }
        }
    }
    let mut out = Vec::new();
    for n in PUBLIC_NODES {
        if let Some((h, _)) = host_of(n.url) {
            if alive_hosts.contains(&h) && !out.contains(&n.url.to_string()) {
                out.push(n.url.to_string());
            }
        }
    }
    out
}

fn online_peers_path(home: &Path) -> std::path::PathBuf {
    home.join("online_peers.txt")
}

/// 实测并把在线节点写入 online_peers.txt（文件首行 # 时间戳）。返回在线节点数。
pub fn refresh_online(home: &Path, timeout_ms: u64) -> usize {
    let list = online_peers(timeout_ms);
    let mut s = format!("# fxqe online peers @ {}\n", crate::now());
    for u in &list {
        s.push_str(u);
        s.push('\n');
    }
    let _ = std::fs::create_dir_all(home);
    let _ = std::fs::write(online_peers_path(home), s);
    list.len()
}

/// 读取缓存（未过期，默认 24 小时内有效）
pub fn cached_online_peers(home: &Path, max_age_secs: i64) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(online_peers_path(home)) else { return vec![] };
    let mut lines = text.lines();
    let Some(first) = lines.next() else { return vec![] };
    let ts: i64 = first.rsplit('@').next().unwrap_or("").trim().parse().unwrap_or(0);
    if ts <= 0 || (crate::now() - ts) > max_age_secs {
        return vec![];
    }
    lines.map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| l.to_string()).collect()
}

/// 生成配置用的完整节点清单：缓存的在线公共节点在前，其余内置/用户自填在后（去重）
pub fn peers_for_config(home: &Path) -> Vec<String> {
    let mut all = cached_online_peers(home, 24 * 3600);
    all.extend(merged_peers(home, &[]));
    let mut seen = std::collections::HashSet::new();
    all.retain(|p| seen.insert(p.clone()));
    all
}

// ---------------------------------------------------------------------------
// EasyTier 自动更新：查 GitHub 最新 tag → 下载对应 zip → 解压替换 easytier-core
// ---------------------------------------------------------------------------

fn run_cmd(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{program} 退出码 {:?}: {}", out.status.code(), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// 读本地 easytier-core 的版本（`--version` 输出里的第一个 数字.数字.数字）
pub fn easytier_version(bin: &str) -> Option<String> {
    let out = Command::new(bin).arg("--version").stdin(Stdio::null()).output().ok()?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    for tok in text.split(|c: char| c.is_whitespace() || c == 'v' || c == ':') {
        let parts: Vec<&str> = tok.split('.').collect();
        if parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
            return Some(tok.to_string());
        }
    }
    None
}

/// 固定 EasyTier 版本（不跟随 /latest，避免上游最新包被替换/投毒）
pub const EASYTIER_PINNED_TAG: &str = "v2.6.4";

/// 固定版本的官方资产 SHA-256（来自 GitHub Release 资产实测）
fn expected_easytier_sha256(asset: &str) -> Option<&'static str> {
    match asset {
        "easytier-linux-x86_64-v2.6.4.zip" => Some("61b659eaedba658fa66fe47d17e1426cdd77e5d02fa15fed447bb4357c09dfd6"),
        "easytier-linux-aarch64-v2.6.4.zip" => Some("f533ec25a7ea714e09f645615012200278058525795cc3bb690ff011aec1a70f"),
        "easytier-windows-x86_64-v2.6.4.zip" => Some("27af91e270e554709b048bd32327fefd2dfce5062ae1e8701af7550c6f525f84"),
        _ => None,
    }
}

/// 返回固定版本 tag（保留函数名兼容旧调用）
pub fn latest_easytier_tag() -> Result<String, String> {
    Ok(EASYTIER_PINNED_TAG.to_string())
}

fn asset_name(tag: &str) -> Result<String, String> {
    let arch = std::env::consts::ARCH; // x86_64 / aarch64
    let os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    let a = match arch {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        _ => return Err(format!("暂不支持自动更新的架构：{arch}")),
    };
    Ok(format!("easytier-{os}-{a}-{tag}.zip"))
}

fn find_file(dir: &Path, name: &str, depth: usize) -> Option<std::path::PathBuf> {
    if depth == 0 {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.is_file() {
            if p.file_name().and_then(|x| x.to_str()).map(|x| x.eq_ignore_ascii_case(name)).unwrap_or(false) {
                return Some(p);
            }
        } else if p.is_dir() {
            subdirs.push(p);
        }
    }
    for d in subdirs {
        if let Some(f) = find_file(&d, name, depth - 1) {
            return Some(f);
        }
    }
    None
}

/// 解压 zip 到目录：依次尝试 unzip / tar(bsdtar，Windows 自带能解 zip) / powershell
fn extract_zip(zip: &Path, dest: &Path) -> Result<(), String> {
    let z = zip.to_string_lossy().to_string();
    let d = dest.to_string_lossy().to_string();
    let mut errs = Vec::new();
    // 优先进程内解包：Windows PE / 精简系统 / Wine 没有 unzip、tar、powershell 也能装
    if crate::appupdate::unzip_all(zip, dest).is_ok() {
        return Ok(());
    }
    errs.push("内置解包未命中");
    if let Ok(_) = run_cmd("unzip", &["-o", "-q", &z, "-d", &d]) {
        return Ok(());
    } else {
        errs.push("unzip 不可用");
    }
    if let Ok(_) = run_cmd("tar", &["-xf", &z, "-C", &d]) {
        return Ok(());
    } else {
        errs.push("tar 解压失败");
    }
    if let Ok(_) = run_cmd("powershell", &["-NoProfile", "-Command", &format!("Expand-Archive -Force -Path '{}' -DestinationPath '{}'", z, d)]) {
        return Ok(());
    } else {
        errs.push("powershell Expand-Archive 失败");
    }
    Err(format!("解压失败：{}", errs.join(" / ")))
}

/// 自动更新 easytier-core：检查最新版 → 下载 → 解压替换 `dest_dir` 里的 easytier-core(.exe) 及附属 DLL。
/// 返回给人看的说明文字。
pub fn update_easytier(dest_dir: &Path, force: bool) -> Result<String, String> {
    let exe_name = if cfg!(target_os = "windows") { "easytier-core.exe" } else { "easytier-core" };
    let dest_bin = dest_dir.join(exe_name);
    let ver_file = dest_dir.join("easytier.version");
    let local_ver = std::fs::read_to_string(&ver_file).ok().map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| if dest_bin.exists() { easytier_version(&dest_bin.to_string_lossy()) } else { None });
    let tag = latest_easytier_tag()?;
    let tag_ver = tag.trim_start_matches('v').to_string();
    if !force {
        if let Some(lv) = &local_ver {
            if *lv == tag_ver {
                return Ok(format!("EasyTier 已是最新 v{lv}"));
            }
        }
    }
    let asset = asset_name(&tag)?;
    let url = format!("https://github.com/EasyTier/EasyTier/releases/download/{tag}/{asset}");
    let tmp_dir = std::env::temp_dir().join(format!("fxqe-et-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let zip_path = tmp_dir.join(&asset);
    let zp = zip_path.to_string_lossy().to_string();
    crate::appupdate::download_any(&url, &zip_path).map_err(|e| format!("下载 EasyTier 失败：{e}"))?;
    let meta = std::fs::metadata(&zip_path).map_err(|e| format!("下载的文件不存在：{e}"))?;
    if meta.len() < 100_000 {
        return Err("下载的文件太小，可能下载失败".into());
    }
    // 固定版本 + SHA-256 校验：校验不通过直接拒绝安装
    let expect_sha = expected_easytier_sha256(&asset)
        .ok_or_else(|| format!("没有内置 {asset} 的 SHA-256，拒绝安装未校验的 EasyTier 更新"))?;
    let got = crate::crypto::sha256_file(&zip_path).ok_or("计算下载文件 SHA-256 失败")?;
    if !got.eq_ignore_ascii_case(expect_sha) {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(format!("EasyTier 下载校验失败：期望 SHA-256 {expect_sha}，实际 {got}"));
    }
    let out_dir = tmp_dir.join("x");
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    extract_zip(&zip_path, &out_dir)?;
    let src_bin = find_file(&out_dir, exe_name, 3).ok_or_else(|| "压缩包里没找到 easytier-core".to_string())?;
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    std::fs::copy(&src_bin, &dest_bin).map_err(|e| format!("替换 {exe_name} 失败（可能正在运行）：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dest_bin, std::fs::Permissions::from_mode(0o755));
    }
    // Windows 版还需要 WinDivert64.sys / wintun.dll / Packet.dll
    for extra in ["WinDivert64.sys", "wintun.dll", "Packet.dll"] {
        if let Some(f) = find_file(&out_dir, extra, 3) {
            let _ = std::fs::copy(&f, dest_dir.join(extra));
        }
    }
    let _ = std::fs::write(&ver_file, format!("{tag_ver}\n"));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let old = local_ver.unwrap_or_else(|| "无".into());
    Ok(format!("EasyTier 已从 v{old} 更新到 {tag}"))
}

// ---------------------------------------------------------------------------
// 内置公网直连：FXQE 公共网络（公共 EasyTier 节点中转，零配置）
// ---------------------------------------------------------------------------
// 思路借鉴 Tailscale/ZeroTier 的「固定虚拟网 + 公共中继」，但不需要用户自建服务器：
// 所有开启公网直连的 FXQE 加入同一个 EasyTier 虚拟网；虚拟 IP 与监听端口都由 peer_id
// 确定性推导，好友只需要知道对方 32 位网络 ID 就能算出地址并发起连接。
// 安全边界：EasyTier 网络本身只是通道，FXQE 的 link 加密握手 + ML-DSA-87 身份验签仍是
// 真正的信任根；公共网络里其他成员无法冒充好友，也无法解开 FXQE 会话。
pub const PUBLIC_MESH_NETWORK: &str = "fxqe-community";
pub const PUBLIC_MESH_SECRET: &str = "fxqe-community-mesh-v1";

fn fnv64(s: &[u8], seed: u64) -> u64 {
    let mut h = seed;
    for b in s {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// peer_id → 确定性虚拟 IP（10.126.2-251.2-251，约 6.25 万个不冲突地址）
pub fn public_mesh_ip(peer_id: &str) -> String {
    let h = fnv64(peer_id.trim().as_bytes(), 0xcbf29ce484222325);
    let a = 2 + (h % 250) as u8;
    let b = 2 + ((h >> 24) % 250) as u8;
    format!("10.126.{a}.{b}")
}

/// peer_id → 公网直连监听端口（14000-32999，确定性，多开也自动错开）
pub fn public_mesh_port(peer_id: &str) -> u16 {
    let h = fnv64(peer_id.trim().as_bytes(), 0x9e3779b97f4a7c15);
    14000 + (h % 19000) as u16
}

/// peer_id → 公网直连完整地址 `虚拟IP:监听端口`
/// Android 无 TUN 模式使用的本机 SOCKS5 端口（21000-29999，按 peer_id 确定性推导）
pub fn public_mesh_socks5_port(peer_id: &str) -> u16 {
    let h = fnv64(peer_id.trim().as_bytes(), 0x2545f4914f6cdd1d);
    21000 + (h % 9000) as u16
}

/// 生成 EasyTier v2.6.x 兼容的公共网络配置（Android 无 TUN 模式：no_tun + 本机 SOCKS5 出口）。
/// 无 TUN 时仍可被其他节点通过虚拟 IP 访问，主动访问其他节点则通过 SOCKS5 代理。
pub fn public_mesh_config_toml(peer_id: &str, hostname: &str, no_tun: bool, socks5_port: u16) -> String {
    let h = fnv64(peer_id.trim().as_bytes(), 0x517cc1b727220a95);
    let listen = 34000 + (h % 20000) as u16;
    let hostname = hostname.replace('\\', "\\\\").replace('"', "\\\"");
    let mut s = String::new();
    s.push_str("# Generated by fxqe (EasyTier v2.6.x config, Android no-tun)\n");
    s.push_str(&format!("instance_name = \"fxqe-{}\"\n", peer_id.chars().take(6).collect::<String>()));
    s.push_str(&format!("hostname = \"{}\"\n", hostname));
    s.push_str(&format!("ipv4 = \"{}\"\n", public_mesh_ip(peer_id)));
    s.push_str("dhcp = false\n");
    s.push_str(&format!(
        "listeners = [\"tcp://0.0.0.0:{listen}\", \"udp://0.0.0.0:{listen}\"]\n"
    ));
    if no_tun && socks5_port > 0 {
        s.push_str(&format!("socks5_proxy = \"socks5://127.0.0.1:{socks5_port}\"\n"));
    }
    s.push_str("\n[network_identity]\n");
    s.push_str(&format!("network_name = \"{}\"\n", PUBLIC_MESH_NETWORK));
    s.push_str(&format!("network_secret = \"{}\"\n", PUBLIC_MESH_SECRET));
    for n in PUBLIC_NODES {
        s.push_str("\n[[peer]]\n");
        s.push_str(&format!("uri = \"{}\"\n", n.url));
    }
    s.push_str("\n[flags]\n");
    s.push_str(&format!("no_tun = {}\n", if no_tun { "true" } else { "false" }));
    s.push_str("enable_encryption = true\n");
    s
}

pub fn public_mesh_addr(peer_id: &str) -> String {
    format!("{}:{}", public_mesh_ip(peer_id), public_mesh_port(peer_id))
}

/// 是否为 FXQE 网络 ID（32 位十六进制，允许大小写）
pub fn is_peer_id(s: &str) -> bool {
    let s = s.trim();
    s.len() == 32 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// 生成公网直连使用的 EasyTier 配置（公共网络 + 内置/社区公共节点）
pub fn public_mesh_config(peer_id: &str, home: &Path, hostname: &str) -> EtConfig {
    let h = fnv64(peer_id.trim().as_bytes(), 0x517cc1b727220a95);
    let listen = 34000 + (h % 20000) as u16;
    let _ = home;
    EtConfig {
        inst_name: format!("fxqe-{}", peer_id.chars().take(6).collect::<String>()),
        network: PUBLIC_MESH_NETWORK.to_string(),
        network_secret: PUBLIC_MESH_SECRET.to_string(),
        ipv4: Some(public_mesh_ip(peer_id)),
        dhcp: false,
        listeners: vec![format!("tcp://0.0.0.0:{listen}"), format!("udp://0.0.0.0:{listen}")],
        peers: PUBLIC_NODES.iter().map(|n| n.url.to_string()).collect(),
        hostname: Some(hostname.to_string()),
        flags: EtFlags::default(),
    }
}
