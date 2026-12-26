//! 本地日历 / 日程（对标飞书日历、Slack 日程提醒的轻量实现）
//! 存储：<home>/calendar.json，纯本地文件，不依赖外部服务。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Event {
    #[serde(default)] pub id: String,
    #[serde(default)] pub title: String,
    /// YYYY-MM-DD
    #[serde(default)] pub date: String,
    /// HH:MM（可空，表示全天）
    #[serde(default)] pub time: String,
    #[serde(default)] pub note: String,
    /// 可选的关联会话 ID（在聊天中提醒）
    #[serde(default)] pub conv: String,
    #[serde(default)] pub created_at: i64,
}

pub const MAX_EVENTS: usize = 300;

fn path(home: &Path) -> PathBuf { home.join("calendar.json") }

pub fn list(home: &Path) -> Vec<Event> {
    let raw = std::fs::read_to_string(path(home)).unwrap_or_default();
    let mut evs: Vec<Event> = serde_json::from_str(&raw).unwrap_or_default();
    evs.sort_by(|a, b| (a.date.as_str(), a.time.as_str()).cmp(&(b.date.as_str(), b.time.as_str())));
    evs
}

fn days_in_month(y: u32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 },
        _ => 0,
    }
}

fn clean_date(s: &str) -> String {
    let s = s.trim();
    let shape_ok = s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-'
        && s.chars().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() });
    if !shape_ok { return String::new(); }
    let y: u32 = s[0..4].parse().unwrap_or(0);
    let m: u32 = s[5..7].parse().unwrap_or(0);
    let d: u32 = s[8..10].parse().unwrap_or(0);
    if y < 1970 || y > 9999 || m < 1 || m > 12 || d < 1 || d > days_in_month(y, m) { return String::new(); }
    s.to_string()
}

fn clean_time(s: &str) -> String {
    let s = s.trim();
    let ok = (s.len() == 4 || s.len() == 5) && s.contains(':')
        && s.chars().all(|c| c.is_ascii_digit() || c == ':');
    if !ok { return String::new(); }
    let mut it = s.split(':');
    let h: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(99);
    let m: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(99);
    if h > 23 || m > 59 { String::new() } else { format!("{:02}:{:02}", h, m) }
}

fn validate(mut ev: Event) -> Result<Event, String> {
    ev.title = ev.title.trim().chars().take(80).collect();
    if ev.title.is_empty() { return Err("日程标题不能为空".into()); }
    ev.date = clean_date(&ev.date);
    if ev.date.is_empty() { return Err("日期无效（应为 YYYY-MM-DD 的真实日期）".into()); }
    let raw_time = ev.time.trim().to_string();
    ev.time = clean_time(&raw_time);
    if !raw_time.is_empty() && ev.time.is_empty() { return Err("时间格式应为 HH:MM（00:00–23:59）".into()); }
    ev.note = ev.note.trim().chars().take(500).collect();
    ev.conv = ev.conv.trim().chars().take(64).collect();
    Ok(ev)
}

fn save_all(home: &Path, evs: &[Event]) -> Result<(), String> {
    std::fs::create_dir_all(home).map_err(|e| e.to_string())?;
    std::fs::write(path(home), serde_json::to_string_pretty(evs).map_err(|e| e.to_string())?).map_err(|e| format!("保存日程失败：{e}"))
}

pub fn add(home: &Path, ev: Event) -> Result<Event, String> {
    let mut ev = validate(ev)?;
    let mut evs = list(home);
    if evs.len() >= MAX_EVENTS { return Err(format!("日程最多 {MAX_EVENTS} 条，请先删除旧日程")); }
    ev.id = format!("ev-{:08x}{:04x}", rand::random::<u32>(), rand::random::<u16>());
    ev.created_at = crate::now();
    evs.push(ev.clone());
    save_all(home, &evs)?;
    Ok(ev)
}

pub fn update(home: &Path, id: &str, ev: Event) -> Result<Event, String> {
    let id = id.trim();
    if id.is_empty() { return Err("缺少日程 ID".into()); }
    let mut ev = validate(ev)?;
    let mut evs = list(home);
    let Some(pos) = evs.iter().position(|e| e.id == id) else { return Err("日程不存在".into()); };
    ev.id = id.to_string();
    ev.created_at = evs[pos].created_at;
    if ev.conv.is_empty() { ev.conv = evs[pos].conv.clone(); }
    evs[pos] = ev.clone();
    save_all(home, &evs)?;
    Ok(ev)
}

pub fn remove(home: &Path, id: &str) -> Result<(), String> {
    let mut evs = list(home);
    let before = evs.len();
    evs.retain(|e| e.id != id);
    if evs.len() == before { return Err("日程不存在".into()); }
    save_all(home, &evs)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_crud_and_validation() {
        let home = std::env::temp_dir().join(format!("fxqe-cal-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let ev = add(&home, Event { title: " 周会 ".into(), date: "2026-12-22".into(), time: "9:05".into(), note: "n".into(), ..Default::default() }).unwrap();
        assert_eq!(ev.title, "周会"); assert_eq!(ev.time, "09:05"); assert!(!ev.id.is_empty());
        assert_eq!(list(&home).len(), 1);
        assert!(add(&home, Event { title: "x".into(), date: "2026/12/22".into(), ..Default::default() }).is_err());
        assert!(add(&home, Event { title: "".into(), date: "2026-12-22".into(), ..Default::default() }).is_err());
        // 不存在的日期 / 越界时间必须拒绝
        assert!(add(&home, Event { title: "x".into(), date: "2026-02-30".into(), ..Default::default() }).is_err());
        assert!(add(&home, Event { title: "x".into(), date: "2026-13-01".into(), ..Default::default() }).is_err());
        assert!(add(&home, Event { title: "x".into(), date: "2026-12-22".into(), time: "25:00".into(), ..Default::default() }).is_err());
        assert!(add(&home, Event { title: "闰日".into(), date: "2028-02-29".into(), ..Default::default() }).is_ok());
        // 更新
        let upd = update(&home, &ev.id, Event { title: " 周会改 ".into(), date: "2026-12-23".into(), time: "10:30".into(), note: "新备注".into(), ..Default::default() }).unwrap();
        assert_eq!(upd.id, ev.id); assert_eq!(upd.title, "周会改"); assert_eq!(upd.time, "10:30");
        assert_eq!(list(&home).iter().find(|e| e.id == ev.id).unwrap().date, "2026-12-23");
        assert!(update(&home, "nope", Event { title: "x".into(), date: "2026-12-22".into(), ..Default::default() }).is_err());
        remove(&home, &ev.id).unwrap();
        assert_eq!(list(&home).len(), 1);
        assert!(remove(&home, &ev.id).is_err());
    }
}
