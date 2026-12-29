//! 节点健康：探测 → 记录 → 自动剔除失效中继 → 给出人话提示。
//!
//! 关键原则：不把「本机 DNS 坏了」误判成「这个域名死了」。
//! 每次探测前先确认本机 DNS 能不能解析一个众所周知的主机名；
//! 解析不了就整体标记为 unknown，不写进 fail_streak。

use serde::{Deserialize, Serialize};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use crate::nodes::{self, NodeEntry};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Health {
    pub url: String,
    pub last_ok: Option<i64>,
    pub last_fail: Option<i64>,
    pub fail_streak: u32,
    pub ok_streak: u32,
    pub last_rtt_ms: Option<u64>,
    #[serde(default)]
    pub last_error: String,
    #[serde(default)]
    pub auto_disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// 连上了
    Up,
    /// 域名解析不到（且本机 DNS 是好的）
    DnsDead,
    /// 域名能解析，端口连不上
    PortClosed,
    /// 协议本身测不了（udp/quic），或本机 DNS 异常
    Unknown,
}

pub fn health_path(home: &Path) -> PathBuf {
    home.join("node_health.json")
}

pub fn load(home: &Path) -> Vec<Health> {
    std::fs::read_to_string(health_path(home))
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<Health>>(&s).ok())
        .unwrap_or_default()
}

pub fn save(home: &Path, list: &[Health]) {
    let _ = std::fs::write(health_path(home), serde_json::to_string_pretty(list).unwrap_or_default());
}

fn get<'a>(list: &'a mut Vec<Health>, url: &str) -> &'a mut Health {
    if let Some(i) = list.iter().position(|h| h.url == url) {
        return &mut list[i];
    }
    list.push(Health { url: url.to_string(), ..Default::default() });
    { let n = list.len(); &mut list[n - 1] }
}

/// 本机 DNS 是否可用：解析一个必然存在的主机名。结果缓存，避免每次探测都多打一次。
fn local_dns_ok() -> bool {
    static CACHE: OnceLock<bool> = OnceLock::new();
    *CACHE.get_or_init(|| {
        let probe = ["dns.alidns.com:443", "www.baidu.com:443", "one.one.one.one:443"];
        probe.iter().any(|a| {
            a.to_socket_addrs()
                .map(|mut it| it.next().is_some())
                .unwrap_or(false)
        })
    })
}

fn resolve(host: &str, port: u16) -> Option<std::net::SocketAddr> {
    let target = format!("{host}:{port}");
    let mut it = target.to_socket_addrs().ok()?;
    it.next()
}

/// 单节点探测。tcp/ws/wss 做 TCP 连接；udp/quic 只做域名解析（协议握手测不了）。
pub fn check_one(url: &str, timeout_ms: u64) -> (Level, Option<u64>) {
    let Some((host, port)) = crate::easytier::host_of(url) else {
        return (Level::Unknown, None);
    };
    let scheme = url.split("://").next().unwrap_or("");
    let tcp_like = matches!(scheme, "tcp" | "ws" | "wss");
    let sock = match resolve(&host, port) {
        Some(s) => s,
        None => {
            return if local_dns_ok() {
                (Level::DnsDead, None)
            } else {
                (Level::Unknown, None)
            }
        }
    };
    if !tcp_like {
        // udp/quic：域名活着，是否能通只能交给 EasyTier 自己判定
        return (Level::Unknown, None);
    }
    let started = std::time::Instant::now();
    match TcpStream::connect_timeout(&sock, Duration::from_millis(timeout_ms)) {
        Ok(_) => (Level::Up, Some(started.elapsed().as_millis() as u64)),
        Err(_) => (Level::PortClosed, None),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub url: String,
    pub name: String,
    pub enabled: bool,
    pub level: String,
    pub rtt_ms: Option<u64>,
    pub fail_streak: u32,
    pub last_ok: Option<i64>,
    pub last_error: String,
    pub auto_disabled: bool,
    pub hint: String,
}

fn level_str(l: &Level) -> &'static str {
    match l {
        Level::Up => "up",
        Level::DnsDead => "dns_dead",
        Level::PortClosed => "port_closed",
        Level::Unknown => "unknown",
    }
}

fn hint_for(level: &Level, enabled: bool, auto: bool) -> String {
    if auto {
        return "已自动停用：连续不可达。确认服务器恢复后点“恢复”".into();
    }
    if !enabled {
        return "已手动停用".into();
    }
    match level {
        Level::Up => "可用".into(),
        Level::DnsDead => "域名解析不到，这条基本废了，建议删掉或改成自建".into(),
        Level::PortClosed => "域名在，端口连不上：可能是防火墙 / 服务没起 / 端口改了".into(),
        Level::Unknown => "这条测不出结果（udp/quic 或本机 DNS 异常），交给 EasyTier 实际连接时判断".into(),
    }
}

/// 并发探测全部节点，更新健康记录，并按规则自动停用。
/// 返回逐条结果（含提示）。`apply_auto_disable=false` 时只报告不改清单，用于「只是看看」。
pub fn sweep(home: &Path, timeout_ms: u64, apply_auto_disable: bool) -> Vec<Row> {
    let mut list = nodes::load(home);
    let mut health = load(home);
    let dns_ok = local_dns_ok();

    // 每个节点一个线程：节点数不多（几十条），线程比线程池简单可靠
    let plan: Vec<(String, String, bool)> = list
        .iter()
        .map(|n| (n.url.clone(), n.name.clone(), n.enabled))
        .collect();
    let mut handles = Vec::new();
    for (url, name, enabled) in plan {
        let t = timeout_ms;
        handles.push(std::thread::spawn(move || {
            let (level, rtt) = check_one(&url, t);
            (url, name, enabled, level, rtt)
        }));
    }

    let mut rows = Vec::new();
    for h in handles {
        let Ok((url, name, enabled, level, rtt)) = h.join() else { continue };
        let rec = get(&mut health, &url);
        let ts = crate::now();
        match &level {
            Level::Up => {
                rec.last_ok = Some(ts);
                rec.ok_streak += 1;
                rec.fail_streak = 0;
                rec.last_rtt_ms = rtt;
                rec.last_error.clear();
                if rec.auto_disabled {
                    rec.auto_disabled = false;
                }
            }
            Level::DnsDead | Level::PortClosed => {
                rec.last_fail = Some(ts);
                rec.fail_streak += 1;
                rec.ok_streak = 0;
                rec.last_error = level_str(&level).to_string();
            }
            Level::Unknown => {
                // 测不出来不算失败，什么都不动
            }
        }

        // 自动停用：只对「从来没成功过且连续失败」或「很久以前成功过且持续失败」两种下手
        let stale_ok = rec.last_ok.map(|t| ts - t > 7 * 86400).unwrap_or(true);
        let should_disable = rec.fail_streak >= 3 && rec.last_ok.is_none()
            || rec.fail_streak >= 5 && stale_ok;
        let mut auto = rec.auto_disabled;
        if apply_auto_disable && should_disable && enabled {
            auto = true;
            rec.auto_disabled = true;
            if let Some(n) = list.iter_mut().find(|n| n.url == url) {
                n.enabled = false;
                let stamp = format!(
                    "自动停用：{}（连续 {} 次不可达，原因 {}）",
                    crate::time_stamp(),
                    rec.fail_streak,
                    if rec.last_error.is_empty() { "未知" } else { &rec.last_error }
                );
                if !n.note.contains("自动停用") {
                    n.note = if n.note.is_empty() { stamp } else { format!("{}；{}", n.note, stamp) };
                }
            }
        }

        rows.push(Row {
            url: url.clone(),
            name,
            enabled: list.iter().find(|n| n.url == url).map(|n| n.enabled).unwrap_or(enabled),
            level: level_str(&level).to_string(),
            rtt_ms: rtt,
            fail_streak: rec.fail_streak,
            last_ok: rec.last_ok,
            last_error: rec.last_error.clone(),
            auto_disabled: auto,
            hint: if !dns_ok && level == Level::Unknown {
                "本机 DNS 不可用，判定结果不可信".into()
            } else {
                hint_for(&level, list.iter().find(|n| n.url == url).map(|n| n.enabled).unwrap_or(enabled), auto)
            },
        });
    }

    if apply_auto_disable {
        let _ = nodes::save(home, &list);
    }
    save(home, &health);
    rows
}

/// 恢复一条被自动停用的节点
pub fn restore(home: &Path, key: &str) -> Vec<NodeEntry> {
    let mut health = load(home);
    for h in health.iter_mut() {
        if h.url == key {
            h.auto_disabled = false;
            h.fail_streak = 0;
            h.last_error.clear();
        }
    }
    save(home, &health);
    let list = nodes::set_enabled(home, key, true);
    // 清掉 note 里的自动停用字样，保留其它备注
    let mut list2 = list.clone();
    for n in list2.iter_mut() {
        if n.url == key || n.name == key {
            n.note = n
                .note
                .split('；')
                .filter(|p| !p.starts_with("自动停用"))
                .collect::<Vec<_>>()
                .join("；");
        }
    }
    let _ = nodes::save(home, &list2);
    list2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fxqe_health_{tag}_{}", crate::now()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn streak_and_autodisable() {
        let home = tmp("disable");
        nodes::reset(&home);
        // 用本机临时释放的端口，保证在代理/沙箱环境里也是确定的「端口关闭」而不是被代理放行
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        drop(l);
        let url = format!("tcp://{addr}");
        nodes::add(&home, &url, "死节点", Some(true)).unwrap();
        // 直接手工构造「连续失败且从未成功」的记录，验证规则
        let mut health = load(&home);
        health.push(Health {
            url: url.clone(),
            last_ok: None,
            last_fail: Some(crate::now()),
            fail_streak: 3,
            ..Default::default()
        });
        save(&home, &health);
        let rows = sweep(&home, 300, true);
        let dead = rows.iter().find(|r| r.url == url).unwrap();
        assert!(dead.fail_streak >= 3);
        assert!(dead.auto_disabled, "连续 3 次不可达应自动停用");
        let list = nodes::load(&home);
        assert!(!list.iter().find(|n| n.url == url).unwrap().enabled);
    }

    #[test]
    fn restore_clears_auto_flag() {
        let home = tmp("restore");
        nodes::reset(&home);
        nodes::add(&home, "tcp://198.51.100.2:11010", "x", Some(true)).unwrap();
        let mut health = load(&home);
        health.push(Health {
            url: "tcp://198.51.100.2:11010".into(),
            fail_streak: 9,
            auto_disabled: true,
            ..Default::default()
        });
        save(&home, &health);
        nodes::set_enabled(&home, "tcp://198.51.100.2:11010", false);
        let list = restore(&home, "tcp://198.51.100.2:11010");
        let n = list.iter().find(|n| n.url == "tcp://198.51.100.2:11010").unwrap();
        assert!(n.enabled);
        let h = load(&home).into_iter().find(|h| h.url == "tcp://198.51.100.2:11010").unwrap();
        assert!(!h.auto_disabled);
        assert_eq!(h.fail_streak, 0);
    }

    #[test]
    fn unknown_does_not_penalize() {
        // 域名可解析的 udp 地址：协议层测不出来，必须判 unknown 且不累积失败
        let (level, rtt) = check_one("udp://127.0.0.1:11010", 200);
        assert_eq!(level, Level::Unknown);
        assert!(rtt.is_none());

        // tcp 连本机一个必定没人监听的端口 → port_closed
        let (level2, _) = check_one("tcp://127.0.0.1:9", 200);
        assert_eq!(level2, Level::PortClosed);
    }
}