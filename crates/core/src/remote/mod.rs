//! 远程协助：邀请凭证、三档权限、会话状态机、信令通道。
//!
//! 已确认规则：
//! - 三档权限：仅观看 / 可控制 / 一次性临时授权
//! - 被控端可随时断开
//! - 邀请凭证必须签名，可设有效期；一次性授权用一次即失效
//! - 信令走已加密的消息通道，媒体流由 WebRTC 承载（本模块只管信令与权限）


//! 远控模块：权限策略 `remote` 本体 + 内置 RustDesk 抓屏/输入/协议 `rd` + 外部内核切换 `rdengine`。
pub mod rd;
pub mod rdengine;

use serde::{Deserialize, Serialize};

use crate::identity::{verify_canonical, Identity};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// 仅观看：只能收画面，不能发任何输入
    ViewOnly,
    /// 可控制：在会话存活期内可持续输入
    Control,
    /// 一次性临时授权：只允许一次控制动作，用完即降级为仅观看
    TempControl,
}

impl Permission {
    pub fn as_str(&self) -> &'static str {
        match self {
            Permission::ViewOnly => "view_only",
            Permission::Control => "control",
            Permission::TempControl => "temp_control",
        }
    }

    /// 允许的动作集
    pub fn allows_input(&self) -> bool {
        matches!(self, Permission::Control | Permission::TempControl)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Invite {
    pub invite_id: String,
    pub host_peer: String,
    pub host_public: String,
    pub permission: Permission,
    pub issued_at: i64,
    pub expires_at: i64,
    pub one_time: bool,
    pub signature: String,
}

#[derive(Serialize)]
struct InviteBody<'a> {
    invite_id: &'a str,
    host_peer: &'a str,
    permission: Permission,
    issued_at: i64,
    expires_at: i64,
    one_time: bool,
}

impl Invite {
    pub fn create(id: &Identity, permission: Permission, ttl_secs: i64) -> Self {
        let issued_at = crate::now();
        let invite_id = crate::proto::new_uuid("inv");
        let host_peer = id.peer_id();
        let one_time = matches!(permission, Permission::TempControl);
        let body = InviteBody {
            invite_id: &invite_id,
            host_peer: &host_peer,
            permission,
            issued_at,
            expires_at: issued_at + ttl_secs.max(60),
            one_time,
        };
        let signature = id.sign_canonical(&body);
        let expires_at = body.expires_at;
        Self {
            invite_id,
            host_peer,
            host_public: id.public_hex(),
            permission,
            issued_at,
            expires_at,
            one_time,
            signature,
        }
    }

    pub fn verify(&self) -> bool {
        let Ok(pk) = hex::decode(&self.host_public) else { return false };
        verify_canonical(
            &pk,
            &InviteBody {
                invite_id: &self.invite_id,
                host_peer: &self.host_peer,
                permission: self.permission,
                issued_at: self.issued_at,
                expires_at: self.expires_at,
                one_time: self.one_time,
            },
            &self.signature,
        )
    }

    pub fn expired(&self) -> bool {
        crate::now() > self.expires_at
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Invited,
    Accepted,
    Active,
    Ended,
    Denied,
    Expired,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RemoteSession {
    pub session_id: String,
    pub invite_id: String,
    pub host_peer: String,
    pub guest_peer: String,
    pub permission: Permission,
    pub state: SessionState,
    pub started_at: i64,
    pub expires_at: i64,
    /// 一次性授权是否已消耗
    pub consumed: bool,
    /// 已使用输入动作次数（一次性授权上限 1）
    pub input_actions: u32,
}

impl RemoteSession {
    pub fn from_invite(invite: &Invite, guest_peer: &str) -> Self {
        Self {
            session_id: crate::proto::new_uuid("rs"),
            invite_id: invite.invite_id.clone(),
            host_peer: invite.host_peer.clone(),
            guest_peer: guest_peer.to_string(),
            permission: invite.permission,
            state: SessionState::Accepted,
            started_at: crate::now(),
            expires_at: invite.expires_at,
            consumed: false,
            input_actions: 0,
        }
    }

    /// 会话是否处于有效期内且已激活
    pub fn is_live(&self) -> bool {
        self.state == SessionState::Active && crate::now() <= self.expires_at
    }

    /// 只允许会话里登记的主控端（guest）访问画面/剪贴板/输入，防止其他已鉴权联系人冒用 session_id
    pub fn is_active_for_guest(&self, guest_peer: &str) -> bool {
        self.guest_peer == guest_peer && self.is_live()
    }

    pub fn can_input(&self) -> bool {
        if !self.is_live() {
            return false;
        }
        match self.permission {
            Permission::ViewOnly => false,
            Permission::Control => true,
            Permission::TempControl => !self.consumed,
        }
    }

    /// 记录一次输入动作；一次性授权用完自动封闭
    pub fn record_input(&mut self) -> bool {
        if !self.can_input() {
            return false;
        }
        self.input_actions += 1;
        if matches!(self.permission, Permission::TempControl) {
            self.consumed = true;
        }
        true
    }

    pub fn end(&mut self) {
        self.state = SessionState::Ended;
    }

    pub fn expire_if_needed(&mut self) {
        if self.state != SessionState::Ended && crate::now() > self.expires_at {
            self.state = SessionState::Expired;
        }
    }
}

/// 信令帧类型（媒体数据走 WebRTC，不在这里）
pub const SIG_OFFER: &str = "rtc_offer";
pub const SIG_ANSWER: &str = "rtc_answer";
pub const SIG_ICE: &str = "rtc_ice";
pub const SIG_BYE: &str = "rtc_bye";

pub fn signal_frame(kind: &str, session_id: &str, payload: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "t": kind,
        "p": {
            "session_id": session_id,
            "payload": payload
        },
        "ts": crate::now()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_verify_and_tamper() {
        let host = Identity::generate();
        let inv = Invite::create(&host, Permission::Control, 600);
        assert!(inv.verify());
        let mut bad = inv.clone();
        bad.permission = Permission::Control; // 同值不改签名
        assert!(bad.verify());
        bad.permission = Permission::ViewOnly; // 降级也要能被发现
        assert!(!bad.verify(), "权限被改必须验签失败");
        bad.expires_at += 3600;
        assert!(!bad.verify(), "有效期被改必须验签失败");
    }

    #[test]
    fn temp_control_only_once() {
        let host = Identity::generate();
        let inv = Invite::create(&host, Permission::TempControl, 600);
        let mut s = RemoteSession::from_invite(&inv, "guest");
        s.state = SessionState::Active;
        assert!(s.record_input());
        assert!(!s.can_input(), "一次性授权用完必须封闭");
        assert!(!s.record_input());
    }

    #[test]
    fn view_only_cannot_input() {
        let host = Identity::generate();
        let inv = Invite::create(&host, Permission::ViewOnly, 600);
        let mut s = RemoteSession::from_invite(&inv, "guest");
        s.state = SessionState::Active;
        assert!(!s.can_input());
        assert!(!s.record_input());
    }

    #[test]
    fn guest_binding_and_expiry() {
        let host = Identity::generate();
        let inv = Invite::create(&host, Permission::Control, 600);
        let mut s = RemoteSession::from_invite(&inv, "guest-a");
        s.state = SessionState::Active;
        assert!(s.is_active_for_guest("guest-a"));
        assert!(!s.is_active_for_guest("guest-b"), "其他联系人不能冒用会话");
        s.expires_at = crate::now() - 1;
        assert!(!s.is_active_for_guest("guest-a"), "过期会话必须拒绝");
        assert!(!s.can_input());
    }

    #[test]
    fn host_can_end_anytime() {
        let host = Identity::generate();
        let inv = Invite::create(&host, Permission::Control, 600);
        let mut s = RemoteSession::from_invite(&inv, "guest");
        s.state = SessionState::Active;
        assert!(s.can_input());
        s.end();
        assert!(!s.can_input(), "被控端断开后立即失效");
    }
}


// ---------------------------------------------------------------------------
// 2.2.0：真实远控输入注入（外部命令自定义 / Windows 原生 Win32 / Linux xdotool）
// ---------------------------------------------------------------------------

fn run_custom_input(cmd: &str, payload: &serde_json::Value) -> Result<(), String> {
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", cmd]);
        c
    } else {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", cmd]);
        c
    };
    let st = c
        .env("FXQE_REMOTE_INPUT", payload.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("外部输入命令启动失败：{e}"))?;
    if st.success() { Ok(()) } else { Err(format!("外部输入命令退出码 {:?}", st.code())) }
}

/// 执行一条远控输入动作。
/// payload 形如 {"action":"move|click|scroll|key|text","x":0.5,"y":0.5,"button":"left|right","delta":3,"key":"Enter","text":"你好"}
/// `custom_cmd` 非空时执行外部命令并把动作 JSON 放进环境变量 FXQE_REMOTE_INPUT。
pub fn inject_input(payload: &serde_json::Value, custom_cmd: Option<&str>) -> Result<(), String> {
    if let Some(c) = custom_cmd.map(str::trim).filter(|c| !c.is_empty()) {
        return run_custom_input(c, payload);
    }
    // 默认注入已改走 RustDesk 事件模型（crates/core/src/remote/rd/input.rs），
    // 兼容旧动作 move/click/scroll/key/text，并新增 down/up/move_rel/key_down/key_up 与修饰键。
    crate::rd::input::inject_json(payload)
}
