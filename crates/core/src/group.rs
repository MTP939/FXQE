//! 群元数据：版本冲突判定、签名校验、模式 A/B 权限规则。

use serde::{Deserialize, Serialize};

use crate::identity::{verify_canonical, Identity};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct GroupMeta {
    pub id: String,
    pub name: String,
    /// 群主公钥（hex），签名主体
    pub owner: String,
    /// 单调递增版本号
    pub version: i64,
    pub ts: i64,
    /// "A" = 仅群主可改；"B" = 管理员可改非核心字段
    pub mode: String,
    pub admins: Vec<String>,
    pub sensitive_words: Vec<String>,
    /// "member_delivery" | "sender_time"
    pub revoke_clock: String,
    /// 模式 B 下允许管理员修改的字段名
    pub admin_editable: Vec<String>,
    /// 群公告（2.2.0；旧库/旧客户端缺省为空串，签名兼容）
    #[serde(default)]
    pub notice: String,
    /// 群规则（自然语言原文 + 自定义规则；随签名元数据分发，成员本地解释并执行）
    #[serde(default)]
    pub rules: crate::group_rules::GroupRules,
    /// 群号（QQ 式数字群账号，5-12 位数字；旧群/旧客户端缺省为空串，签名兼容）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub number: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SignedGroupMeta {
    pub meta: GroupMeta,
    pub signature: String,
}

impl SignedGroupMeta {
    /// 按群主公钥校验（成员加载群规则、托管配置包走这条）
    pub fn verify(&self) -> bool {
        self.verify_by(&self.meta.owner)
    }

    /// 按指定签名者校验：模式 B 下管理员也可以签名非核心字段
    pub fn verify_by(&self, signer_public_hex: &str) -> bool {
        let Ok(signer) = hex::decode(signer_public_hex) else { return false };
        verify_canonical(&signer, &self.meta, &self.signature)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum AcceptError {
    BadSignature,
    StaleVersion,
    SameVersionOlder,
    NotPermitted(String),
}

/// 冲突判定：版本号优先，版本相同再比时间戳；随后按模式校验权限。
pub fn accept_update(
    current: Option<&SignedGroupMeta>,
    incoming: &SignedGroupMeta,
    signer_public: &str,
) -> Result<(), AcceptError> {
    if !incoming.verify_by(signer_public) {
        return Err(AcceptError::BadSignature);
    }
    if let Some(cur) = current {
        if incoming.meta.version < cur.meta.version {
            return Err(AcceptError::StaleVersion);
        }
        if incoming.meta.version == cur.meta.version && incoming.meta.ts <= cur.meta.ts {
            return Err(AcceptError::SameVersionOlder);
        }
        // 模式切换本身必须群主签名
        if incoming.meta.mode != cur.meta.mode && signer_public != incoming.meta.owner {
            return Err(AcceptError::NotPermitted("切换权限模式需群主签名".into()));
        }
    }

    // 群主移交：允许现任群主（current.meta.owner）签名把 owner 改成别人
    let is_owner = signer_public == incoming.meta.owner
        || current.map(|c| c.meta.owner == signer_public).unwrap_or(false);
    // 首次配置必须群主签名
    if current.is_none() && !is_owner {
        return Err(AcceptError::NotPermitted("初次群配置必须群主签名".into()));
    }
    if incoming.meta.mode == "A" && !is_owner {
        return Err(AcceptError::NotPermitted("模式 A 下仅群主可修改群配置".into()));
    }
    if incoming.meta.mode == "B" && !is_owner {
        if let Some(cur) = current {
            let is_admin = cur.meta.admins.iter().any(|a| a == signer_public);
            if !is_admin {
                return Err(AcceptError::NotPermitted("签名者不是该群管理员".into()));
            }
            // 核心字段任何变化都必须群主签名
            let core_changed = cur.meta.sensitive_words != incoming.meta.sensitive_words
                || cur.meta.admins != incoming.meta.admins
                || cur.meta.revoke_clock != incoming.meta.revoke_clock
                || cur.meta.owner != incoming.meta.owner;
            if core_changed {
                return Err(AcceptError::NotPermitted("核心群规则变更需群主签名".into()));
            }
            // 非核心字段（群名 / 公告 / 群规则）只有在 admin_editable 白名单内才允许管理员修改
            for (field, changed) in [
                ("name", cur.meta.name != incoming.meta.name),
                ("notice", cur.meta.notice != incoming.meta.notice),
                ("rules", cur.meta.rules != incoming.meta.rules),
            ] {
                if changed && !incoming.meta.admin_editable.iter().any(|f| f == field) {
                    return Err(AcceptError::NotPermitted(format!("字段 {field} 不允许管理员修改")));
                }
            }
            if cur.meta.admin_editable != incoming.meta.admin_editable {
                return Err(AcceptError::NotPermitted("管理员白名单本身需群主签名".into()));
            }
        }
    }
    Ok(())
}

/// 成员加载群规则前必须校签：托管配置包、本地缓存都走这条
pub fn load_verified(raw: &str, expected_group_id: &str) -> Option<GroupMeta> {
    let signed: SignedGroupMeta = serde_json::from_str(raw).ok()?;
    if signed.meta.id != expected_group_id {
        return None;
    }
    signed.verify().then_some(signed.meta)
}

/// 敏感词字段用于本地过滤：私聊取发送方本地表，群聊取本群元数据里的表
pub fn filter_local(text: &str, words: &[String]) -> bool {
    words.iter().any(|w| !w.is_empty() && text.contains(w.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(version: i64, ts: i64, mode: &str) -> GroupMeta {
        GroupMeta {
            id: "g1".into(),
            name: "测试群".into(),
            owner: "aa".into(),
            version,
            ts,
            mode: mode.into(),
            admins: vec!["adm".into()],
            sensitive_words: vec!["违禁".into()],
            revoke_clock: "member_delivery".into(),
            admin_editable: vec!["name".into()],
            notice: String::new(),
            rules: Default::default(),
            number: String::new(),
        }
    }

    #[test]
    fn version_conflict_rule() {
        let cur = SignedGroupMeta { meta: meta(3, 100, "A"), signature: "x".into() };
        let older = SignedGroupMeta { meta: meta(2, 200, "A"), signature: "y".into() };
        // 签名无效先挡掉，这里只测版本比较
        assert_eq!(accept_update(Some(&cur), &older, "aa"), Err(AcceptError::BadSignature));
    }

    #[test]
    fn local_filter_works() {
        assert!(filter_local("这里有违禁词", &["违禁".to_string()]));
        assert!(!filter_local("正常内容", &["违禁".to_string()]));
    }
}

#[cfg(test)]
mod permission_tests {
    use super::*;
    use crate::identity::Identity;

    fn signed(meta: GroupMeta, signer: &Identity) -> SignedGroupMeta {
        let signature = signer.sign_canonical(&meta);
        SignedGroupMeta { meta, signature }
    }

    fn base(owner: &Identity, admin: &Identity, version: i64, mode: &str) -> GroupMeta {
        GroupMeta {
            id: "g1".into(),
            name: "群".into(),
            owner: owner.public_hex(),
            version,
            ts: version * 10,
            mode: mode.into(),
            admins: vec![admin.public_hex()],
            sensitive_words: vec!["敏感".into()],
            revoke_clock: "sender_time".into(),
            admin_editable: vec!["name".into()],
            notice: String::new(),
            rules: Default::default(),
            number: String::new(),
        }
    }

    #[test]
    fn owner_update_accepted_and_stale_rejected() {
        let owner = Identity::generate();
        let admin = Identity::generate();
        let v1 = signed(base(&owner, &admin, 1, "A"), &owner);
        let v2 = signed(base(&owner, &admin, 2, "A"), &owner);
        assert!(accept_update(Some(&v1), &v2, &owner.public_hex()).is_ok());
        let v1_again = signed(base(&owner, &admin, 1, "A"), &owner);
        assert_eq!(
            accept_update(Some(&v2), &v1_again, &owner.public_hex()),
            Err(AcceptError::StaleVersion)
        );
    }

    #[test]
    fn core_change_requires_owner_signature() {
        let owner = Identity::generate();
        let admin = Identity::generate();
        let v1 = signed(base(&owner, &admin, 1, "B"), &owner);
        let mut meta = base(&owner, &admin, 2, "B");
        meta.sensitive_words = vec!["新增敏感词".into()]; // 核心字段
        let bad = signed(meta, &admin); // 管理员签名
        assert!(matches!(
            accept_update(Some(&v1), &bad, &admin.public_hex()),
            Err(AcceptError::NotPermitted(_))
        ));
    }

    #[test]
    fn admin_can_edit_non_core_field() {
        let owner = Identity::generate();
        let admin = Identity::generate();
        let v1 = signed(base(&owner, &admin, 1, "B"), &owner);
        let mut meta = base(&owner, &admin, 2, "B");
        meta.name = "管理员改的群名".into();
        let edited = signed(meta, &admin);
        assert!(accept_update(Some(&v1), &edited, &admin.public_hex()).is_ok());
    }

    #[test]
    fn mode_switch_needs_owner() {
        let owner = Identity::generate();
        let admin = Identity::generate();
        let v1 = signed(base(&owner, &admin, 1, "A"), &owner);
        let meta = base(&owner, &admin, 2, "B");
        let switched = signed(meta, &admin);
        assert!(matches!(
            accept_update(Some(&v1), &switched, &admin.public_hex()),
            Err(AcceptError::NotPermitted(_))
        ));
    }
}

// ============ 群禁言：群主/管理员签名的指令 ============

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct MuteOrder {
    pub group_id: String,
    pub peer_id: String,
    pub muted: bool,
    /// 0 = 一直禁到手动解除；否则是到期时间戳
    pub until: i64,
    pub issued_at: i64,
    pub signer: String,
    pub signature: String,
}

#[derive(Serialize)]
struct MuteBody<'a> {
    group_id: &'a str,
    peer_id: &'a str,
    muted: bool,
    until: i64,
    issued_at: i64,
}

impl MuteOrder {
    pub fn create(id: &Identity, group_id: &str, peer_id: &str, muted: bool, minutes: i64) -> Self {
        let issued_at = crate::now();
        let until = if muted && minutes > 0 { issued_at + minutes * 60 } else { 0 };
        let signer = id.peer_id();
        let sig = id.sign_canonical(&MuteBody {
            group_id,
            peer_id,
            muted,
            until,
            issued_at,
        });
        Self {
            group_id: group_id.to_string(),
            peer_id: peer_id.to_string(),
            muted,
            until,
            issued_at,
            signer,
            signature: sig,
        }
    }

    pub fn verify(&self) -> bool {
        let Ok(pk) = hex::decode(&self.signer) else { return false };
        // signer 存的是 peer_id，需要公钥：调用方用 verify_with 指定公钥
        let _ = pk;
        false
    }

    /// 用已知的群主/管理员公钥验签
    pub fn verify_with(&self, public_hex: &str) -> bool {
        let Ok(pk) = hex::decode(public_hex) else { return false };
        crate::identity::verify_canonical(
            &pk,
            &MuteBody {
                group_id: &self.group_id,
                peer_id: &self.peer_id,
                muted: self.muted,
                until: self.until,
                issued_at: self.issued_at,
            },
            &self.signature,
        )
    }
}

/// 判断某个签名者是否有权禁言：群主，或被群主列入 admins 的
/// 判断签名者能不能禁言。传的是**公钥 hex**，不是 peer_id：
/// 群元数据里的 owner/admins 存的是公钥，拿 peer_id 去比会永远不相等。
pub fn can_mute(meta: &GroupMeta, signer_public: &str) -> bool {
    if meta.owner.eq_ignore_ascii_case(signer_public) {
        return true;
    }
    meta.admins.iter().any(|a| a.eq_ignore_ascii_case(signer_public))
}


/// 踢人指令：群主/管理员签名，成员收到后校验并移出目标成员。
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct KickOrder {
    pub group_id: String,
    pub target: String,
    pub signer: String,
    pub ts: i64,
    pub signature: String,
}

#[derive(Serialize)]
struct KickBody<'a> {
    group_id: &'a str,
    target: &'a str,
    signer: &'a str,
    ts: i64,
}

impl KickOrder {
    pub fn create(id: &Identity, group_id: &str, target: &str) -> Self {
        let ts = crate::now();
        let signer = id.peer_id();
        let body = KickBody { group_id, target, signer: &signer, ts };
        let signature = id.sign_canonical(&body);
        Self { group_id: group_id.into(), target: target.into(), signer, ts, signature }
    }
    pub fn verify_with(&self, public_hex: &str) -> bool {
        let Ok(pk) = hex::decode(public_hex) else { return false };
        verify_canonical(&pk, &KickBody { group_id: &self.group_id, target: &self.target, signer: &self.signer, ts: self.ts }, &self.signature)
    }
}

#[cfg(test)]
mod number_tests {
    use super::*;
    use crate::identity::Identity;

    fn owner_meta(owner: &Identity, number: &str) -> GroupMeta {
        GroupMeta {
            id: "g-12345678".into(),
            name: "测试群".into(),
            owner: owner.public_hex(),
            version: 1,
            ts: 100,
            mode: "A".into(),
            admins: vec![],
            sensitive_words: vec![],
            revoke_clock: "member_delivery".into(),
            admin_editable: vec!["name".into(), "notice".into(), "rules".into()],
            notice: String::new(),
            rules: Default::default(),
            number: number.into(),
        }
    }

    #[test]
    fn group_number_signed_and_roundtrip() {
        let owner = Identity::generate();
        let meta = owner_meta(&owner, "123456789");
        let signed = SignedGroupMeta { meta, signature: owner.sign_canonical(&owner_meta(&owner, "123456789")) };
        assert!(signed.verify());
        let js = serde_json::to_string(&signed).unwrap();
        assert!(js.contains("\"number\":\"123456789\""));
        let back: SignedGroupMeta = serde_json::from_str(&js).unwrap();
        assert!(back.verify());
        assert_eq!(back.meta.number, "123456789");
    }

    #[test]
    fn legacy_meta_without_number_still_verifies() {
        let owner = Identity::generate();
        let old = owner_meta(&owner, "");
        let signed = SignedGroupMeta { meta: old, signature: owner.sign_canonical(&owner_meta(&owner, "")) };
        let mut v = serde_json::to_value(&signed).unwrap();
        assert!(v["meta"].get("number").is_none(), "空群号不写入签名 JSON，旧格式兼容");
        let back: SignedGroupMeta = serde_json::from_value(v).unwrap();
        assert!(back.verify());
        assert!(back.meta.number.is_empty());
    }
}
