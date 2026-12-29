//! 中继批量转发（参考 FOC 的「聚合窗口 + TTL + 哈希去重」，按 fxqe 的帧格式重写）。
//!
//! 解决的问题：群消息以前是「逐个成员 dial 单发」，成员不在线/没地址就永远收不到。
//! 现在发送方把消息塞进中继队列，由后台线程聚合成一批（≤32 条 / 64KB），
//! 一帧发给每个已知节点；节点验过 PoW 与签名后按 TTL 继续转发，并用摘要去重防环。

use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use crate::proto::{frame, frame_kind, frame_payload, SignedMessage};
use crate::store::Store;
use crate::sync::easytier_local_alive;

/// 本机发出的中继条目初始 TTL
pub const RELAY_TTL: u8 = 4;
pub const RELAY_TTL_MAX: u8 = 8;
const MAX_ITEMS: usize = 32;
const MAX_BYTES: usize = 64 * 1024;
const WORKER_TICK_MS: u64 = 700;

fn queue() -> &'static Mutex<Vec<Value>> {
    static Q: OnceLock<Mutex<Vec<Value>>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(Vec::new()))
}

fn seen_set() -> &'static Mutex<HashSet<String>> {
    static S: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashSet::new()))
}

/// 一条消息的摘要（用于去重防环）
pub fn digest(msg: &SignedMessage) -> String {
    crate::crypto::sha256_hex(&crate::crypto::canonical(msg))
}

fn item_bytes(v: &Value) -> usize {
    serde_json::to_vec(v).map(|b| b.len()).unwrap_or(0)
}

/// 把消息放进本机的中继队列（发送方主动调用：例如群消息发给不在线的成员）
pub fn enqueue_local(msg: &SignedMessage) {
    let d = digest(msg);
    if !seen_set().lock().unwrap_or_else(|e| e.into_inner()).insert(d) {
        return;
    }
    let item = json!({"ttl": RELAY_TTL, "hops": 0, "msg": msg});
    let mut q = queue().lock().unwrap_or_else(|e| e.into_inner());
    // 过载保护：队列满了丢最老的
    if q.len() >= 512 {
        q.remove(0);
    }
    q.push(item);
}

/// 收到一批中继条目：验 PoW/签名/去重，能本地投递的就投，剩下的按 TTL 入队继续转发。
/// 返回「本批里真正需要继续转发的条数」。
pub fn ingest(store: &Store, items: &[Value], my_id: &str) -> usize {
    let mut forwarded = 0usize;
    let need_bits = crate::pow::required_bits();
    for it in items {
        let ttl = it.get("ttl").and_then(|x| x.as_u64()).unwrap_or(0);
        let hops = it.get("hops").and_then(|x| x.as_u64()).unwrap_or(0);
        if ttl == 0 || ttl > RELAY_TTL_MAX as u64 || hops > 32 {
            continue;
        }
        let Some(mv) = it.get("msg") else { continue };
        let Ok(msg) = serde_json::from_value::<SignedMessage>(mv.clone()) else { continue };
        let d = digest(&msg);
        if store.relay_seen(&d) {
            continue;
        }
        if !seen_set().lock().unwrap_or_else(|e| e.into_inner()).insert(d.clone()) {
            continue;
        }
        // 先验 PoW，再验签
        if need_bits > 0 && !msg.verify_pow(need_bits) {
            store.log("warn", "relay_pow_fail", &format!("uuid={} from={}", msg.uuid, msg.sender));
            continue;
        }
        if !msg.verify() {
            store.log("warn", "relay_badsig", &format!("uuid={} from={}", msg.uuid, msg.sender));
            continue;
        }
        store.mark_relay_seen(&d);

        // 本地可投递？群消息（conv 是群）或发给我的私聊
        let is_group = store.groups().iter().any(|g| g.id == msg.body.conv);
        let addressed_to_me = msg.body.conv == my_id;
        if is_group || addressed_to_me {
            // 安全整改：入站的本地投递同样做算法头/解密校验，明文与旧版 qr1 密文直接丢弃
            if let Err(why) = crate::sync::check_incoming_shape(store, &msg.body) {
                store.log("warn", why, &format!("relay uuid={} from={}", msg.uuid, msg.sender));
                continue;
            }
            let _ = store.merge_message(
                &msg.uuid,
                &msg.body.conv,
                &msg.sender,
                &msg.sender_public,
                msg.seq,
                &msg.body.kind,
                &serde_json::to_string(&msg.body).unwrap_or_default(),
                &msg.signature,
                crate::state::MsgState::Delivered.as_str(),
                msg.hlc.as_deref(),
                Some(msg.ts),
            );
            if let Some(p) = &msg.pow {
                store.set_message_pow(&msg.uuid, &p.to_db());
            }
            store.log("info", "relay_delivered", &format!("uuid={} hops={hops}", msg.uuid));
        }
        // 借鉴 Cwtch 的离线托管：不是发给我的、也不是我所在群的私聊消息，
        // 按收件人存进离线归档，等对方连上我时再投；群消息则给每个成员各留一份。
        if let Ok(sealed) = serde_json::to_string(&msg) {
            if !addressed_to_me && !is_group && !msg.body.conv.is_empty() && msg.body.conv != msg.sender {
                store.offline_archive_put(&msg.body.conv, &msg.uuid, &msg.body.conv, &sealed);
            } else if is_group {
                for m in store.members(&msg.body.conv) {
                    if m.peer_id != my_id && m.peer_id != msg.sender {
                        store.offline_archive_put(&m.peer_id, &msg.uuid, &msg.body.conv, &sealed);
                    }
                }
            }
        }
        if ttl > 1 {
            let mut q = queue().lock().unwrap_or_else(|e| e.into_inner());
            if q.len() < 512 {
                q.push(json!({"ttl": ttl - 1, "hops": hops + 1, "msg": msg}));
                forwarded += 1;
            }
        }
    }
    forwarded
}

/// 取出一批（≤32 条 / 64KB）
fn drain_batch() -> Vec<Value> {
    let mut q = queue().lock().unwrap_or_else(|e| e.into_inner());
    if q.is_empty() {
        return Vec::new();
    }
    let mut batch = Vec::new();
    let mut bytes = 0usize;
    while let Some(it) = q.first() {
        let n = item_bytes(it);
        if !batch.is_empty() && (batch.len() >= MAX_ITEMS || bytes + n > MAX_BYTES) {
            break;
        }
        bytes += n;
        batch.push(q.remove(0));
    }
    batch
}

/// 后台转发线程：每 700ms 检查队列，有东西就以 `relay_batch` 一帧发给所有已知节点。
pub fn spawn_worker(id: crate::identity::Identity, store: Store) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(WORKER_TICK_MS));
        let batch = drain_batch();
        if batch.is_empty() {
            continue;
        }
        let addrs = crate::sync::addresses_from_config(&store);
        for a in addrs {
            let Ok(mut s) = crate::link::dial(&a, &id) else { continue };
            let _ = s.send_value(&frame("relay_batch", json!({"items": batch})));
            let _ = easytier_local_alive();
            // 不等回执：中继是尽力而为，靠 TTL 与多路径
            let _ = s.recv_value(1);
        }
        store.log("info", "relay_flush", &format!("items={}", batch.len()));
    });
}

/// 在 serve_session 里处理 `relay_batch` 帧
pub fn handle_frame(store: &Store, v: &Value, my_id: &str) {
    if frame_kind(v) != Some("relay_batch") {
        return;
    }
    let Some(p) = frame_payload(v) else { return };
    let Some(items) = p.get("items").and_then(|x| x.as_array()) else { return };
    if items.len() > 128 {
        store.log("warn", "relay_too_big", &format!("{}", items.len()));
        return;
    }
    let n = ingest(store, items, my_id);
    if n > 0 {
        store.log("info", "relay_enqueued", &format!("{n}"));
    }
}