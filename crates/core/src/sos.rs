//! SOS 位置播报：校验坐标、生成可读播报文本、落盘记录。
//! 发送链路由 ui_server 负责通过现有加密消息/群中继发出。

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SosEvent {
    pub id: String,
    pub lat: f64,
    pub lon: f64,
    #[serde(default)]
    pub accuracy: Option<f64>,
    #[serde(default)]
    pub note: String,
    pub ts: i64,
    #[serde(default)]
    pub name: String,
}

pub fn valid_coords(lat: f64, lon: f64) -> Result<(), String> {
    if !lat.is_finite() || !lon.is_finite() { return Err("经纬度必须是有效数字".into()); }
    if !(-90.0..=90.0).contains(&lat) { return Err("纬度必须在 -90 到 90 之间".into()); }
    if !(-180.0..=180.0).contains(&lon) { return Err("经度必须在 -180 到 180 之间".into()); }
    if lat == 0.0 && lon == 0.0 { return Err("坐标 (0,0) 通常是无效定位，请手动填写或重新获取".into()); }
    Ok(())
}

pub fn amap_url(lat: f64, lon: f64) -> String {
    format!("https://uri.amap.com/marker?position={lon:.6},{lat:.6}&name=SOS%20FXQE&coordinate=wgs84&callnative=1")
}

/// 把一条 SOS 事件格式化成聊天消息文本（首行固定前缀，界面据此渲染红色 SOS 卡片）
pub fn format_text(ev: &SosEvent) -> String {
    let who = if ev.name.trim().is_empty() { "好友" } else { ev.name.trim() };
    let mut s = format!(
        "🆘 SOS 紧急求助 · 位置播报\n{who} 请求帮助\n纬度：{:.6}\n经度：{:.6}\n",
        ev.lat, ev.lon
    );
    if let Some(a) = ev.accuracy.filter(|a| a.is_finite() && *a >= 0.0) {
        s.push_str(&format!("定位精度：约 ±{:.0} 米\n", a));
    }
    if !ev.note.trim().is_empty() { s.push_str(&format!("备注：{}\n", ev.note.trim())); }
    s.push_str(&format!("地图：{}\n时间：{}", amap_url(ev.lat, ev.lon), crate::time_stamp_of(ev.ts)));
    s
}

pub fn new_event(name: &str, lat: f64, lon: f64, accuracy: Option<f64>, note: &str) -> Result<SosEvent, String> {
    valid_coords(lat, lon)?;
    Ok(SosEvent {
        id: format!("sos-{}", &crate::proto::new_uuid("x")[2..]),
        lat, lon,
        accuracy: accuracy.filter(|a| a.is_finite() && *a >= 0.0),
        note: note.trim().chars().take(200).collect(),
        ts: crate::now(),
        name: name.chars().take(40).collect(),
    })
}

fn dir(home: &Path) -> std::path::PathBuf { home.join("sos") }

pub fn save(home: &Path, ev: &SosEvent) -> Result<(), String> {
    let d = dir(home);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let raw = serde_json::to_string_pretty(ev).map_err(|e| e.to_string())?;
    std::fs::write(d.join(format!("{}.json", ev.id)), raw).map_err(|e| e.to_string())
}

pub fn list(home: &Path, limit: usize) -> Vec<SosEvent> {
    let d = dir(home);
    let Ok(rd) = std::fs::read_dir(&d) else { return vec![] };
    let mut out: Vec<SosEvent> = rd.flatten().filter_map(|e| {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") { return None; }
        let raw = std::fs::read_to_string(&p).ok()?;
        serde_json::from_str::<SosEvent>(&raw).ok()
    }).collect();
    out.sort_by(|a, b| b.ts.cmp(&a.ts));
    out.truncate(limit.max(1));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_and_formats_sos() {
        assert!(valid_coords(34.333, 108.709).is_ok());
        assert!(valid_coords(0.0, 0.0).is_err());
        assert!(valid_coords(91.0, 10.0).is_err());
        assert!(valid_coords(10.0, -181.0).is_err());
        let ev = new_event("小明", 34.3333, 108.7090, Some(12.0), "需要帮助").unwrap();
        let text = format_text(&ev);
        assert!(text.starts_with("🆘 SOS 紧急求助"));
        assert!(text.contains("小明"));
        assert!(text.contains("34.333300"));
        assert!(text.contains("108.709000"));
        assert!(text.contains("https://uri.amap.com/marker?position=108.709000,34.333300"));
        assert!(text.contains("±12 米"));
        assert!(text.contains("需要帮助"));
    }
}
