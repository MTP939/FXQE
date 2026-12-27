//! 朋友圈（微信式「朋友圈」动态）：本地存储 + 好友自动同步的数据结构。
//!
//! 设计取舍：动态里的图片直接用 data URL（压缩后 jpeg base64）内联在条目里，
//! 这样好友同步时一次就把文字和图片都带过去，收下即可显示，
//! 不需要再走文件分片、也不需要额外的图片拉取通道。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 单条动态
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Moment {
    /// 全局唯一 id（同一 id 在好友之间同步后不会重复）
    pub id: String,
    /// 作者 peer_id（自己发的就是自己的 peer_id）
    #[serde(default)]
    pub author: String,
    /// 作者昵称（展示用，随条目一起传）
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub ts: i64,
    #[serde(default)]
    pub text: String,
    /// 图片：`data:image/jpeg;base64,...`，最多 9 张
    #[serde(default)]
    pub media: Vec<String>,
    /// 点赞的 peer_id 列表
    #[serde(default)]
    pub likes: Vec<String>,
    /// 软删除：自己删掉的动态同步给好友后一起隐藏
    #[serde(default)]
    pub deleted: bool,
}

const MAX_MEDIA: usize = 9;
const MAX_TEXT: usize = 4000;
/// 单条动态最多带多少图片数据（base64 长度），防止把 moments.json 撑爆
const MAX_MEDIA_TOTAL: usize = 12 * 1024 * 1024;

fn path(home: &Path) -> PathBuf {
    home.join("moments.json")
}

pub fn load(home: &Path) -> Vec<Moment> {
    let txt = std::fs::read_to_string(path(home)).unwrap_or_default();
    serde_json::from_str::<Vec<Moment>>(&txt).unwrap_or_default()
}

pub fn save(home: &Path, list: &[Moment]) -> Result<(), String> {
    let _ = std::fs::create_dir_all(home);
    let txt = serde_json::to_string(list).map_err(|e| e.to_string())?;
    std::fs::write(path(home), txt).map_err(|e| format!("保存朋友圈失败：{e}"))
}

/// 生成一条动态（调用方负责填 author/author_name）
pub fn make(me: &str, my_name: &str, text: &str, media: Vec<String>) -> Result<Moment, String> {
    let text: String = text.trim().chars().take(MAX_TEXT).collect();
    let mut pics: Vec<String> = Vec::new();
    let mut total = 0usize;
    for m in media {
        let m = m.trim().to_string();
        if !m.starts_with("data:image/") {
            continue;
        }
        total += m.len();
        if pics.len() >= MAX_MEDIA || total > MAX_MEDIA_TOTAL {
            break;
        }
        pics.push(m);
    }
    if text.is_empty() && pics.is_empty() {
        return Err("写点文字或选一张图片再发".into());
    }
    Ok(Moment {
        id: crate::proto::new_uuid("mo"),
        author: me.to_string(),
        author_name: my_name.to_string(),
        ts: crate::now(),
        text,
        media: pics,
        likes: Vec::new(),
        deleted: false,
    })
}

/// 合并一批（可能来自好友的）动态，返回新增条数。
/// 已存在的条目：合并点赞、采纳软删除标记，图片/文字本地缺失时才补。
pub fn merge(home: &Path, items: Vec<Moment>) -> Result<usize, String> {
    let mut list = load(home);
    let mut added = 0usize;
    for it in items {
        if it.id.trim().is_empty() {
            continue;
        }
        match list.iter_mut().find(|x| x.id == it.id) {
            Some(old) => {
                for l in it.likes {
                    if !old.likes.contains(&l) {
                        old.likes.push(l);
                    }
                }
                if it.deleted {
                    old.deleted = true;
                }
                if old.text.is_empty() && !it.text.is_empty() {
                    old.text = it.text;
                }
                if old.media.is_empty() && !it.media.is_empty() {
                    old.media = it.media;
                }
                if old.author_name.is_empty() {
                    old.author_name = it.author_name;
                }
            }
            None => {
                list.push(it);
                added += 1;
            }
        }
    }
    list.sort_by_key(|m| m.ts);
    save(home, &list)?;
    Ok(added)
}

pub fn add(home: &Path, m: Moment) -> Result<Moment, String> {
    let mut list = load(home);
    list.push(m.clone());
    list.sort_by_key(|x| x.ts);
    save(home, &list)?;
    Ok(m)
}

/// 点赞/取消点赞，返回更新后的条目
pub fn toggle_like(home: &Path, id: &str, who: &str) -> Result<Moment, String> {
    let mut list = load(home);
    let Some(m) = list.iter_mut().find(|x| x.id == id) else {
        return Err("这条动态已经不在了".into());
    };
    if let Some(pos) = m.likes.iter().position(|x| x == who) {
        m.likes.remove(pos);
    } else {
        m.likes.push(who.to_string());
    }
    let out = m.clone();
    save(home, &list)?;
    Ok(out)
}

/// 删除：自己的动态做软删除（同步给好友后一起消失）
pub fn remove(home: &Path, id: &str, me: &str) -> Result<Moment, String> {
    let mut list = load(home);
    let Some(m) = list.iter_mut().find(|x| x.id == id) else {
        return Err("这条动态已经不在了".into());
    };
    if m.author != me {
        return Err("只能删除自己发的动态".into());
    }
    m.deleted = true;
    let out = m.clone();
    save(home, &list)?;
    Ok(out)
}

/// 时间线：未删除，按时间倒序
pub fn feed(home: &Path) -> Vec<Moment> {
    let mut list: Vec<Moment> = load(home).into_iter().filter(|m| !m.deleted).collect();
    list.sort_by(|a, b| b.ts.cmp(&a.ts));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("fxqe-mo-{}", crate::proto::new_uuid("t")));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn post_merge_like_delete() {
        let h = tmp();
        let m = make("peerA", "小A", "今天天气不错", vec![]).unwrap();
        let m = add(&h, m).unwrap();
        assert_eq!(feed(&h).len(), 1);

        // 重复合并同一条：不新增
        let added = merge(&h, vec![m.clone()]).unwrap();
        assert_eq!(added, 0);

        // 好友点赞合并进来
        let mut other = m.clone();
        other.likes = vec!["peerB".into()];
        merge(&h, vec![other]).unwrap();
        assert_eq!(feed(&h)[0].likes, vec!["peerB".to_string()]);

        // 自己点赞是 toggle
        let liked = toggle_like(&h, &m.id, "peerA").unwrap();
        assert_eq!(liked.likes.len(), 2);
        let unliked = toggle_like(&h, &m.id, "peerA").unwrap();
        assert_eq!(unliked.likes.len(), 1);

        // 删自己的动态
        remove(&h, &m.id, "peerA").unwrap();
        assert!(feed(&h).is_empty());
        // 已删除的不能被别处「复活」
        merge(&h, vec![m.clone()]).unwrap();
        assert!(feed(&h).is_empty());
    }

    #[test]
    fn cannot_delete_others() {
        let h = tmp();
        let m = make("peerA", "小A", "hi", vec![]).unwrap();
        let m = add(&h, m).unwrap();
        assert!(remove(&h, &m.id, "peerB").is_err());
    }

    #[test]
    fn empty_post_rejected_and_media_limited() {
        let h = tmp();
        assert!(make("a", "A", "   ", vec![]).is_err());
        let pics: Vec<String> = (0..20).map(|_| "data:image/jpeg;base64,AAAA".to_string()).collect();
        let m = make("a", "A", "", pics).unwrap();
        add(&h, m.clone()).unwrap();
        assert_eq!(m.media.len(), 9);
    }
}
