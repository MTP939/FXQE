//! 协议帧：消息信封、心跳包、上线同步包。所有帧走 link::Session 的加密通道。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::crypto::canonical;
use crate::identity::{verify_canonical, Identity};

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct MessageBody {
    pub conv: String,
    pub text: String,
    pub kind: String,
    /// 话题线程根消息 uuid（Slack/飞书式话题回复）；空表示普通消息
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thread: String,
    /// 阅后即焚到期时间（Unix 秒，Signal 式消失消息）；0 表示普通消息
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub expires_at: i64,
    /// 发送者选择的字体标识（如 yahei / kaiti / simsun），空表示默认字体；
    /// 随签名消息一起传输，对方收到后按同一字体标识渲染
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub font: String,
}
fn is_zero_i64(v: &i64) -> bool { *v == 0 }

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SignedMessage {
    pub uuid: String,
    pub seq: i64,
    pub ts: i64,
    pub sender: String,
    pub sender_public: String,
    pub body: MessageBody,
    pub signature: String,
    /// 混合逻辑时钟，用于跨设备排序与冲突判胜负。
    /// 旧版本客户端没有这个字段：为 None 时序列化完全跳过，
    /// 以保证旧消息的签名仍然能被原样验证。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hlc: Option<String>,
    /// 工作量证明（借鉴 FOC 的抗滥用做法，用 fxqe 自己的字段重算锚点）。
    /// 它不参与签名（签名只覆盖 SignedPart），所以老消息、老客户端不受影响；
    /// 但新节点在验签之前会先验它，挡住洪水。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pow: Option<crate::pow::PowStamp>,
}

#[derive(Serialize)]
struct SignedPart<'a> {
    uuid: &'a str,
    seq: i64,
    ts: i64,
    sender: &'a str,
    body: &'a MessageBody,
    /// 与 SignedMessage 一致：None 时不出现在 JSON 里，老签名不受影响
    #[serde(skip_serializing_if = "Option::is_none")]
    hlc: Option<&'a str>,
}

impl SignedMessage {
    pub fn create(id: &Identity, conv: &str, text: &str, kind: &str, seq: i64) -> Self {
        Self::create_with_uuid(id, &uuid_like(), conv, text, kind, seq)
    }

    /// 带话题/阅后即焚元数据创建消息
    pub fn create_meta(id: &Identity, conv: &str, text: &str, kind: &str, seq: i64, thread: &str, expires_at: i64) -> Self {
        Self::create_with_uuid_meta(id, &uuid_like(), conv, text, kind, seq, thread, expires_at)
    }

    /// 带话题/阅后即焚/字体元数据创建消息（字体随签名消息体传输）
    #[allow(clippy::too_many_arguments)]
    pub fn create_meta_font(id: &Identity, conv: &str, text: &str, kind: &str, seq: i64, thread: &str, expires_at: i64, font: &str) -> Self {
        Self::create_with_uuid_meta_font(id, &uuid_like(), conv, text, kind, seq, thread, expires_at, font)
    }

    /// 指定 uuid 创建（编辑消息要沿用原 uuid，uuid 本身在签名覆盖范围内）
    pub fn create_with_uuid(id: &Identity, uuid: &str, conv: &str, text: &str, kind: &str, seq: i64) -> Self {
        Self::create_with_uuid_meta(id, uuid, conv, text, kind, seq, "", 0)
    }

    pub fn create_with_uuid_meta(id: &Identity, uuid: &str, conv: &str, text: &str, kind: &str, seq: i64, thread: &str, expires_at: i64) -> Self {
        Self::create_with_uuid_meta_font(id, uuid, conv, text, kind, seq, thread, expires_at, "")
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_with_uuid_meta_font(id: &Identity, uuid: &str, conv: &str, text: &str, kind: &str, seq: i64, thread: &str, expires_at: i64, font: &str) -> Self {
        let uuid = uuid.to_string();
        let body = MessageBody { conv: conv.into(), text: text.into(), kind: kind.into(),
            thread: thread.to_string(), expires_at, font: font.to_string(), ..Default::default() };
        let ts = crate::now();
        let sender = id.peer_id();
        let hlc = crate::store::hlc_now(&sender);
        let signature = id.sign_canonical(&SignedPart {
            uuid: &uuid,
            seq,
            ts,
            sender: &sender,
            body: &body,
            hlc: Some(&hlc),
        });
        let mut m = Self {
            uuid,
            seq,
            ts,
            sender,
            sender_public: id.public_hex(),
            body,
            signature,
            hlc: Some(hlc),
            pow: None,
        };
        m.seal_pow(crate::pow::DEFAULT_BITS);
        m
    }

    /// 锚点：除 pow / signature 之外所有已签字段的规范化哈希。
    /// 与 Signature 的覆盖范围一致，所以改任何一个字段都会让 PoW 一起失效。
    pub fn pow_anchor(&self) -> Vec<u8> {
        let part = SignedPart {
            uuid: &self.uuid,
            seq: self.seq,
            ts: self.ts,
            sender: &self.sender,
            body: &self.body,
            hlc: self.hlc.as_deref(),
        };
        crate::crypto::canonical(&part)
    }

    /// 给消息补一个工作量证明（不改签名）
    pub fn seal_pow(&mut self, bits: u8) {
        let anchor = self.pow_anchor();
        if let Some(nonce) = crate::pow::mine(&anchor, bits) {
            self.pow = Some(crate::pow::PowStamp { bits, nonce });
        }
    }

    /// 校验工作量证明是否达到 min_bits
    pub fn verify_pow(&self, min_bits: u8) -> bool {
        let Some(p) = &self.pow else { return false };
        crate::pow::verify(&self.pow_anchor(), p, min_bits)
    }

    pub fn verify(&self) -> bool {
        let Ok(pk) = hex::decode(&self.sender_public) else { return false };
        verify_canonical(
            &pk,
            &SignedPart {
                uuid: &self.uuid,
                seq: self.seq,
                ts: self.ts,
                sender: &self.sender,
                body: &self.body,
                hlc: self.hlc.as_deref(),
            },
            &self.signature,
        )
    }
}

pub fn new_uuid(prefix: &str) -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let r: u32 = rand::random();
    format!("{t:x}-{prefix}{r:08x}")
}

fn uuid_like() -> String {
    // 不引入 uuid 依赖：时间戳 + 随机，足够做本地唯一标识
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let r: u32 = rand::random();
    format!("{:x}-{:08x}", t, r)
}

/// 原格式心跳包：保留你既有的结构，不新增字段
pub fn heartbeat(net_version: i64, online: bool) -> Value {
    json!({
        "kind": "heartbeat",
        "version": 1,
        "net_version": net_version,
        "online": online,
        "ts": crate::now()
    })
}

/// 上线同步请求：告诉对方我有哪些版本 / 游标，需要什么
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub struct SyncOffer {
    pub groups: Vec<GroupVersion>,
    pub msg_cursors: Vec<ConvCursor>,
    pub need: Vec<String>,
    /// 最近消息的摘要（uuid + hlc）。作用：发现「对方改过某条旧消息」。
    /// 只传摘要不传正文，几十 KB 封顶；对端发现 hlc 不同才回推全文。
    #[serde(default)]
    pub recent: Vec<MsgFingerprint>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct MsgFingerprint {
    pub uuid: String,
    pub hlc: String,
    /// 内容摘要（sha256(body+sig) 前 8 字节的 hex）。
    /// 只比 hlc 会有盲区：有人绕过编辑流程直接改库时 hlc 没变、内容变了。
    #[serde(default)]
    pub digest: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct GroupVersion {
    pub id: String,
    pub version: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ConvCursor {
    pub conv: String,
    pub seq: i64,
    /// 新增：按 hlc 游标增量拉取。老对端不认就退回 seq。
    #[serde(default)]
    pub hlc: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SyncData {
    pub groups: Vec<Value>,
    pub messages: Vec<SignedMessage>,
    /// 推送时附带的我方摘要：对端据此告诉我「哪几条跟我不一样」，我再补发
    #[serde(default)]
    pub recent: Vec<MsgFingerprint>,
    /// 本次是否还有更多（分页）。false 表示这一轮就这些了。
    #[serde(default)]
    pub has_more: bool,
}

pub fn frame(kind: &str, payload: Value) -> Value {
    json!({
        "t": kind,
        "p": payload,
        "ts": crate::now()
    })
}

pub fn frame_kind(v: &Value) -> Option<&str> {
    v.get("t").and_then(|t| t.as_str())
}

pub fn frame_payload(v: &Value) -> Option<&Value> {
    v.get("p")
}

/// 对任意结构做规范化哈希（用于文件签名 / 校验）
pub fn canonical_hash<T: Serialize>(v: &T) -> [u8; 32] {
    crate::crypto::sha256(&canonical(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_detects_tamper() {
        let id = crate::identity::Identity::generate();
        let mut msg = SignedMessage::create(&id, "conv", "原始内容", "text", 1);
        assert!(msg.verify());
        msg.body.text = "被篡改的内容".into();
        assert!(!msg.verify(), "篡改后必须验签失败");
    }

    #[test]
    fn heartbeat_keeps_original_shape() {
        let hb = heartbeat(3, true);
        assert_eq!(hb["kind"], "heartbeat");
        assert_eq!(hb["version"], 1);
        assert_eq!(hb["net_version"], 3);
    }

}

#[cfg(test)]
mod font_tests {
    use super::*;
    #[test]
    fn font_meta_signed_and_roundtrip() {
        let id = Identity::generate();
        let m = SignedMessage::create_meta_font(&id, "conv1", "你好字体", "text", 1, "", 0, "kaiti");
        assert_eq!(m.body.font, "kaiti");
        assert!(m.verify());
        let js = serde_json::to_string(&m).unwrap();
        let back: SignedMessage = serde_json::from_str(&js).unwrap();
        assert_eq!(back.body.font, "kaiti");
        assert!(back.verify());
        // 空字体序列化时省略，保持旧消息签名不变
        let plain = SignedMessage::create_meta(&id, "conv1", "hi", "text", 2, "", 0);
        assert!(!serde_json::to_string(&plain).unwrap().contains("\"font\""));
    }
}
