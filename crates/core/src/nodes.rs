//! 可编辑的节点清单：内置种子 + 用户修改，落盘 <home>/nodes.json。
//!
//! 字段说明：
//! - relay：能否作为中转。`Some(true)` 明确可中转，`Some(false)` 明确不中转，`None` 未知（按可中转优先排序，但标记为待确认）
//! - enabled：是否参与组网。用户可以关掉不想要的节点而不删记录
//! - source：出处（official / official-doc / community / user）

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::easytier::{self, PublicNode};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeEntry {
    pub url: String,
    pub name: String,
    pub source: String,
    /// 是否可中转：true 可，false 不可，null 未知
    pub relay: Option<bool>,
    pub enabled: bool,
    #[serde(default)]
    pub note: String,
}

pub fn nodes_path(home: &Path) -> PathBuf {
    home.join("nodes.json")
}

fn seed_from_builtin() -> Vec<NodeEntry> {
    easytier::PUBLIC_NODES
        .iter()
        .map(|n| entry_from_builtin(n))
        .collect()
}

fn entry_from_builtin(n: &PublicNode) -> NodeEntry {
    // 2026-12-14 实测：这些历史地址要么 NXDOMAIN，要么端口关闭。
    // 不假装它们「可中转」，统一标成未知并在备注里写清校验结论。
    let note = match n.source {
        "official" | "official-doc" => "2026-12-14 校验：public.easytier.cn NXDOMAIN，top 只是它的 CNAME".to_string(),
        "official-old" => "2026-12-14 校验：kkrainbow 域名 NXDOMAIN".to_string(),
        "community" => "2026-12-14 校验：DNS 可解析但 11010 端口关闭".to_string(),
        _ => "协议变体，依赖同一主机，随之失效".to_string(),
    };
    NodeEntry {
        url: n.url.to_string(),
        name: n.name.to_string(),
        source: n.source.to_string(),
        relay: None,
        enabled: true,
        note,
    }
}

/// 读取清单：文件不存在就用内置种子并落盘
pub fn load(home: &Path) -> Vec<NodeEntry> {
    let path = nodes_path(home);
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(list) = serde_json::from_str::<Vec<NodeEntry>>(&raw) {
            return list;
        }
    }
    let list = seed_from_builtin();
    let _ = save(home, &list);
    list
}

pub fn save(home: &Path, list: &[NodeEntry]) -> std::io::Result<()> {
    if let Some(dir) = nodes_path(home).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let raw = serde_json::to_string_pretty(list).unwrap_or_default();
    std::fs::write(nodes_path(home), raw)
}

pub fn reset(home: &Path) -> Vec<NodeEntry> {
    let list = seed_from_builtin();
    let _ = save(home, &list);
    list
}

pub fn add(home: &Path, url: &str, name: &str, relay: Option<bool>) -> Result<Vec<NodeEntry>, String> {
    let mut list = load(home);
    // 没写端口的自动补默认：省得用户为「tcp://1.2.3.4」这种被卡住
    let url = normalize_url(url)?;
    if list.iter().any(|n| n.url == url) {
        return Err("这个地址已经在清单里".into());
    }
    let url = url.as_str();
    list.push(NodeEntry {
        url: url.to_string(),
        name: if name.is_empty() { url.to_string() } else { name.to_string() },
        source: "user".into(),
        // 自建节点默认按「可中转」处理，符合尽量选可中转的偏好
        relay: relay.or(Some(true)),
        enabled: true,
        note: "自建/手动添加".into(),
    });
    save(home, &list).map_err(|e| e.to_string())?;
    Ok(list)
}

/// 规整地址：补默认端口，去掉尾部斜杠。非法协议直接报错。
pub fn normalize_url(url: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err("地址格式应为 协议://主机:端口".into());
    };
    if !["tcp", "udp", "ws", "wss", "quic"].contains(&scheme) {
        return Err(format!("不支持的协议：{scheme}"));
    }
    if rest.is_empty() {
        return Err("主机不能为空".into());
    }
    let has_port = rest.rsplit_once(':').map(|(_, p)| p.parse::<u16>().is_ok()).unwrap_or(false);
    if has_port {
        return Ok(url.to_string());
    }
    let default_port = if scheme == "wss" || scheme == "ws" { 443 } else { 11010 };
    Ok(format!("{scheme}://{rest}:{default_port}"))
}

pub fn remove(home: &Path, key: &str) -> Vec<NodeEntry> {
    let mut list = load(home);
    list.retain(|n| n.url != key && n.name != key);
    let _ = save(home, &list);
    list
}

pub fn set_relay(home: &Path, key: &str, relay: Option<bool>) -> Vec<NodeEntry> {
    let mut list = load(home);
    for n in list.iter_mut() {
        if n.url == key || n.name == key {
            n.relay = relay;
            if n.source != "user" {
                n.source = format!("{}+manual", n.source);
            }
        }
    }
    let _ = save(home, &list);
    list
}

pub fn set_enabled(home: &Path, key: &str, on: bool) -> Vec<NodeEntry> {
    let mut list = load(home);
    for n in list.iter_mut() {
        if n.url == key || n.name == key {
            n.enabled = on;
        }
    }
    let _ = save(home, &list);
    list
}

/// 探测结果（只对 tcp:// 有意义，其它协议返回 None）
pub struct ProbeRow {
    pub url: String,
    pub rtt: Option<u128>,
    pub scheme_tcp: bool,
}

pub fn probe_all(home: &Path, timeout_ms: u64) -> Vec<ProbeRow> {
    load(home)
        .into_iter()
        .map(|n| {
            let scheme_tcp = n.url.starts_with("tcp://");
            let rtt = if scheme_tcp { easytier::probe(&n.url, timeout_ms) } else { None };
            ProbeRow { url: n.url, rtt, scheme_tcp }
        })
        .collect()
}

/// 组网用：只取启用的，可中转在前（未知按可中转处理），再按 RTT/文件顺序
pub fn ordered_peers(home: &Path) -> Vec<String> {
    let mut list = load(home);
    list.retain(|n| n.enabled);
    list.sort_by_key(|n| match n.relay {
        Some(true) => 0,
        None => 1,
        Some(false) => 2,
    });
    list.into_iter().map(|n| n.url).collect()
}

/// 校验：格式、重复、协议白名单
pub fn validate(home: &Path) -> Vec<String> {
    let list = load(home);
    let mut issues = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (i, n) in list.iter().enumerate() {
        let scheme = n.url.split("://").next().unwrap_or("");
        if !["tcp", "udp", "ws", "wss", "quic"].contains(&scheme) {
            issues.push(format!("第 {} 条协议不支持：{}", i + 1, n.url));
        }
        if n.url.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()).is_none() {
            issues.push(format!("第 {} 条缺少合法端口：{}", i + 1, n.url));
        }
        if !seen.insert(n.url.clone()) {
            issues.push(format!("第 {} 条重复：{}", i + 1, n.url));
        }
    }
    issues
}


// ============ 节点模板（图形化「节点市场」的后端） ============
// 这里不放任何编造的公共地址，只放「部署形态」：
// 用户填一个主机，模板负责拼出正确的协议串、默认端口和可中转标记。

#[derive(Debug, Clone, Serialize)]
pub struct Template {
    pub id: &'static str,
    pub title: &'static str,
    /// 一句话说明适用场景
    pub hint: &'static str,
    pub scheme: &'static str,
    pub default_port: u16,
    /// 这种形态是否适合当中转
    pub relay: bool,
    pub example: &'static str,
}

pub const TEMPLATES: &[Template] = &[
    Template {
        id: "vps",
        title: "自建 VPS 中转",
        hint: "有公网 IP 的云服务器，开 UDP/TCP 11010 就能给所有人当中转，最稳",
        scheme: "tcp",
        default_port: 11010,
        relay: true,
        example: "203.0.113.10",
    },
    Template {
        id: "vps-udp",
        title: "自建 VPS（UDP 优先）",
        hint: "同上，但走 UDP：穿透更好、延迟更低，需要服务器放行 11010/udp",
        scheme: "udp",
        default_port: 11010,
        relay: true,
        example: "203.0.113.10",
    },
    Template {
        id: "ddns",
        title: "家宽公网 / 动态域名",
        hint: "家里有公网 IP（哪怕是动态的）配 DDNS，也能当小型中转",
        scheme: "tcp",
        default_port: 11010,
        relay: true,
        example: "home.example.com",
    },
    Template {
        id: "wss",
        title: "反向代理 WebSocket",
        hint: "套 Nginx/Caddy 用 443，能过大部分企业网和只放行 HTTPS 的网络",
        scheme: "wss",
        default_port: 443,
        relay: true,
        example: "et.example.com",
    },
    Template {
        id: "lan",
        title: "局域网直连",
        hint: "同一个路由器/交换机下直接连，不当中转，最快也最安全",
        scheme: "tcp",
        default_port: 11010,
        relay: false,
        example: "192.168.1.20",
    },
    Template {
        id: "custom",
        title: "已有地址（手动粘贴）",
        hint: "别人给你的完整地址，原样填进去，协议和端口自己写全",
        scheme: "tcp",
        default_port: 11010,
        relay: true,
        example: "tcp://peer.example.com:11010",
    },
];

pub fn templates() -> &'static [Template] {
    TEMPLATES
}

/// 按模板生成地址并加入清单。host 允许带协议前缀或端口，会自动规整。
pub fn apply_template(home: &Path, template_id: &str, host: &str, port: Option<u16>, name: &str) -> Result<Vec<NodeEntry>, String> {
    let tpl = TEMPLATES
        .iter()
        .find(|t| t.id == template_id)
        .ok_or_else(|| format!("没有这个模板：{template_id}"))?;
    let host = host.trim();
    if host.is_empty() {
        return Err("主机不能为空".into());
    }
    let url = if host.contains("://") {
        // 用户直接贴了完整地址
        let mut u = host.to_string();
        if u.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()).is_none() {
            u = format!("{u}:{}", port.unwrap_or(tpl.default_port));
        }
        u
    } else {
        let p = port.unwrap_or(tpl.default_port);
        format!("{}://{}:{}", tpl.scheme, host, p)
    };
    let label = if name.trim().is_empty() {
        format!("{}-{}", tpl.id, host.split([':', '/']).next().unwrap_or(host))
    } else {
        name.trim().to_string()
    };
    add(home, &url, &label, Some(tpl.relay))
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    pub added: Vec<String>,
    pub skipped: Vec<String>,
    pub issues: Vec<String>,
}

/// 批量粘贴导入：一行一个，支持 `地址` 或 `名称 地址`，`#` 开头跳过。
/// 这是给「别人发我一串节点」的场景用的，不用一条条点添加。
pub fn import_lines(home: &Path, text: &str) -> ImportReport {
    let mut list = load(home);
    let mut report = ImportReport { added: vec![], skipped: vec![], issues: vec![] };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let (name, url) = match line.split_once(char::is_whitespace) {
            Some((a, b)) if b.contains("://") => (a.trim().to_string(), b.trim().to_string()),
            _ => (String::new(), line.to_string()),
        };
        if !url.contains("://") {
            // 允许只写 host:port，默认补 tcp
            if url.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()).is_none() {
                report.issues.push(format!("看不懂这一行：{line}"));
                continue;
            }
            let fixed = format!("tcp://{url}");
            report.issues.push(format!("已按 tcp 补齐：{url} → {fixed}"));
            if list.iter().any(|n| n.url == fixed) {
                report.skipped.push(fixed);
                continue;
            }
            list.push(NodeEntry {
                url: fixed.clone(),
                name: if name.is_empty() { fixed.clone() } else { name },
                source: "user".into(),
                relay: Some(true),
                enabled: true,
                note: "批量粘贴导入".into(),
            });
            report.added.push(fixed);
            continue;
        }
        let scheme = url.split("://").next().unwrap_or("");
        if !["tcp", "udp", "ws", "wss", "quic"].contains(&scheme) {
            report.issues.push(format!("协议不支持，跳过：{url}"));
            continue;
        }
        if list.iter().any(|n| n.url == url) {
            report.skipped.push(url);
            continue;
        }
        list.push(NodeEntry {
            url: url.clone(),
            name: if name.is_empty() { url.clone() } else { name },
            source: "user".into(),
            relay: Some(true),
            enabled: true,
            note: "批量粘贴导入".into(),
        });
        report.added.push(url);
    }
    let _ = save(home, &list);
    report
}

/// 一键清理：删掉「自动停用且从未成功」的死节点，保留其余
pub fn prune_dead(home: &Path) -> (usize, usize) {
    let health = crate::health::load(home);
    let dead: Vec<String> = health
        .iter()
        .filter(|h| h.auto_disabled && h.last_ok.is_none())
        .map(|h| h.url.clone())
        .collect();
    let before = load(home).len();
    let mut list = load(home);
    list.retain(|n| !dead.contains(&n.url) || n.source == "user");
    let _ = save(home, &list);
    (before - list.len(), list.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fxqe_nodes_{tag}_{}", crate::now()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn seeds_once_then_persists_edits() {
        let home = tmp("seed");
        let list = load(&home);
        assert_eq!(list.len(), crate::easytier::PUBLIC_NODES.len());
        assert!(nodes_path(&home).exists());

        set_relay(&home, "top-tcp", Some(false));
        let again = load(&home);
        let top = again.iter().find(|n| n.name == "top-tcp" || n.url.contains("public.easytier.top") && n.url.starts_with("tcp")).unwrap();
        assert_eq!(top.relay, Some(false), "手工改的标记要落盘");
        assert!(top.source.contains("manual"));
    }

    #[test]
    fn add_dedup_and_remove() {
        let home = tmp("add");
        load(&home);
        add(&home, "tcp://203.0.113.9:11010", "自建A", Some(true)).unwrap();
        assert!(add(&home, "tcp://203.0.113.9:11010", "重复", None).is_err());
        assert!(add(&home, "不是地址", "坏", None).is_err());
        let list = remove(&home, "自建A");
        assert!(!list.iter().any(|n| n.name == "自建A"));
    }

    #[test]
    fn relay_first_order_and_disable() {
        let home = tmp("order");
        load(&home);
        set_relay(&home, "top-tcp", None);
        set_enabled(&home, "cn-tcp", false);
        let peers = ordered_peers(&home);
        assert!(!peers.iter().any(|p| p == "tcp://public.easytier.cn:11010"), "被禁用的不应出现");
        assert_eq!(peers.len(), crate::easytier::PUBLIC_NODES.len() - 1);
    }

    #[test]
    fn validate_catches_bad_and_dup() {
        let home = tmp("valid");
        load(&home);
        let mut list = load(&home);
        list.push(NodeEntry { url: "ftp://x:1".into(), name: "bad".into(), source: "user".into(), relay: None, enabled: true, note: String::new() });
        list.push(list[0].clone());
        save(&home, &list).unwrap();
        let issues = validate(&home);
        assert!(issues.iter().any(|i| i.contains("协议不支持")));
        assert!(issues.iter().any(|i| i.contains("重复")));
    }

    #[test]
    fn template_builds_url_and_relay() {
        let home = tmp("tpl");
        load(&home);
        let list = apply_template(&home, "vps", "203.0.113.10", None, "公司 VPS").unwrap();
        let n = list.iter().find(|n| n.name == "公司 VPS").unwrap();
        assert_eq!(n.url, "tcp://203.0.113.10:11010");
        assert_eq!(n.relay, Some(true));

        let list = apply_template(&home, "wss", "et.example.com", None, "").unwrap();
        assert!(list.iter().any(|n| n.url == "wss://et.example.com:443"));
        assert_eq!(list.iter().find(|n| n.url == "wss://et.example.com:443").unwrap().relay, Some(true));

        let list = apply_template(&home, "lan", "192.168.1.20", None, "书房").unwrap();
        assert_eq!(list.iter().find(|n| n.name == "书房").unwrap().relay, Some(false));
    }

    #[test]
    fn import_lines_handles_mixed_text() {
        let home = tmp("imp");
        load(&home);
        let text = "\
# 别人发来的一串
公司中转 tcp://203.0.113.20:11010
udp://203.0.113.20:11010
198.51.100.30:11010
ftp://bad.example.com:21
tcp://203.0.113.20:11010
";
        let r = import_lines(&home, text);
        assert_eq!(r.added.len(), 3, "三行有效地址");
        assert_eq!(r.skipped.len(), 1, "重复的那条被跳过");
        assert_eq!(r.issues.len(), 2, "补协议的提示 + ftp 被拒");
        let list = load(&home);
        assert!(list.iter().any(|n| n.name == "公司中转"));
        assert!(list.iter().any(|n| n.url == "tcp://198.51.100.30:11010"));
    }

    #[test]
    fn prune_keeps_user_nodes() {
        let home = tmp("prune");
        nodes_seed(&home);
        add(&home, "tcp://198.51.100.99:11010", "我的", Some(true)).unwrap();
        let mut health = crate::health::load(&home);
        health.push(crate::health::Health {
            url: "tcp://198.51.100.99:11010".into(),
            auto_disabled: true,
            ..Default::default()
        });
        health.push(crate::health::Health {
            url: "tcp://public.easytier.cn:11010".into(),
            auto_disabled: true,
            ..Default::default()
        });
        crate::health::save(&home, &health);
        let (removed, _) = prune_dead(&home);
        assert!(removed >= 1);
        let list = load(&home);
        assert!(list.iter().any(|n| n.name == "我的"), "用户自己加的不能自动删");
    }

    fn nodes_seed(home: &Path) {
        load(home);
    }
}
