//! FXQE 核心库：协议、加密、存储、EasyTier 链路与同步全部在这里，四端共用。

pub mod call;
pub mod calendar;
pub mod matrix;
pub mod clipboard;
pub mod crypto;
pub mod discovery;
pub mod doubleratchet;
pub mod easytier;
pub mod features;
pub mod file;
pub mod folder;
pub mod group;
pub mod group_rules;
pub mod gamelan;
pub mod health;
pub mod hosted;
pub mod identity;
pub mod link;
pub mod lan;
pub mod nodes;
pub mod pow;
pub mod profile;
pub mod proxy;
pub mod proto;
pub mod punch;
pub mod ratchet;
pub mod qr;
pub mod rd;
pub mod rdengine;
pub mod relay;
pub mod simplex;
pub mod remote;
pub mod sos;
pub mod miniapp;
pub mod moments;
pub mod mount;
pub mod state;
pub mod store;
pub mod sync;
pub mod ui_server;

/// 二维码协议前缀：fxqe://（不再兼容其他前缀）
pub fn norm_qr(s: &str) -> String {
    s.trim().to_string()
}

/// 内嵌的完整使用说明（HTML，随二进制分发，不依赖外部文件）
pub const HELP_HTML: &str = include_str!("../../../docs/使用说明.html");

/// 2026-12-15 15:04 形式的时间戳，写日志/备注用
pub fn time_stamp() -> String {
    time_stamp_of(now())
}

/// 把秒级时间戳格式化成 2026-12-15 15:04
pub fn time_stamp_of(secs: i64) -> String {
    let (y, m, d, hh, mm) = civil(secs);
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}")
}

/// 简洁的公历换算（不引 chrono，够用即可）
fn civil(secs: i64) -> (i32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (hh, mm) = ((rem / 3600) as u32, ((rem % 3600) / 60) as u32);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m, d, hh, mm)
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 运行目录约定：<home>/identity.keystore.json、<home>/fxqe.db、<home>/easytier.toml
pub fn default_home() -> std::path::PathBuf {
    if let Ok(h) = std::env::var("FXQE_HOME") {
        if !h.is_empty() {
            return std::path::PathBuf::from(h);
        }
    }
    // 便携模式优先：exe 同级有 data/ 或 portable.flag，就全部数据放 exe 旁边
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("portable.flag").exists() || dir.join("data").exists() {
                return dir.join("data");
            }
        }
    }
    // Windows 上 HOME 通常不存在，退回 USERPROFILE，避免把数据写到当前工作目录
    for key in ["HOME", "USERPROFILE"] {
        if let Ok(h) = std::env::var(key) {
            if !h.is_empty() {
                return std::path::PathBuf::from(&h).join(".fxqe");
            }
        }
    }
    std::path::PathBuf::from("fxqe-data")
}
