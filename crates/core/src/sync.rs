//! 上线同步：连通性测试 → 原格式心跳包 → 双向增量同步（含群）。

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::TcpStream;

use crate::easytier;
use crate::group::SignedGroupMeta;
use crate::identity::Identity;
use crate::link::{self, Session};
use crate::proto::{frame, frame_kind, frame_payload, SyncData, SyncOffer, SignedMessage};
use crate::state::MsgState;
use crate::store::Store;

#[derive(Debug, Clone, serde::Serialize)]
pub struct SyncOutcome {
    pub addr: String,
    pub peer_id: String,
    pub rtt_ms: u128,
    pub groups_pulled: usize,
    pub msgs_pulled: usize,
    pub msgs_pushed: usize,
    pub ok: bool,
    pub error: Option<String>,
    /// 这次翻了几页（页数多说明积压多，但都是增量，不重发历史）
    #[serde(default)]
    pub pages: usize,
    /// 冲突合并里被新版本覆盖的条数
    #[serde(default)]
    pub conflicts: usize,
    /// 预探不通、直接跳过
    #[serde(default)]
    pub skipped: bool,
}

/// 单轮每会话最多取多少条：控制单帧体积，避免大群一次性把几万条塞进一个包
pub const PAGE: i64 = 120;
/// 一轮上线同步最多翻多少页，防止对端 has_more 永远为 true 时死循环
const MAX_PAGES: usize = 12;

/// 「我有什么」：告诉对端本地每个会话的最大 hlc，让它只发后面的。
/// 注意这里必须用本地实际最大 hlc，而不是「推给对方到哪了」。
/// 这个对端是否有权访问本机某个会话：单聊只能是和该对端自己的会话；群聊必须是该对端所在的群。
fn peer_can_access_conv(store: &Store, peer_id: &str, conv: &str) -> bool {
    if conv.starts_with("g-") {
        store.groups().iter().any(|g| g.id == conv)
            && store.members(conv).iter().any(|m| m.peer_id == peer_id)
    } else {
        conv == peer_id
    }
}

/// 构造同步请求时只带「与当前对端相关」的游标/摘要：
/// 旧版把本机所有好友的会话键和最近消息摘要都发给对端，会泄露其他联系人的聊天元数据。
fn build_offer(store: &Store, peer_id: &str) -> SyncOffer {
    let shared_groups: Vec<crate::proto::GroupVersion> = store
        .groups()
        .into_iter()
        .filter(|g| store.members(&g.id).iter().any(|m| m.peer_id == peer_id))
        .map(|g| crate::proto::GroupVersion { id: g.id.clone(), version: g.version })
        .collect();
    SyncOffer {
        groups: shared_groups.clone(),
        msg_cursors: vec![crate::proto::ConvCursor {
            seq: store.conv_cursor(peer_id),
            hlc: store.max_hlc(peer_id),
            conv: peer_id.to_string(),
        }],
        need: vec!["groups".into(), "messages".into()],
        // 只附带与该对端单聊的最近摘要，避免暴露其他好友会话的 UUID/摘要
        recent: store
            .recent_fingerprints_conv(peer_id, 200)
            .into_iter()
            .map(|(uuid, hlc, digest)| crate::proto::MsgFingerprint { uuid, hlc, digest })
            .collect(),
    }
}

/// 「推给对方什么」：按 peer_sync_state 里记的进度做增量，一页一页来。
fn collect_for_push(store: &Store, peer_id: &str, limit: i64) -> SyncData {
    // 只推送与这个对端自己的单聊会话（本地 conv 键就是对方 peer_id）：
    // 旧版遍历所有联系人，把本机与其他好友的私聊也推给了当前对端，属于严重串会话/隐私泄露。
    let (_, cursor_hlc) = store.peer_cursor(peer_id, peer_id);
    let rows = store.messages_since_hlc(peer_id, &cursor_hlc, limit);
    let has_more = rows.len() as i64 >= limit;
    let mut messages = Vec::new();
    for (uuid, body, sig, sender, sender_public, seq, ts, hlc) in rows {
        if let Ok(b) = serde_json::from_str::<crate::proto::MessageBody>(&body) {
            messages.push(SignedMessage {
                uuid: uuid.clone(),
                seq,
                ts,
                sender,
                sender_public,
                body: b,
                signature: sig,
                hlc: Some(hlc),
                pow: crate::pow::PowStamp::from_db(&store.message_pow(&uuid)),
            });
        }
    }
    // 附上我方该会话的最近摘要：对端会比对出它缺的/坏的条目，回在 sync_ack 里
    let recent = store
        .recent_fingerprints_conv(peer_id, 200)
        .into_iter()
        .map(|(uuid, hlc, digest)| crate::proto::MsgFingerprint { uuid, hlc, digest })
        .collect();
    SyncData { groups: vec![], messages, has_more, recent }
}

/// 「对方要什么」：按对方给的游标挑群和消息，一页一页给。
fn collect(store: &Store, offer: &SyncOffer, limit: i64, local_id: &str, requester_id: &str) -> SyncData {
    let groups = store
        .groups()
        .into_iter()
        .filter(|g| {
            store.members(&g.id).iter().any(|m| m.peer_id == requester_id)
                && offer
                    .groups
                    .iter()
                    .find(|x| x.id == g.id)
                    .map(|x| g.version > x.version)
                    .unwrap_or(true)
        })
        .map(|g| {
            let meta = serde_json::from_str(&g.meta_json).unwrap_or_else(|_| crate::group::GroupMeta {
                id: g.id.clone(),
                name: g.name.clone().unwrap_or_default(),
                owner: g.owner_pub.clone(),
                version: g.version,
                ts: g.ts,
                mode: g.mode.clone(),
                admins: vec![],
                sensitive_words: vec![],
                revoke_clock: "member_delivery".into(),
                admin_editable: vec![],
                notice: String::new(), rules: Default::default(), number: String::new(),
            });
            json!({
                "meta": meta,
                "signature": g.signature,
                "signer": g.owner_pub
            })
        })
        .collect();

    let mut messages = Vec::new();
    let mut has_more = false;
    // 对账：对方给的最近消息摘要里，凡是 hlc 与本地不同的，说明这条被谁改过，把本地版本推回去
    let mut reconciled: std::collections::HashSet<String> = std::collections::HashSet::new();
    for fp in &offer.recent {
        // 只对本端与该请求方有权限的会话做对账，不能凭任意 UUID 套取其他会话内容
        let allowed = store
            .message_conv(&fp.uuid)
            .map(|c| peer_can_access_conv(store, requester_id, &c))
            .unwrap_or(false);
        if !allowed {
            continue;
        }
        let Some((body, sig, sender, sender_public, seq, ts, local_hlc)) = store.message_full(&fp.uuid) else {
            continue;
        };
        let same_hlc = !fp.hlc.is_empty() && fp.hlc == local_hlc;
        let same_digest = fp.digest.is_empty() || fp.digest == crate::store::digest_of(&body, &sig);
        if same_hlc && same_digest {
            continue;
        }
        if let Ok(b) = serde_json::from_str::<crate::proto::MessageBody>(&body) {
            reconciled.insert(fp.uuid.clone());
            messages.push(SignedMessage {
                uuid: fp.uuid.clone(),
                seq,
                ts,
                sender,
                sender_public,
                body: b,
                signature: sig,
                hlc: Some(local_hlc),
                pow: crate::pow::PowStamp::from_db(&store.message_pow(&fp.uuid)),
            });
        }
    }
    for c in &offer.msg_cursors {
        // 单聊的会话键是「对方 peer_id」：请求方给的 conv 是它那边的联系人（也就是本机 local_id），
        // 在本机库里对应的则是请求方 requester_id；群聊 g- 只允许请求方所在的群。
        // 其他任意 conv 一律拒绝，防止恶意对端用伪造游标拉取它与第三方的聊天记录。
        let conv_key = if c.conv.starts_with("g-") {
            if !peer_can_access_conv(store, requester_id, &c.conv) { continue; }
            c.conv.clone()
        } else if c.conv == local_id && requester_id != local_id {
            requester_id.to_string()
        } else if c.conv == requester_id {
            requester_id.to_string()
        } else {
            continue;
        };
        // 优先用 hlc 游标；老对端只给了 seq，就退回 seq 语义
        let rows: Vec<(String, String, String, String, String, i64, i64, String)> = if !c.hlc.is_empty() {
            store.messages_since_hlc(&conv_key, &c.hlc, limit)
        } else {
            store
                .messages_since(&conv_key, c.seq, limit)
                .into_iter()
                .map(|(uuid, body, sig, sender, sp, seq, ts)| {
                    let h = format!("{ts:013}-00000-{seq:08}");
                    (uuid, body, sig, sender, sp, seq, ts, h)
                })
                .collect()
        };
        if rows.len() as i64 >= limit {
            has_more = true;
        }
        for (uuid, body, sig, sender, sender_public, seq, ts, hlc) in rows {
            if reconciled.contains(&uuid) {
                continue;
            }
            if let Ok(b) = serde_json::from_str::<crate::proto::MessageBody>(&body) {
                reconciled.insert(uuid.clone());
                messages.push(SignedMessage {
                    uuid: uuid.clone(),
                    seq,
                    ts,
                    sender,
                    sender_public,
                    body: b,
                    signature: sig,
                    hlc: Some(hlc),
                    pow: crate::pow::PowStamp::from_db(&store.message_pow(&uuid)),
                });
            }
        }
    }
    SyncData { groups, messages, has_more, recent: Vec::new() }
}

/// 应用收到的一批数据。用 merge_message 做冲突合并：
/// 同一 uuid 两端都有但内容不同时，hlc 新的赢，输的那次记进 sync_conflicts 以便排查。
fn apply(store: &Store, data: &SyncData, id_obj: &Identity, log: &str) -> (usize, usize, usize) {
    let local_id: &str = &id_obj.peer_id();
    let mut groups = 0;
    let mut inserted = 0;
    let mut replaced = 0;
    for g in &data.groups {
        let Ok(meta) = serde_json::from_value::<crate::group::GroupMeta>(
            g.get("meta").cloned().unwrap_or_default(),
        ) else {
            continue;
        };
        let signature = g.get("signature").and_then(|x| x.as_str()).unwrap_or_default().to_string();
        let signer = g
            .get("signer")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| meta.owner.clone());
        let signed = SignedGroupMeta { meta, signature };
        if !signed.verify_by(&signer) {
            store.log("warn", "sync_group_badsig", &format!("{log}: group {}", signed.meta.id));
            continue;
        }
        let current = store
            .groups()
            .into_iter()
            .find(|x| x.id == signed.meta.id)
            .map(|x| crate::store::GroupRow {
                id: x.id,
                name: x.name,
                owner_pub: x.owner_pub,
                version: x.version,
                ts: x.ts,
                mode: x.mode,
                meta_json: x.meta_json,
                signature: x.signature,
            });
        let current_signed = current.and_then(|c| {
            serde_json::from_str::<crate::group::GroupMeta>(&c.meta_json)
                .ok()
                .map(|meta| SignedGroupMeta { meta, signature: c.signature })
        });
        if crate::group::accept_update(current_signed.as_ref(), &signed, &signer).is_ok() {
            let meta_json = serde_json::to_string(&signed.meta).unwrap_or_default();
            let _ = store.upsert_group(&crate::store::GroupRow {
                id: signed.meta.id.clone(),
                name: Some(signed.meta.name.clone()),
                owner_pub: signed.meta.owner.clone(),
                version: signed.meta.version,
                ts: signed.meta.ts,
                mode: signed.meta.mode.clone(),
                meta_json,
                signature: signed.signature.clone(),
            });
            groups += 1;
        }
    }
    for m in &data.messages {
        // 以前这里直接跳过「自己发的消息」，导致对方库里的坏副本永远纠不回来。
        // 现在允许进来，靠 verify + merge_message 的修复分支保证不会把本地正确内容覆盖掉。
        let need_bits = crate::pow::required_bits();
        if need_bits > 0 && !m.verify_pow(need_bits) {
            store.log("warn", "sync_msg_nopow", &format!("{log}: {}", m.uuid));
            continue;
        }
        if !m.verify() {
            store.log("warn", "sync_msg_badsig", &format!("{log}: {}", m.uuid));
            continue;
        }
        if store.is_revoked(&m.sender_public) {
            store.log("warn", "revoked_key_msg", &m.uuid);
            continue;
        }
        // 单聊对方发来的消息 conv 写的是「我的 peer_id」；本地落库统一改为「对方的 peer_id」，
        // 否则在会话列表里按联系人查不到这条消息。
        let store_conv = if !m.body.conv.starts_with("g-") && !m.sender.is_empty() && (m.body.conv == local_id || m.body.conv != m.sender && store.groups().iter().all(|g| g.id != m.body.conv)) && m.body.conv == local_id {
            m.sender.clone()
        } else { m.body.conv.clone() };
        if let Err(why) = check_incoming_body(id_obj, store, &m.sender, &m.uuid, &m.body) {
            store.log("warn", why, &format!("sync {log}: uuid={} from={}", m.uuid, m.sender));
            continue;
        }
        // 落库必须保留签名时的原始 body（不改写 conv）：改写会破坏签名与 PoW，导致摘要对不上、
        // 每轮同步都误触发补发。会话归属由 messages.conv 列负责。
        let body = serde_json::to_string(&m.body).unwrap_or_default();
        match store.merge_message(
            &m.uuid,
            &store_conv,
            &m.sender,
            &m.sender_public,
            m.seq,
            &m.body.kind,
            &body,
            &m.signature,
            MsgState::Delivered.as_str(),
            m.hlc.as_deref(),
            Some(m.ts),
        ) {
            Ok(crate::store::MergeOutcome::Inserted) => {
                if let Some(p) = &m.pow {
                    store.set_message_pow(&m.uuid, &p.to_db());
                }
                inserted += 1
            }
            Err(e) => store.log("error", "merge_fail", &format!("{}: {e}", m.uuid)),
            Ok(crate::store::MergeOutcome::Replaced) => {
                replaced += 1;
                store.log("info", "conflict_replaced", &format!("{log}: {}", m.uuid));
            }
            _ => {}
        }
    }
    (groups, inserted, replaced)
}

/// 上线主流程：并发预探 → 对可达节点「测连通 → 发心跳 → 分页双向增量同步」。
///
/// 三处关键改动（相对早期的全量广播）：
/// 1. 预探并发跑，死节点不再一个个等超时；
/// 2. 拉取用本地 hlc 游标，对方只发我没见过的；
/// 3. 推送用 peer_sync_state 记录的「推过到哪」，配合分页，绝不重发历史。
pub fn startup_sync(id: &Identity, store: &Store, addrs: &[String]) -> Vec<SyncOutcome> {
    startup_sync_impl(id, store, addrs, true, true)
}

/// 后台自动同步用：安静模式，不往事件日志里刷「预探/上线/同步开始结束」，
/// 只有真的收发了消息时才写一条；同时跳过预探直接拨号（少一次 TCP 连接），
/// 连接超时用 1.5 秒，对方离线时不会长时间卡住。
fn startup_sync_quiet(id: &Identity, store: &Store, addrs: &[String]) -> Vec<SyncOutcome> {
    startup_sync_impl(id, store, addrs, false, false)
}

fn startup_sync_impl(id: &Identity, store: &Store, addrs: &[String], verbose: bool, pre_probe: bool) -> Vec<SyncOutcome> {
    let mut out = Vec::new();
    let mut alive: Vec<String> = Vec::new();

    if pre_probe {
        let mut handles = Vec::new();
        for addr in addrs {
            let a = addr.clone();
            if let Ok(h) = std::thread::Builder::new().name("fxqe-sync".into()).stack_size(16 * 1024 * 1024).spawn(move || {
                let reachable = dial_probe(&a, 1200);
                (a, reachable)
            }) {
                handles.push(h);
            }
        }
        for h in handles {
            if let Ok((addr, reachable)) = h.join() {
                if reachable {
                    alive.push(addr);
                } else {
                    if verbose { store.log("debug", "sync_skip", &format!("{addr} 预探不通，跳过")); }
                    out.push(SyncOutcome {
                        addr,
                        peer_id: String::new(),
                        rtt_ms: 0,
                        groups_pulled: 0,
                        msgs_pulled: 0,
                        msgs_pushed: 0,
                        ok: false,
                        error: Some("预探不可达".into()),
                        pages: 0,
                        conflicts: 0,
                        skipped: true,
                    });
                }
            }
        }
    } else {
        alive = addrs.to_vec();
    }
    if verbose {
        store.log(
            "info",
            "sync_start",
            &format!("预探 {} 个地址，{} 个可达", addrs.len(), alive.len()),
        );
    }

    for addr in alive {
        out.push(sync_one(id, store, &addr, verbose));
    }
    let ok = out.iter().filter(|o| o.ok).count();
    let pulled: usize = out.iter().map(|o| o.msgs_pulled).sum();
    let pushed: usize = out.iter().map(|o| o.msgs_pushed).sum();
    if verbose {
        store.log(
            "info",
            "sync_done",
            &format!("完成 {ok}/{} 个节点，收 {pulled} 条，发 {pushed} 条", out.len()),
        );
    } else if pulled > 0 || pushed > 0 {
        store.log(
            "info",
            "auto_sync",
            &format!("自动同步完成 {ok}/{} 个节点，收 {pulled} 条，发 {pushed} 条", out.len()),
        );
    }
    out
}

/// 周期自动同步：双方同时在线时，自动把本地待同步消息推给对方并拉取对方的新消息。
/// 启动一次后全局去重（OnceLock），由 UI 服务线程调用即可覆盖 CLI / 桌面 / 安卓三端。
pub fn spawn_auto_sync(id: Identity, home: std::path::PathBuf) {
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("fxqe-auto-sync".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            // 每秒轻量检查一次：有待同步消息时每 4 秒同步一轮，空闲时每 12 秒一轮；
            // 这样新排队的离线消息能尽快发出去，同时减少空闲时的连接、耗电与日志。
            let mut store: Option<Store> = None;
            let mut last_run: Option<std::time::Instant> = None;
            let mut last_pending: i64 = -1;
            let mut fail_rounds: u32 = 0;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if store.is_none() {
                    store = Store::open(&home.join("fxqe.db")).ok();
                }
                let Some(st) = store.as_ref() else { continue };
                let addrs = addresses_from_config(st);
                if addrs.is_empty() {
                    last_run = None;
                    last_pending = -1;
                    fail_rounds = 0;
                    continue;
                }
                let pending = st.pending_messages_count(&id.peer_id());
                if pending != last_pending {
                    // 新入队了离线消息（或刚送达清空）：重置退避，尽快尝试同步
                    last_pending = pending;
                    fail_rounds = 0;
                }
                let urgent = pending > 0;
                // 有待同步消息但对方一直不在线时逐步退避到 8 秒一轮，减少无效拨号；对方上线后最多等 8 秒
                let interval = if urgent { if fail_rounds > 0 { 8 } else { 4 } } else { 12 };
                if let Some(t) = last_run {
                    if t.elapsed() < std::time::Duration::from_secs(interval) {
                        continue;
                    }
                }
                last_run = Some(std::time::Instant::now());
                let outcomes = startup_sync_quiet(&id, st, &addrs);
                if urgent {
                    if outcomes.iter().any(|o| o.ok) {
                        fail_rounds = 0;
                    } else {
                        fail_rounds = fail_rounds.saturating_add(1);
                    }
                } else {
                    fail_rounds = 0;
                }
            }
        });
}

fn dial_probe(addr: &str, timeout_ms: u64) -> bool {
    crate::proxy::connect_peer(addr, timeout_ms).is_ok()
}

fn sync_one(id: &Identity, store: &Store, addr: &str, verbose: bool) -> SyncOutcome {
    let mut outcome = SyncOutcome {
        addr: addr.to_string(),
        peer_id: String::new(),
        rtt_ms: 0,
        groups_pulled: 0,
        msgs_pulled: 0,
        msgs_pushed: 0,
        ok: false,
        error: None,
        pages: 0,
        conflicts: 0,
        skipped: false,
    };
    // 交互/手动同步容忍 15 秒握手；后台安静同步只等 1.5 秒，快速跳过离线好友
    let connect_timeout_ms = if verbose { 15_000 } else { 1_500 };
    let Ok(mut sess) = link::dial_timeout(addr, id, connect_timeout_ms) else {
        outcome.error = Some("连接失败".into());
        if verbose { store.log("warn", "probe_failed", addr); }
        return outcome;
    };
    outcome.rtt_ms = sess.peer.rtt_ms;
    outcome.peer_id = sess.peer.peer_id.clone();
    let _ = store.upsert_contact(&sess.peer.peer_id, &hex::encode(&sess.peer.public_key), addr, None);
    let _ = store.upsert_public_key(&hex::encode(&sess.peer.public_key), &sess.peer.peer_id, None);
    if verbose { store.log("info", "online_probe", &format!("{addr} rtt={}ms", sess.peer.rtt_ms)); }

    let net_ver = store.groups().iter().map(|g| g.version).max().unwrap_or(0);
    let _ = sess.send_value(&frame("heartbeat", crate::proto::heartbeat(net_ver, true)));

    // ---- 拉取（分页）----
    let mut offer = build_offer(store, &sess.peer.peer_id);
    let mut pages = 0usize;
    loop {
        let _ = sess.send_value(&frame("sync_req", serde_json::to_value(&offer).unwrap_or(serde_json::Value::Null)));
        let mut got: Option<SyncData> = None;
        for _ in 0..8 {
            let Ok(v) = sess.recv_value(20) else { break };
            match frame_kind(&v) {
                Some("sync_resp") => {
                    if let Some(p) = frame_payload(&v) {
                        got = serde_json::from_value::<SyncData>(p.clone()).ok();
                    }
                    break;
                }
                Some("msg") => {
                    // 离线托管投递：对方连着时顺手塞给我的消息
                    if let Some(p) = frame_payload(&v) {
                        accept_pushed_msg(id, store, &p);
                    }
                }
                Some("sync_req") => {
                    // 对方也在要数据：按它给的游标回一包，别让它干等
                    if let Some(p) = frame_payload(&v) {
                        if let Ok(other) = serde_json::from_value::<SyncOffer>(p.clone()) {
                            let reply = collect(store, &other, PAGE, &id.peer_id(), &sess.peer.peer_id);
                            let _ = sess.send_value(&frame("sync_resp", serde_json::to_value(&reply).unwrap_or(serde_json::Value::Null)));
                        }
                    }
                }
                _ => {}
            }
        }
        let Some(data) = got else { break };
        let (g, ins, rep) = apply(store, &data, id, addr);
        outcome.groups_pulled += g;
        outcome.msgs_pulled += ins;
        outcome.conflicts += rep;
        pages += 1;
        outcome.pages = pages;
        if !data.has_more || pages >= MAX_PAGES {
            break;
        }
        for m in &data.messages {
            let local_conv = if m.body.conv.starts_with("g-") {
                m.body.conv.clone()
            } else if m.sender == id.peer_id() {
                m.body.conv.clone() // 自己发出的私聊：body.conv 就是对方 peer_id
            } else {
                m.sender.clone() // 对方发来的私聊：本地会话键是发送者
            };
            if let Some(cur) = offer.msg_cursors.iter_mut().find(|c| c.conv == local_conv) {
                if let Some(h) = &m.hlc {
                    cur.hlc = h.clone();
                    cur.seq = m.seq;
                }
            }
        }
    }

    // ---- 推送（分页，按 peer_sync_state 增量）----
    let peer_id = sess.peer.peer_id.clone();
    let mut push_pages = 0usize;
    let mut repaired_once = false;
    let mut first_round = true;
    loop {
        let data = collect_for_push(store, &peer_id, PAGE);
        let n = data.messages.len();
        // 第一轮即使没有增量也要发一次：靠附带的摘要让对方告诉我「哪几条对不上」，
        // 否则「无新消息」时永远不会触发对账，被改坏的库就永远修不回来。
        if n == 0 && !first_round {
            break;
        }
        first_round = false;
        let _ = sess.send_value(&frame("sync_push", serde_json::to_value(&data).unwrap_or(serde_json::Value::Null)));
        let mut need: Vec<String> = Vec::new();
        match sess.recv_value(20) {
            Ok(v) if frame_kind(&v) == Some("sync_ack") => {
                let ack_ok = v.get("p").and_then(|p| p.get("ok")).and_then(|x| x.as_bool()).unwrap_or(true);
                if !ack_ok {
                    break;
                }
                need = v
                    .get("p")
                    .and_then(|p| p.get("need"))
                    .and_then(|x| x.as_array())
                    .map(|a| a.iter().filter_map(|s| s.as_str().map(|q| q.to_string())).collect())
                    .unwrap_or_default();
                // 只有对方确认收到后才推进游标并把「待同步」标成已送达；
                // 否则连接中断会永远跳过这批离线消息。
                for m in &data.messages {
                    let hlc = m.hlc.clone().unwrap_or_default();
                    let conv_key = store.message_conv(&m.uuid).unwrap_or_else(|| m.body.conv.clone());
                    store.set_peer_cursor(&peer_id, &conv_key, m.seq, &hlc);
                    if m.sender == id.peer_id() {
                        let _ = store.set_state(&m.uuid, MsgState::Delivered.as_str());
                    }
                }
            }
            _ => break,
        }
        // 对方说这几条跟我对不上 → 从我这里补发一次（最多一轮，防来回）
        if !need.is_empty() && !repaired_once {
            repaired_once = true;
            let mut fix = Vec::new();
            for uuid in &need {
                if let Some((body, sig, sender, sender_public, seq, ts, hlc)) = store.message_full(uuid) {
                    if let Ok(b) = serde_json::from_str::<crate::proto::MessageBody>(&body) {
                        fix.push(SignedMessage { uuid: uuid.clone(), seq, ts, sender, sender_public, body: b, signature: sig, hlc: Some(hlc), pow: crate::pow::PowStamp::from_db(&store.message_pow(uuid)) });
                    }
                }
            }
            if !fix.is_empty() {
                let n2 = fix.len();
                let patch = SyncData { groups: vec![], messages: fix, has_more: false, recent: Vec::new() };
                let _ = sess.send_value(&frame("sync_push", serde_json::to_value(&patch).unwrap_or(serde_json::Value::Null)));
                let _ = sess.recv_value(20);
                outcome.msgs_pushed += n2;
                store.log("info", "sync_repair", &format!("补发 {n2} 条给 {peer_id}"));
            }
        }
        outcome.msgs_pushed += n;
        push_pages += 1;
        if !data.has_more || push_pages >= MAX_PAGES {
            break;
        }
    }
    outcome.pages += push_pages;
    // 收尾：可能还有在途的离线托管消息
    for _ in 0..3 {
        match sess.recv_value(1) {
            Ok(v) if frame_kind(&v) == Some("msg") => {
                if let Some(p) = frame_payload(&v) { accept_pushed_msg(id, store, &p); }
            }
            _ => break,
        }
    }
    outcome.ok = true;
    outcome
}


/// 收消息先看本地通讯录里存的「对方公钥」：必须用我自己的私钥才能解封，解出来不一致就拒收
fn sender_key_ok(id: &Identity, store: &Store, msg: &SignedMessage) -> bool {
    let sealed = store.contact_pub_sealed(&msg.sender);
    if sealed.is_empty() {
        return true; // 陌生人（如加群请求）沿用手里的公钥验签
    }
    match id.self_open(&sealed) {
        Some(pk) => pk == msg.sender_public,
        None => false,
    }
}

/// 拨号方在同步握手期间收到的「离线托管」消息：同样要验 PoW 与签名再入库

/// 入站文本消息的格式/算法头校验（P0 安全整改）：
/// - 拒绝旧版简易棘轮 qr1: 密文；
/// - 群文本必须带 qe1: 版本头且能用群密钥通过 AEAD 校验；
/// - 单聊文本必须带 qdr1: 版本头（明文一律拒绝）；
/// 非 text 类型（file 等）不在此校验范围。
pub(crate) fn check_incoming_shape(store: &Store, body: &crate::proto::MessageBody) -> Result<(), &'static str> {
    let kind = if body.kind.is_empty() { "text" } else { body.kind.as_str() };
    if kind != "text" {
        return Ok(());
    }
    if body.text.starts_with("qr1:") {
        return Err("legacy_ratchet_rejected");
    }
    if body.conv.starts_with("g-") {
        let key = store.group_content_key(&body.conv);
        if key.len() != 64 {
            return Err("group_key_missing");
        }
        return match crate::simplex::decrypt_group_text(&key, &body.conv, &body.text) {
            Some(_) => Ok(()),
            None => Err("group_decrypt_failed"),
        };
    }
    if !body.text.starts_with(crate::doubleratchet::PREFIX) {
        return Err("plaintext_rejected");
    }
    Ok(())
}

/// 收到单聊 Double Ratchet 密文时校验算法头、推进棘轮状态并缓存明文
///（不能等展示时再解密：否则先发后收会导致发送方状态先被初始化成发起方，收件时解不开）。
/// 解密失败（被篡改 / 缺密钥 / 重放错位）返回 Err，由调用方丢弃该消息并记安全告警。
pub(crate) fn check_incoming_body(id: &Identity, store: &Store, sender: &str, uuid: &str, body: &crate::proto::MessageBody) -> Result<(), &'static str> {
    check_incoming_shape(store, body)?;
    let kind = if body.kind.is_empty() { "text" } else { body.kind.as_str() };
    if kind != "text" || body.conv.starts_with("g-") {
        return Ok(());
    }
    // 已解密过的重复投递（签名与幂等校验已通过）直接放行
    if store.plain_cache_get(id, uuid).is_some() {
        return Ok(());
    }
    match crate::doubleratchet::decrypt_message(store, id, sender, &body.text) {
        Some(p) => {
            store.plain_cache_put(id, uuid, &p);
            Ok(())
        }
        None => Err("decrypt_failed"),
    }
}

pub(crate) fn accept_pushed_msg(id: &Identity, store: &Store, p: &serde_json::Value) {
    let Ok(msg) = serde_json::from_value::<SignedMessage>(p.clone()) else { return };
    if !sender_key_ok(id, store, &msg) {
        store.log("warn", "sender_pub_mismatch", &format!("{}", msg.sender));
        return;
    }
    if store.is_revoked(&msg.sender_public) {
        store.log("warn", "revoked_key", &msg.sender_public);
        return;
    }
    let need_bits = crate::pow::required_bits();
    if need_bits > 0 && !msg.verify_pow(need_bits) {
        store.log("warn", "pow_fail", &format!("uuid={} from={}", msg.uuid, msg.sender));
        return;
    }
    if !msg.verify() {
        store.log("error", "sig_fail", &format!("uuid={} from={}", msg.uuid, msg.sender));
        return;
    }
    let store_conv = if !msg.body.conv.starts_with("g-") && msg.body.conv == id.peer_id() { msg.sender.clone() } else { msg.body.conv.clone() };
    if let Err(why) = check_incoming_body(id, store, &msg.sender, &msg.uuid, &msg.body) {
        store.log("warn", why, &format!("offline uuid={} from={}", msg.uuid, msg.sender));
        return;
    }
    let body = serde_json::to_string(&msg.body).unwrap_or_default();
    let _ = store.merge_message(
        &msg.uuid, &store_conv, &msg.sender, &msg.sender_public, msg.seq, &msg.body.kind,
        &body, &msg.signature, MsgState::Delivered.as_str(), msg.hlc.as_deref(), Some(msg.ts),
    );
    if let Some(p) = &msg.pow {
        store.set_message_pow(&msg.uuid, &p.to_db());
    }
    store.log("info", "offline_delivered", &format!("uuid={} conv={}", msg.uuid, msg.body.conv));
}

/// 只同步一组「已确认可达」的地址，供界面手动触发
pub fn sync_addresses(id: &Identity, store: &Store, addrs: &[String]) -> Vec<SyncOutcome> {
    startup_sync(id, store, addrs)
}

/// 服务端会话处理：接收心跳 / 消息 / 撤回 / 同步请求
fn log_peer_edge_throttled(store: &Store, kind: &str, peer_id: &str, detail: &str) {
    // 自动同步与界面在线探测会周期性连入连出，同一节点 5 分钟内只记一条 peer_in/peer_out，避免日志表被刷爆
    static LAST: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>>> =
        std::sync::OnceLock::new();
    let now = std::time::Instant::now();
    let key = format!("{kind}:{peer_id}");
    let should_log = {
        let mut map = LAST
            .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match map.get(&key) {
            Some(t) if now.duration_since(*t) < std::time::Duration::from_secs(300) => false,
            _ => {
                map.insert(key, now);
                true
            }
        }
    };
    if should_log {
        store.log("info", kind, detail);
    }
}

pub fn serve_session(mut session: Session, id: &Identity, store: &Store) {
    let peer = session.peer.clone();
    let home = crate::default_home();
    let mut incoming: std::collections::HashMap<String, crate::file::Incoming> = std::collections::HashMap::new();
    log_peer_edge_throttled(store, "peer_in", &peer.peer_id, &format!("{} {} rtt={}ms", peer.peer_id, peer.addr, peer.rtt_ms));
    let _ = store.upsert_contact_soft(&peer.peer_id, &hex::encode(&peer.public_key), &peer.addr, None);
    // 注意：节点列表不能一连接就抢在对方等待的应答（ack/file_ready/call_accept）前面发送，
    // 否则对端会把 node_list 当成自己请求的应答。改为收到第一次 heartbeat 后再发。
    let mut node_list_sent = false;
    // 离线托管投递（借鉴 Cwtch）：把中继托我保管的、发给眼前这个 peer 的信封交给他
    {
        let archived = store.offline_take(&peer.peer_id);
        for sealed in archived {
            if let Ok(mv) = serde_json::from_str::<serde_json::Value>(&sealed) {
                if session.send_value(&frame("msg", mv)).is_err() {
                    break;
                }
                store.log("info", "offline_delivered", &format!("to={}", peer.peer_id));
            }
        }
    }
    let mut call_player: Option<(std::process::Child, Option<std::sync::mpsc::Receiver<String>>, String)> = None;
    let mut share_server = crate::folder::ShareServer::default();
    loop {
        let v = match session.recv_value(120) {
            Ok(v) => v,
            Err(_) => break,
        };
        match frame_kind(&v) {
            Some("heartbeat") => {
                // presence：只认 2 分钟内的心跳，旧心跳重放不能给人续命
                let ts = frame_payload(&v).and_then(|p| p.get("ts")).and_then(|x| x.as_i64()).unwrap_or(0);
                if ts > 0 && (crate::now() - ts).abs() <= 120 {
                    store.set_last_seen(&peer.peer_id, ts);
                }
                let net_ver = store.groups().iter().map(|g| g.version).max().unwrap_or(0);
                let _ = session.send_value(&frame("heartbeat_ack", crate::proto::heartbeat(net_ver, true)));
                if !node_list_sent {
                    node_list_sent = true;
                    send_node_list(&mut session, id, store);
                }
            }
            Some("share_req") | Some("share_chunk") | Some("share_done") => {
                crate::folder::handle_server_frame(&mut session, store, &home, &peer.peer_id, &v, &mut share_server);
            }
            Some("relay_batch") => {
                crate::relay::handle_frame(store, &v, &id.peer_id());
            }
            Some("node_list") => {
                handle_node_list(&v, &session.peer, id, &home);
            }
            Some("msg") => {
                let Some(p) = frame_payload(&v) else { continue };
                let Ok(msg) = serde_json::from_value::<SignedMessage>(p.clone()) else { continue };
                if !sender_key_ok(id, store, &msg) {
                    store.log("warn", "sender_pub_mismatch", &format!("from={}", msg.sender));
                    let _ = session.send_value(&frame("sig_fail", json!({"uuid": msg.uuid, "reason": "sender_pub_mismatch"})));
                    continue;
                }
                if store.is_revoked(&msg.sender_public) {
                    store.log("warn", "revoked_key", &msg.sender_public);
                    let _ = session.send_value(&frame("sig_fail", json!({"uuid": msg.uuid, "reason": "key_revoked"})));
                    continue;
                }
                // 先验工作量证明（一次 SHA-256），再付昂贵的 ML-DSA-87 验签
                let need_bits = crate::pow::required_bits();
                if need_bits > 0 && !msg.verify_pow(need_bits) {
                    store.log("warn", "pow_fail", &format!("uuid={} from={}", msg.uuid, msg.sender));
                    let _ = session.send_value(&frame("pow_fail", json!({"uuid": msg.uuid, "need_bits": need_bits})));
                    continue;
                }
                if !msg.verify() {
                    store.log("error", "sig_fail", &format!("uuid={} from={}", msg.uuid, msg.sender));
                    let _ = session.send_value(&frame("sig_fail", json!({"uuid": msg.uuid, "reason": "bad_signature"})));
                    continue;
                }
                let store_conv = if !msg.body.conv.starts_with("g-") && msg.body.conv == id.peer_id() { msg.sender.clone() } else { msg.body.conv.clone() };
                if let Err(why) = check_incoming_body(id, store, &msg.sender, &msg.uuid, &msg.body) {
                    store.log("warn", why, &format!("uuid={} from={}", msg.uuid, msg.sender));
                    let _ = session.send_value(&frame("sig_fail", json!({"uuid": msg.uuid, "reason": why})));
                    continue;
                }
                let body = serde_json::to_string(&msg.body).unwrap_or_default();
                let merged = store.merge_message(
                    &msg.uuid,
                    &store_conv,
                    &msg.sender,
                    &msg.sender_public,
                    msg.seq,
                    &msg.body.kind,
                    &body,
                    &msg.signature,
                    MsgState::Delivered.as_str(),
                    msg.hlc.as_deref(),
                    Some(msg.ts),
                );
                if let Err(e) = &merged {
                    store.log("error", "merge_fail", &format!("{}: {e}", msg.uuid));
                }
                if let Some(p) = &msg.pow {
                    store.set_message_pow(&msg.uuid, &p.to_db());
                }
                let inserted = matches!(merged, Ok(crate::store::MergeOutcome::Inserted));
                store.add_receipt(&msg.body.conv, &msg.sender, &msg.uuid, "delivered");
                let _ = session.send_value(&frame(
                    "ack",
                    json!({"uuid": msg.uuid, "state": "delivered", "dup": !inserted}),
                ));
            }
            Some("revoke") => {
                let Some(p) = frame_payload(&v) else { continue };
                let uuid = p.get("uuid").and_then(|x| x.as_str()).unwrap_or_default();
                let sig_ok = p.get("signature").and_then(|x| x.as_str()).unwrap_or_default();
                let sender_public = p.get("sender_public").and_then(|x| x.as_str()).unwrap_or_default();
                let msg = crate::crypto::sha256(format!("{uuid}|{sender_public}").as_bytes());
                let sig_bytes = hex::decode(sig_ok).unwrap_or_default();
                let pk = hex::decode(sender_public).unwrap_or_default();
                if crate::identity::verify_bytes(&pk, &msg, &sig_bytes) {
                    let _ = store.mark_revoked(uuid);
                    store.log("info", "revoked", uuid);
                    let _ = session.send_value(&frame("revoke_ack", json!({"uuid": uuid})));
                } else {
                    store.log("warn", "revoke_badsig", uuid);
                }
            }
            Some("edit") => {
                let Some(p) = frame_payload(&v) else { continue };
                let Ok(msg) = serde_json::from_value::<SignedMessage>(p.clone()) else {
                    let _ = session.send_value(&frame("edit_ack", json!({"ok": false})));
                    continue;
                };
                if !msg.verify() {
                    store.log("error", "edit_badsig", &msg.uuid);
                    let _ = session.send_value(&frame("edit_ack", json!({"ok": false, "reason": "bad_signature"})));
                    continue;
                }
                let body_json = serde_json::to_string(&msg.body).unwrap_or_default();
                let ok = store.replace_body(&msg.uuid, &body_json, &msg.signature);
                if ok {
                    store.add_receipt(&msg.body.conv, &msg.sender, &msg.uuid, "edited");
                    store.log("info", "edit_ok", &msg.uuid);
                }
                let _ = session.send_value(&frame("edit_ack", json!({"ok": ok, "uuid": msg.uuid})));
            }
            Some("font_get") => {
                // 对方显示我发的消息时缺这个字体：把本机导入的字体文件发过去（对方保存到自己的字体目录）
                let Some(p) = frame_payload(&v) else { continue };
                let fid: String = p
                    .get("id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .take(24)
                    .collect();
                let dir = home.join("fonts");
                let mut done = false;
                if !fid.is_empty() {
                    if let Ok(txt) = std::fs::read_to_string(dir.join(format!("{fid}.json"))) {
                        if let Ok(m) = serde_json::from_str::<serde_json::Value>(&txt) {
                            let ext = m.get("ext").and_then(|x| x.as_str()).unwrap_or("ttf").to_ascii_lowercase();
                            let ext = if ["ttf", "otf", "woff", "woff2"].contains(&ext.as_str()) { ext } else { "ttf".into() };
                            if let Ok(bytes) = std::fs::read(dir.join(format!("{fid}.{ext}"))) {
                                let _ = session.send_value(&frame(
                                    "font_data",
                                    json!({
                                        "ok": true, "id": fid, "ext": ext,
                                        "name": m.get("name").cloned().unwrap_or(json!("导入字体")),
                                        "data": crate::file::b64_encode(&bytes)
                                    }),
                                ));
                                done = true;
                                store.log("info", "font_served", &format!("{fid} {}KB", bytes.len() / 1024));
                            }
                        }
                    }
                }
                if !done {
                    let _ = session.send_value(&frame("font_data", json!({"ok": false, "id": fid, "reason": "not_found"})));
                }
            }
            Some("bubble_set") => {
                // 3.3.1 对方换了这个会话的气泡皮肤：记下来；图片版没有就顺手向他要一份
                let Some(p) = frame_payload(&v) else { continue };
                let conv_raw = p.get("conv").and_then(|x| x.as_str()).unwrap_or("").to_string();
                // 单聊里对方存的 conv 是他眼中的「我」，换成我眼中的「他」
                let conv = if conv_raw.starts_with("g-") || conv_raw.is_empty() { conv_raw } else { peer.peer_id.clone() };
                let kind = p.get("kind").and_then(|x| x.as_str()).unwrap_or("default").to_string();
                let bid: String = p.get("id").and_then(|x| x.as_str()).unwrap_or("")
                    .chars().filter(|c| c.is_ascii_alphanumeric()).take(32).collect();
                if conv.is_empty() {
                    continue;
                }
                let mut keep = json!({"conv": conv, "kind": kind, "id": bid});
                if kind == "image" {
                    let ext = p.get("ext").and_then(|x| x.as_str()).unwrap_or("jpg").to_string();
                    keep["ext"] = json!(ext);
                    let have = home.join("bubbles").join(format!("{bid}.json")).is_file();
                    if !bid.is_empty() && !have {
                        let _ = session.send_value(&frame("bubble_get", json!({"id": bid})));
                    }
                }
                store.config_set(&format!("bubble:{conv}"), &keep.to_string()).ok();
                store.log("info", "bubble_peer_set", &format!("{conv} {kind}"));
            }
            Some("bubble_get") => {
                let Some(p) = frame_payload(&v) else { continue };
                let bid: String = p.get("id").and_then(|x| x.as_str()).unwrap_or("")
                    .chars().filter(|c| c.is_ascii_alphanumeric()).take(32).collect();
                let dir = home.join("bubbles");
                let mut done = false;
                if !bid.is_empty() {
                    if let Ok(txt) = std::fs::read_to_string(dir.join(format!("{bid}.json"))) {
                        if let Ok(m) = serde_json::from_str::<serde_json::Value>(&txt) {
                            let ext = m.get("ext").and_then(|x| x.as_str()).unwrap_or("jpg").to_ascii_lowercase();
                            let ext = if ["png", "jpg", "jpeg", "webp", "gif"].contains(&ext.as_str()) { ext } else { "jpg".into() };
                            if let Ok(bytes) = std::fs::read(dir.join(format!("{bid}.{ext}"))) {
                                let _ = session.send_value(&frame("bubble_data", json!({
                                    "ok": true, "id": bid, "ext": ext,
                                    "data": crate::file::b64_encode(&bytes)
                                })));
                                done = true;
                            }
                        }
                    }
                }
                if !done {
                    let _ = session.send_value(&frame("bubble_data", json!({"ok": false, "id": bid, "reason": "not_found"})));
                }
            }
            Some("bubble_data") => {
                let Some(p) = frame_payload(&v) else { continue };
                if !p.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                    continue;
                }
                let bid: String = p.get("id").and_then(|x| x.as_str()).unwrap_or("")
                    .chars().filter(|c| c.is_ascii_alphanumeric()).take(32).collect();
                let ext = p.get("ext").and_then(|x| x.as_str()).unwrap_or("jpg").to_ascii_lowercase();
                let ext = if ["png", "jpg", "jpeg", "webp", "gif"].contains(&ext.as_str()) { ext } else { "jpg".into() };
                let Some(bytes) = p.get("data").and_then(|x| x.as_str()).and_then(crate::file::b64_decode) else { continue };
                let dir = home.join("bubbles");
                if bid.is_empty() || std::fs::create_dir_all(&dir).is_err() { continue; }
                if std::fs::write(dir.join(format!("{bid}.{ext}")), &bytes).is_err() { continue; }
                let meta = json!({"id": bid, "ext": ext, "size": bytes.len(), "ts": crate::now(), "from": peer.peer_id});
                let _ = std::fs::write(dir.join(format!("{bid}.json")), meta.to_string());
                store.log("info", "bubble_recv", &format!("{bid} {}KB", bytes.len() / 1024));
            }
            Some("moment_new") => {
                // 好友发了新动态：收下来，远端拉过的图片文字都在条目里
                let Some(p) = frame_payload(&v) else { continue };
                let Some(item) = p.get("item").cloned().and_then(|x| serde_json::from_value::<crate::moments::Moment>(x).ok()) else { continue };
                match crate::moments::merge(&home, vec![item.clone()]) {
                    Ok(n) => store.log("info", "moment_recv", &format!("{} new={n}", item.id)),
                    Err(e) => store.log("warn", "moment_recv_fail", &e),
                }
            }
            Some("moment_like") => {
                let Some(p) = frame_payload(&v) else { continue };
                let mid = p.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                let likes: Vec<String> = p.get("likes").cloned()
                    .and_then(|x| serde_json::from_value(x).ok()).unwrap_or_default();
                if mid.is_empty() { continue; }
                let patch = crate::moments::Moment { id: mid, likes, ..Default::default() };
                let _ = crate::moments::merge(&home, vec![patch]);
            }
            Some("moment_del") => {
                let Some(p) = frame_payload(&v) else { continue };
                let mid = p.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                if mid.is_empty() { continue; }
                let patch = crate::moments::Moment { id: mid, deleted: true, ..Default::default() };
                let _ = crate::moments::merge(&home, vec![patch]);
            }
            Some("moments_get") => {
                // 好友来同步动态：把未删除的动态整包给他（含文字与内联图片）
                let items = crate::moments::feed(&home);
                let _ = session.send_value(&frame("moments_data", json!({"items": items})));
            }
            Some("moments_data") => {
                let Some(p) = frame_payload(&v) else { continue };
                let items: Vec<crate::moments::Moment> = p.get("items").cloned()
                    .and_then(|x| serde_json::from_value(x).ok()).unwrap_or_default();
                match crate::moments::merge(&home, items) {
                    Ok(n) => store.log("info", "moments_merged", &format!("new={n}")),
                    Err(e) => store.log("warn", "moments_merge_fail", &e),
                }
            }
            Some("file_meta") => {
                let Some(p) = frame_payload(&v) else { continue };
                let Ok(meta) = serde_json::from_value::<crate::file::FileMeta>(p.clone()) else {
                    let _ = session.send_value(&frame("file_reject", json!({"reason": "bad_meta"})));
                    continue;
                };
                if !meta.verify() {
                    store.log("error", "file_meta_badsig", &meta.uuid);
                    let _ = session.send_value(&frame("file_reject", json!({"reason": "bad_signature"})));
                    continue;
                }
                if store.is_revoked(&meta.sender_public) {
                    let _ = session.send_value(&frame("file_reject", json!({"reason": "key_revoked"})));
                    continue;
                }
                if meta.expired() {
                    let _ = session.send_value(&frame("file_reject", json!({"reason": "expired"})));
                    continue;
                }
                // 发送方填的 conv 是「收件人自己的 peer_id」（发送方会话键），
                // 接收方本地会话键应是「对方 peer_id」，否则收到的文件消息只落盘不进会话。
                let mut meta = meta;
                if meta.conv == id.peer_id() {
                    meta.conv = peer.peer_id.clone();
                } else if store.groups().iter().any(|g| g.id == meta.conv) {
                    // 群文件/群媒体：确认发送者确实是本群成员，否则拒收
                    let is_member = store
                        .members(&meta.conv)
                        .iter()
                        .any(|m| m.peer_id == meta.sender);
                    if !is_member {
                        store.log("warn", "group_file_nonmember", &format!("{} {} {}", meta.conv, meta.sender, meta.name));
                        let _ = session.send_value(&frame("file_reject", json!({"reason": "not_group_member"})));
                        continue;
                    }
                }
                store.log("info", "file_meta_ok", &format!("{} {}B chunks={}", meta.name, meta.size, meta.chunks));
                // 先看有没有上次没传完的分片，有就接着收
                let mut inc = match crate::file::Incoming::resume(store, &home, &meta.uuid) {
                    Some(prev) if prev.meta().map(|m| m.sha256 == meta.sha256).unwrap_or(false) => prev,
                    _ => crate::file::Incoming::new(meta.clone()),
                };
                let have = inc.have();
                if !have.is_empty() {
                    store.log("info", "file_resume_recv", &format!("{} 已有 {} 片", meta.uuid, have.len()));
                }
                inc.persist(store, &meta);
                incoming.insert(meta.uuid.clone(), inc);
                let _ = session.send_value(&frame("file_ready", json!({"ok": true, "have": have})));
            }
            Some("file_chunk") => {
                let Some(p) = frame_payload(&v) else { continue };
                let uuid = p.get("uuid").and_then(|x| x.as_str()).unwrap_or_default().to_string();
                let index = p.get("index").and_then(|x| x.as_u64()).unwrap_or(0);
                let Some(b64) = p.get("data").and_then(|x| x.as_str()) else { continue };
                let Some(bytes) = crate::file::b64_decode(b64) else {
                    let _ = session.send_value(&frame("file_chunk_ack", json!({"index": index, "ok": false})));
                    continue;
                };
                if let Some(inc) = incoming.get_mut(&uuid) {
                    inc.put(index, bytes.clone());
                    // 分片立刻落盘，进程被杀也能续传
                    if let Some(meta) = inc.meta().cloned() {
                        let path = crate::file::chunk_path_in(&home, &uuid, index);
                        if let Some(dir) = path.parent() {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        let _ = std::fs::write(&path, &bytes);
                        inc.persist(store, &meta);
                    }
                    let _ = session.send_value(&frame("file_chunk_ack", json!({"index": index, "ok": true})));
                } else {
                    let _ = session.send_value(&frame("file_chunk_ack", json!({"index": index, "ok": false})));
                }
            }
            Some("file_done") => {
                let Some(p) = frame_payload(&v) else { continue };
                let uuid = p.get("uuid").and_then(|x| x.as_str()).unwrap_or_default().to_string();
                let Some(inc) = incoming.remove(&uuid) else { continue };
                let Some(meta) = inc.meta().cloned() else { continue };
                if !inc.complete() {
                    let missing = inc.missing();
                    store.log("warn", "file_incomplete", &format!("{uuid} missing={:?}", missing));
                    let _ = session.send_value(&frame("file_ack", json!({"state": "waiting_file", "missing": missing})));
                    incoming.insert(uuid, inc);
                    continue;
                }
                // 接收端「只预览 / 保存到本机」：发送方标记 preview_only 或本机默认只预览时，
                // 文件落到 files/preview/（不算进文件库），用户点「保存到本地」再搬过去
                let preview = meta.preview_only
                    || store.config_get("recv_file_preview_default").map(|x| x == "1" || x == "true").unwrap_or(false);
                match inc.finish_with(&home, preview) {
                    Ok((path, ok)) => {
                        crate::file::record_received(store, &meta, &path, ok);
                        // 传完就清掉续传现场，避免占着分片
                        store.drop_transfer(&meta.uuid);
                        let _ = std::fs::remove_dir_all(crate::file::chunk_dir(&home, &meta.uuid));
                        let _ = session.send_value(&frame("file_ack", json!({
                            "state": if ok { "delivered" } else { "hash_mismatch" },
                            "path": path.to_string_lossy(),
                            "preview": preview
                        })));
                    }
                    Err(e) => {
                        store.log("error", "file_finish_fail", &format!("{uuid}: {e}"));
                        let _ = session.send_value(&frame("file_ack", json!({"state": "failed", "error": e})));
                    }
                }
            }
            Some("invite_hello") => {
                // 对方拿一次性邀请码加我：验码 → 一次性用掉 → 记好友并回我的信息
                let Some(p) = frame_payload(&v) else { continue };
                let token = p.get("token").and_then(|x| x.as_str()).unwrap_or("");
                if !store.consume_invite(token) {
                    let _ = session.send_value(&frame("invite_ack", json!({"ok": false, "error": "邀请码无效或已过期"})));
                    continue;
                }
                let name = p.get("name").and_then(|x| x.as_str()).unwrap_or("");
                let addr = p.get("addr_hint").and_then(|x| x.as_str()).filter(|a| !a.is_empty())
                    .map(|a| a.to_string()).unwrap_or_else(|| peer.addr.clone());
                let pub_hex = hex::encode(&peer.public_key);
                let display = if name.is_empty() { peer.peer_id.chars().take(8).collect() } else { name.to_string() };
                let want_fp = p.get("fp").and_then(|x| x.as_str()).unwrap_or("");
                let real_fp = crate::identity::fingerprint_of(&pub_hex);
                if !want_fp.is_empty() && norm_fp(want_fp) != norm_fp(&real_fp) {
                    let _ = session.send_value(&frame("invite_ack", json!({"ok": false, "error": "指纹不一致"})));
                    continue;
                }
                let _ = store.upsert_contact(&peer.peer_id, &pub_hex, &addr, Some(&display));
                store.set_contact_pub_sealed(&peer.peer_id, &id.self_seal(&pub_hex));
                let _ = store.upsert_public_key(&pub_hex, &peer.peer_id, Some(&display));
                if !want_fp.is_empty() { store.mark_contact_verified(&peer.peer_id); }
                if let Some(wp) = p.get("wp").and_then(|x| x.as_str()) {
                    if !wp.is_empty() { store.set_contact_wrap_pub(&peer.peer_id, wp); }
                }
                if let Some(av) = p.get("avatar").and_then(|x| x.as_str()) {
                    crate::profile::store_remote_avatar(store, &home, &peer.peer_id, av);
                }
                store.log("info", "invite_accepted", &format!("{} ({})", display, peer.peer_id));
                let _ = session.send_value(&frame("invite_ack", json!({
                    "ok": true, "peer_id": id.peer_id(),
                    "name": store.config_get("nickname").unwrap_or_else(|| "我".into()),
                    "fp": id.fingerprint(), "wp": crate::simplex::wrap_public_hex(id),
                    "avatar": crate::profile::avatar_b64(&home, None).unwrap_or_default()
                })));
            }
            Some("call_open") => {
                // 语音/视频/看屏/摄像头通话：对方采好的媒体流走这条已加密会话过来，本端起外部播放器接流
                // （默认 ffplay 全屏，可用设置 call_player 或环境变量 FXQE_CALL_PLAYER 覆盖）
                let media = frame_payload(&v).and_then(|p| p.get("media")).and_then(|x| x.as_str()).unwrap_or("audio");
                let note = frame_payload(&v).and_then(|p| p.get("note")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let cmd = store
                    .config_get("call_player")
                    .filter(|c| !c.trim().is_empty())
                    .unwrap_or_else(|| crate::call::default_player(media));
                if let Err(e) = crate::call::check_cmd(&cmd) {
                    store.log("error", "call_player_missing", &e);
                    let _ = session.send_value(&frame("call_accept", json!({"ok": false, "error": e})));
                } else {
                    match crate::call::spawn_proc(&cmd, true, false) {
                        Some(proc) => {
                            let pid = proc.child.id();
                            call_player = Some((proc.child, proc.err, media.to_string()));
                            crate::call::set_status(true, media, "recv", &peer.peer_id, "");
                            crate::call::set_pid(pid);
                            crate::call::set_peer_addr(&peer.addr);
                            store.log("info", "call_start", &format!("from={} media={media} note={note} player={cmd}", peer.peer_id));
                            let _ = session.send_value(&frame("call_accept", json!({"ok": true, "media": media})));
                        }
                        None => {
                            let e = format!("外部播放器启动失败：{cmd}");
                            crate::call::set_status(false, media, "recv", &peer.peer_id, &e);
                            let _ = session.send_value(&frame("call_accept", json!({"ok": false, "error": e})));
                        }
                    }
                }
            }
            Some("call_chunk") => {
                if let Some(p) = frame_payload(&v) {
                    if let Some(hexd) = p.get("d").and_then(|x| x.as_str()) {
                        if let (Some((child, errrx, cmedia)), Ok(bytes)) = (call_player.as_mut(), hex::decode(hexd)) {
                            let media = cmedia.clone();
                            let mut dead = false;
                            if let Some(stdin) = child.stdin.as_mut() {
                                use std::io::Write;
                                // 播放器提前退出（用户关窗/ffplay 读不了流）时不再写，并把播放器的报错回传
                                if stdin.write_all(&bytes).is_err() || stdin.flush().is_err() { dead = true; }
                            }
                            if dead {
                                let why = errrx.as_ref().and_then(|r| r.try_recv().ok()).unwrap_or_default();
                                if let Some((mut c, _, _)) = call_player.take() {
                                    crate::call::kill_tree(c.id());
                                    let _ = c.wait();
                                }
                                let m = if why.is_empty() { "播放器已退出（对方或本机中断）".to_string() } else { format!("播放器退出：{why}") };
                                crate::call::set_status(false, &media, "recv", &peer.peer_id, &m);
                                store.log("error", "call_player_exit", &m);
                                let _ = session.send_value(&frame("call_end", json!({"by": "player_error", "error": m})));
                            }
                        }
                    }
                }
            }
            Some("call_end") => {
                if let Some((mut child, _, _)) = call_player.take() {
                    child.stdin.take();
                    crate::call::kill_tree(child.id());
                    let _ = child.wait();
                }
                let by = frame_payload(&v).and_then(|p| p.get("by")).and_then(|x| x.as_str()).unwrap_or("peer");
                let perr = frame_payload(&v).and_then(|p| p.get("error")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let msg = if by == "error" && !perr.is_empty() { format!("对端采集失败：{perr}") } else if by == "peer" { "对方已挂断".to_string() } else { String::new() };
                crate::call::set_status(false, "", "recv", &peer.peer_id, &msg);
                store.log("info", "call_end", &format!("from={} by={by}", peer.peer_id));
                let _ = session.send_value(&frame("call_end_ack", json!({"ok": true})));
            }
            Some("game_invite") => {
                // 好友点「一起玩游戏」：双方进入联机模式；局域网自动组网信息此前已随握手保存
                let target = frame_payload(&v).and_then(|p| p.get("peer")).and_then(|x| x.as_str()).unwrap_or("");
                let _ = crate::gamelan::set_active(store, true, if target.is_empty() { &peer.peer_id } else { target });
                store.log("info", "game_invite", &format!("from={}", peer.peer_id));
                let _ = session.send_value(&frame("game_ack", json!({
                    "ok": true,
                    "peer": id.peer_id(),
                    "name": store.config_get("nickname").unwrap_or_else(|| "好友".into()),
                })));
            }
            Some("game_ack") => {
                let nm = frame_payload(&v).and_then(|p| p.get("name")).and_then(|x| x.as_str()).unwrap_or("");
                store.log("info", "game_ack", &format!("from={} name={nm}", peer.peer_id));
            }
            Some("lan_rename") => {
                // 好友的虚拟局域网改名：只接受该局域网主人发来的改名，更新本机加密保存的副本
                let Some(p) = frame_payload(&v) else { continue };
                let network = p.get("network").and_then(|x| x.as_str()).unwrap_or("");
                let name = p.get("name").and_then(|x| x.as_str()).unwrap_or("");
                if crate::lan::update_joined_name(store, id, &peer.peer_id, network, name) {
                    store.log("info", "lan_rename", &format!("{} -> {}", peer.peer_id, name));
                    let _ = session.send_value(&frame("lan_rename_ack", json!({"ok": true})));
                }
            }
            Some("lan_joined") => {
                // 对端告诉我：他已加入我的虚拟局域网。必须验证他知道网络密钥（知情证明）才记入成员列表
                let Some(p) = frame_payload(&v) else { continue };
                let network = p.get("network").and_then(|x| x.as_str()).unwrap_or("");
                let proof = p.get("proof").and_then(|x| x.as_str()).unwrap_or("");
                let mut ok = false;
                if let Some(o) = crate::lan::own(store, id) {
                    if network == o.network && proof == crate::lan::join_proof(&o.network, &peer.peer_id, &o.secret) {
                        let nm = p
                            .get("name")
                            .and_then(|x| x.as_str())
                            .filter(|x| !x.is_empty())
                            .map(|x| x.to_string())
                            .unwrap_or_else(|| {
                                store
                                    .contacts()
                                    .ok()
                                    .and_then(|cs| cs.into_iter().find(|c| c.peer_id == peer.peer_id).and_then(|c| c.name))
                                    .unwrap_or_else(|| peer.peer_id.chars().take(8).collect())
                            });
                        ok = crate::lan::add_member(store, &o.network, &peer.peer_id, &nm, crate::now());
                        if ok {
                            store.log("info", "lan_member", &format!("{} 加入了我的虚拟局域网", peer.peer_id));
                        }
                    }
                }
                let _ = session.send_value(&frame("lan_joined_ack", json!({"ok": ok})));
            }
            Some("profile_update") => {
                // 好友主动推送的新昵称 / 新头像（连接已认证，对端身份由 session.peer 确定）
                let Some(p) = frame_payload(&v) else { continue };
                let name = p.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                if !name.is_empty() && name.chars().count() <= 24 {
                    let pub_hex = hex::encode(&peer.public_key);
                    let _ = store.upsert_contact_soft(&peer.peer_id, &pub_hex, &peer.addr, Some(&name));
                    let _ = store.upsert_public_key(&pub_hex, &peer.peer_id, Some(&name));
                }
                if p.get("avatar_clear").and_then(|x| x.as_bool()).unwrap_or(false) {
                    crate::profile::delete_remote_avatar(&home, &peer.peer_id);
                    let _ = store.config_del(&format!("avatar_hash:{}", peer.peer_id));
                } else if let Some(av) = p.get("avatar").and_then(|x| x.as_str()) {
                    if !av.is_empty() {
                        crate::profile::store_remote_avatar(store, &home, &peer.peer_id, av);
                    }
                }
                store.log("info", "profile_update", &format!("{} name={}", peer.peer_id, name));
                let _ = session.send_value(&frame("profile_update_ack", json!({"ok": true})));
            }
            Some("friend_hello") => {
                // 对方主动加我：把他记成好友，并回我的名字
                let Some(p) = frame_payload(&v) else { continue };
                let name = p.get("name").and_then(|x| x.as_str()).unwrap_or("");
                let addr = p
                    .get("addr_hint")
                    .and_then(|x| x.as_str())
                    .filter(|a| !a.is_empty())
                    .map(|a| a.to_string())
                    .unwrap_or_else(|| peer.addr.clone());
                let pub_hex = hex::encode(&peer.public_key);
                let display = if name.is_empty() { peer.peer_id.chars().take(8).collect() } else { name.to_string() };
                // SecureJoin 式互验：hello 里带对方自报的指纹，必须和连接里拿到的公钥算出的指纹一致
                let want_fp = p.get("fp").and_then(|x| x.as_str()).unwrap_or("");
                let real_fp = crate::identity::fingerprint_of(&pub_hex);
                if !want_fp.is_empty() && norm_fp(want_fp) != norm_fp(&real_fp) {
                    store.log("warn", "friend_hello_fp_mismatch", &format!("{} claim={} real={}", peer.peer_id, want_fp, real_fp));
                    let _ = session.send_value(&frame("friend_hello_ack", json!({"ok": false, "reason": "fp_mismatch"})));
                    continue;
                }
                let _ = store.upsert_contact(&peer.peer_id, &pub_hex, &addr, Some(&display));
                store.set_contact_pub_sealed(&peer.peer_id, &id.self_seal(&pub_hex));
                let _ = store.upsert_public_key(&pub_hex, &peer.peer_id, Some(&display));
                if !want_fp.is_empty() {
                    store.mark_contact_verified(&peer.peer_id);
                }
                // 对方的静态 X448 包裹公钥（SimpleX 式群钥匙按成员包裹要用）
                if let Some(wp) = p.get("wp").and_then(|x| x.as_str()) {
                    if !wp.is_empty() {
                        store.set_contact_wrap_pub(&peer.peer_id, wp);
                    }
                }
                if let Some(av) = p.get("avatar").and_then(|x| x.as_str()) {
                    crate::profile::store_remote_avatar(store, &home, &peer.peer_id, av);
                }
                // 加好友自动交换虚拟局域网：绑定连接对端身份校验后，用「我自己的私钥」加密保存，不回显明文
                let mut joined_net = String::new();
                let mut joined_proof = String::new();
                if let Some(inv) = p.get("lan_invite") {
                    if let Some(j) = crate::lan::accept_invite_from(store, id, inv, &peer.peer_id) {
                        store.log("info", "lan_joined", &format!("{} 的虚拟局域网（已加密保存）", j.owner));
                        joined_net = j.network.clone();
                        joined_proof = crate::lan::join_proof(&j.network, &id.peer_id(), &j.secret);
                    }
                }
                crate::lan::ensure_own(store, id);
                let my_inv = crate::lan::own_invite(store, id);
                store.log("info", "friend_hello", &format!("{} ({})", display, peer.peer_id));
                let _ = session.send_value(&frame(
                    "friend_hello_ack",
                    json!({"ok": true, "name": store.config_get("nickname").unwrap_or_else(|| "我".into()),
                           "fp": id.fingerprint(), "wp": crate::simplex::wrap_public_hex(id),
                           "avatar": crate::profile::avatar_b64(&home, None).unwrap_or_default(),
                           "lan_invite": my_inv,
                           "lan_joined": joined_net,
                           "lan_joined_proof": joined_proof}),
                ));
                // 3.3.1 好友上线自动同步朋友圈（对方之前发的动态这边也能看到）
                let _ = session.send_value(&frame("moments_get", json!({"since": 0})));
                // 把这个会话里我设过的气泡皮肤补发给刚上线的好友
                if let Some(raw) = store.config_get(&format!("bubble:{}", peer.peer_id)) {
                    if let Ok(mut b) = serde_json::from_str::<serde_json::Value>(&raw) {
                        if b.get("conv").is_none() {
                            b["conv"] = json!(peer.peer_id);
                        }
                        let _ = session.send_value(&frame("bubble_set", b));
                    }
                }
            }
            Some("group_join") => {
                // 有人拿群 ID / 群二维码来加群：验群存在 → 记成成员 → 把签名元数据和成员表发回去
                let Some(p) = frame_payload(&v) else { continue };
                let mut gid = p.get("group").and_then(|x| x.as_str()).unwrap_or("").to_string();
                let want_number = p.get("number").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                let hint_addr = p.get("addr_hint").and_then(|x| x.as_str()).unwrap_or("").to_string();
                let want_name = p.get("name").and_then(|x| x.as_str()).unwrap_or("");
                let mut found = store.groups().into_iter().find(|g| g.id == gid && !gid.is_empty());
                // 群号（QQ 式群账号）加入：按群 ID 没找到时，再按签名元数据里的数字群号查找
                if found.is_none() && !want_number.is_empty() {
                    if let Some(g) = store.groups().into_iter().find(|g| {
                        serde_json::from_str::<crate::group::GroupMeta>(&g.meta_json)
                            .map(|m| m.number == want_number)
                            .unwrap_or(false)
                    }) {
                        gid = g.id.clone();
                        found = Some(g);
                    }
                }
                let Some(g) = found else {
                    let _ = session.send_value(&frame(
                        "group_join_ack",
                        json!({"ok": false, "reason": "no_group", "group": gid}),
                    ));
                    continue;
                };
                let me_owner = serde_json::from_str::<crate::group::GroupMeta>(&g.meta_json)
                    .map(|m| m.owner == id.public_hex())
                    .unwrap_or(false);
                if !me_owner {
                    // 只有在群主这台机器上才真正收人，其他成员只能转告「去找群主」
                    let _ = session.send_value(&frame(
                        "group_join_ack",
                        json!({"ok": false, "reason": "not_owner", "group": gid}),
                    ));
                    continue;
                }
                let pub_hex = hex::encode(&peer.public_key);
                let addr = if hint_addr.is_empty() { peer.addr.clone() } else { hint_addr };
                store.add_member(
                    &gid,
                    &crate::store::MemberRow {
                        peer_id: peer.peer_id.clone(),
                        public_key: pub_hex.clone(),
                        title: if want_name.is_empty() { None } else { Some(want_name.to_string()) },
                        role: "member".into(),
                        addr: Some(addr.clone()),
                    },
                );
                store.upsert_contact_soft(&peer.peer_id, &pub_hex, &addr, None).ok();
                if let Some(wp) = p.get("wp").and_then(|x| x.as_str()) {
                    if !wp.is_empty() {
                        store.set_contact_wrap_pub(&peer.peer_id, wp);
                    }
                }
                // 名册变了：重新给所有拿得到 X448 公钥的成员各包一份群钥匙
                crate::simplex::distribute_group_key(store, id, &gid);
                let wrapped_key = store.group_wrap_for(&gid, &peer.peer_id).unwrap_or_default();
                store.log("info", "group_join", &format!("{gid} <- {}", peer.peer_id));
                let members: Vec<serde_json::Value> = store
                    .members(&gid)
                    .into_iter()
                    .map(|m| {
                        json!({
                            "peer_id": m.peer_id, "public_key": m.public_key,
                            "role": m.role, "title": m.title, "addr": m.addr,
                            "muted": store.member_muted(&gid, &m.peer_id)
                        })
                    })
                    .collect();
                let _ = session.send_value(&frame(
                    "group_join_ack",
                    json!({
                        "ok": true, "group": gid,
                        "meta": json!({"meta": serde_json::from_str::<serde_json::Value>(&g.meta_json).ok(), "signature": g.signature}),
                        "members": members,
                        "wrapped_key": wrapped_key
                    }),
                ));
            }
            Some("group_invite") => {
                // 群主直接把好友拉进群：推送签名群元数据 + 名册 + 给我单独包裹的群密钥
                let Some(p) = frame_payload(&v) else { continue };
                let signed: Option<crate::group::SignedGroupMeta> = p.get("signed").cloned().and_then(|x| serde_json::from_value(x).ok());
                let Some(signed) = signed else {
                    let _ = session.send_value(&frame("group_invite_ack", json!({"ok": false, "reason": "bad_meta"})));
                    continue;
                };
                if !signed.verify() || signed.meta.id.is_empty() {
                    let _ = session.send_value(&frame("group_invite_ack", json!({"ok": false, "reason": "bad_signature"})));
                    continue;
                }
                let meta = signed.meta.clone();
                let gid = meta.id.clone();
                let _ = store.upsert_group(&crate::store::GroupRow {
                    id: gid.clone(), name: Some(meta.name.clone()), owner_pub: meta.owner.clone(),
                    version: meta.version, ts: meta.ts, mode: meta.mode.clone(),
                    meta_json: serde_json::to_string(&meta).unwrap_or_default(), signature: signed.signature.clone(),
                });
                if let Some(wk) = p.get("wrapped_key").and_then(|x| x.as_str()) {
                    if let Some(key) = crate::simplex::unwrap_with(id, wk) {
                        if key.len() == 32 { store.set_group_content_key(&gid, &hex::encode(key)); }
                    }
                }
                if let Some(members) = p.get("members").and_then(|x| x.as_array()) {
                    for m in members {
                        let pid = m.get("peer_id").and_then(|x| x.as_str()).unwrap_or("");
                        if pid.is_empty() { continue; }
                        store.add_member(&gid, &crate::store::MemberRow {
                            peer_id: pid.to_string(),
                            public_key: m.get("public_key").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                            title: m.get("title").and_then(|x| x.as_str()).map(|s| s.to_string()),
                            role: m.get("role").and_then(|x| x.as_str()).unwrap_or("member").to_string(),
                            addr: m.get("addr").and_then(|x| x.as_str()).map(|s| s.to_string()),
                        });
                        if m.get("muted").and_then(|x| x.as_bool()).unwrap_or(false) {
                            store.set_member_muted(&gid, pid, true, 0).ok();
                        }
                    }
                }
                // 让群主记下我的回程地址 / 公钥包裹（如果之前缺失）
                let _ = store.upsert_contact_soft(&peer.peer_id, &hex::encode(&peer.public_key), &peer.addr, None);
                store.log("info", "group_invite", &format!("{gid} <- {}", peer.peer_id));
                let _ = session.send_value(&frame("group_invite_ack", json!({"ok": true, "group": gid})));
            }
            Some("group_update") => {
                let Some(p) = frame_payload(&v) else { continue };
                let Some(signed) = p.get("signed").cloned().and_then(|x| serde_json::from_value::<crate::group::SignedGroupMeta>(x).ok()) else {
                    let _ = session.send_value(&frame("group_update_ack", json!({"ok": false, "reason": "bad_payload"})));
                    continue;
                };
                let signer_public = hex::encode(&peer.public_key);
                let current_signed = store
                    .groups()
                    .into_iter()
                    .find(|x| x.id == signed.meta.id)
                    .and_then(|x| {
                        let meta = serde_json::from_str::<crate::group::GroupMeta>(&x.meta_json).ok()?;
                        Some(crate::group::SignedGroupMeta { meta, signature: x.signature })
                    });
                if !signed.verify_by(&signer_public) {
                    let _ = session.send_value(&frame("group_update_ack", json!({"ok": false, "reason": "bad_signature"})));
                    continue;
                }
                match crate::group::accept_update(current_signed.as_ref(), &signed, &signer_public) {
                    Ok(()) => {
                        let m = &signed.meta;
                        let _ = store.upsert_group(&crate::store::GroupRow {
                            id: m.id.clone(), name: Some(m.name.clone()), owner_pub: m.owner.clone(),
                            version: m.version, ts: m.ts, mode: m.mode.clone(),
                            meta_json: serde_json::to_string(m).unwrap_or_default(),
                            signature: signed.signature.clone(),
                        });
                        // 群主移交后在成员表里同步角色
                        for mem in store.members(&m.id) {
                            if mem.public_key == m.owner && mem.role != "owner" {
                                store.set_member_role(&m.id, &mem.peer_id, "owner").ok();
                            } else if mem.role == "owner" && mem.public_key != m.owner {
                                store.set_member_role(&m.id, &mem.peer_id, "admin").ok();
                            }
                        }
                        store.log("info", "group_update", &format!("{} v{} {}", m.id, m.version, m.name));
                        let _ = session.send_value(&frame("group_update_ack", json!({"ok": true, "version": m.version})));
                    }
                    Err(e) => {
                        let _ = session.send_value(&frame("group_update_ack", json!({"ok": false, "reason": format!("{e:?}")})));
                    }
                }
            }
            Some("group_kick") => {
                let Some(p) = frame_payload(&v) else { continue };
                let Ok(order) = serde_json::from_value::<crate::group::KickOrder>(p.clone()) else {
                    let _ = session.send_value(&frame("group_kick_ack", json!({"ok": false, "reason": "bad_order"})));
                    continue;
                };
                let signer_public = hex::encode(&peer.public_key);
                if !order.verify_with(&signer_public) {
                    let _ = session.send_value(&frame("group_kick_ack", json!({"ok": false, "reason": "bad_signature"})));
                    continue;
                }
                let meta = store
                    .groups()
                    .into_iter()
                    .find(|g| g.id == order.group_id)
                    .and_then(|g| serde_json::from_str::<crate::group::GroupMeta>(&g.meta_json).ok());
                let allowed = meta.as_ref().map(|m| crate::group::can_mute(m, &signer_public)).unwrap_or(false);
                if !allowed || meta.as_ref().map(|m| m.owner == store.member_public(&order.group_id, &order.target).unwrap_or_default()).unwrap_or(false) {
                    let _ = session.send_value(&frame("group_kick_ack", json!({"ok": false, "reason": "permission_denied"})));
                    continue;
                }
                store.remove_member(&order.group_id, &order.target).ok();
                if order.target == id.peer_id() { store.delete_group(&order.group_id); }
                store.log("info", "group_kick", &format!("{} kicked {}", order.group_id, order.target));
                let _ = session.send_value(&frame("group_kick_ack", json!({"ok": true})));
            }
            Some("mute_order") => {
                let Some(p) = frame_payload(&v) else { continue };
                let Ok(order) = serde_json::from_value::<crate::group::MuteOrder>(p.clone()) else {
                    let _ = session.send_value(&frame("mute_ack", json!({"ok": false, "reason": "bad_order"})));
                    continue;
                };
                // 用签名者的公钥验签，再确认签名者在群里有权禁言
                let signer_pub = store
                    .public_key_of(&order.signer)
                    .or_else(|| store.members(&order.group_id).into_iter().find(|m| m.peer_id == order.signer).map(|m| m.public_key));
                let Some(pk) = signer_pub else {
                    store.log("warn", "mute_no_signer", &order.signer);
                    let _ = session.send_value(&frame("mute_ack", json!({"ok": false, "reason": "unknown_signer"})));
                    continue;
                };
                if !order.verify_with(&pk) {
                    store.log("warn", "mute_badsig", &order.group_id);
                    let _ = session.send_value(&frame("mute_ack", json!({"ok": false, "reason": "bad_signature"})));
                    continue;
                }
                let allowed = store
                    .groups()
                    .into_iter()
                    .find(|g| g.id == order.group_id)
                    .and_then(|g| serde_json::from_str::<crate::group::GroupMeta>(&g.meta_json).ok())
                    .map(|meta| crate::group::can_mute(&meta, &pk))
                    .unwrap_or(false);
                if !allowed {
                    let _ = session.send_value(&frame("mute_ack", json!({"ok": false, "reason": "no_permission"})));
                    continue;
                }
                store.set_member_muted(&order.group_id, &order.peer_id, order.muted, order.until).ok();
                store.log(
                    "info",
                    "muted_by_owner",
                    &format!("{} {} muted={}", order.group_id, order.peer_id, order.muted),
                );
                let _ = session.send_value(&frame("mute_ack", json!({"ok": true})));
            }
            Some("rc_inv_fetch") => {
                // 短邀请码取邀请：对方报 6 位码，主机从本机映射文件取出签名邀请回传（经已鉴权加密会话）
                let Some(p) = frame_payload(&v) else { continue };
                let code: String = p.get("code").and_then(|x| x.as_str()).unwrap_or("").trim().to_uppercase();
                let ok_code = code.len() == 6 && code.bytes().all(|b| b.is_ascii_alphanumeric());
                if !ok_code {
                    let _ = session.send_value(&frame("rc_inv_resp", json!({"ok": false, "reason": "bad_code"})));
                    continue;
                }
                let path = home.join(format!("rc_code_{code}.json"));
                match std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<crate::remote::Invite>(&t).ok()) {
                    Some(inv) if !inv.expired() && inv.host_peer == id.peer_id() => {
                        // 安全整改：验证码一次性——取到即作废对应映射文件，后续再用同一验证码一律失败
                        let _ = std::fs::remove_file(&path);
                        store.log("info", "rc_inv_fetch", &format!("code={code} ok (one-time, consumed)"));
                        let _ = session.send_value(&frame("rc_inv_resp", json!({"ok": true, "invite": inv})));
                    }
                    Some(_) => {
                        let _ = std::fs::remove_file(&path);
                        let _ = session.send_value(&frame("rc_inv_resp", json!({"ok": false, "reason": "expired"})));
                    }
                    None => {
                        store.log("warn", "rc_inv_fetch_miss", &code);
                        let _ = session.send_value(&frame("rc_inv_resp", json!({"ok": false, "reason": "not_found"})));
                    }
                }
            }
            Some("remote_request") => {
                let Some(p) = frame_payload(&v) else { continue };
                let Ok(invite) = serde_json::from_value::<crate::remote::Invite>(
                    p.get("invite").cloned().unwrap_or_default(),
                ) else {
                    let _ = session.send_value(&frame("remote_deny", json!({"reason": "bad_invite"})));
                    continue;
                };
                if !invite.verify() {
                    store.log("warn", "remote_bad_invite", &invite.invite_id);
                    let _ = session.send_value(&frame("remote_deny", json!({"reason": "bad_signature"})));
                    continue;
                }
                if invite.expired() {
                    let _ = session.send_value(&frame("remote_deny", json!({"reason": "expired"})));
                    continue;
                }
                if invite.host_peer != id.peer_id() {
                    let _ = session.send_value(&frame("remote_deny", json!({"reason": "not_my_invite"})));
                    continue;
                }
                // 安全整改（P0）：被控端默认关闭，必须在设置里显式开启才接受远控请求
                let accept_on = store
                    .config_get("remote_accept_enabled")
                    .map(|v| v == "1" || v == "true")
                    .unwrap_or(false);
                if !accept_on {
                    store.log("warn", "remote_denied_disabled", &format!("invite={} from={}", invite.invite_id, peer.peer_id));
                    let _ = session.send_value(&frame("remote_deny", json!({"reason": "remote_disabled"})));
                    continue;
                }
                // 一次性邀请：每个邀请凭证只能成功建立一次会话
                let used_key = format!("rc_used:{}", invite.invite_id);
                if store.config_get(&used_key).is_some() {
                    store.log("warn", "remote_invite_reused", &format!("invite={} from={}", invite.invite_id, peer.peer_id));
                    let _ = session.send_value(&frame("remote_deny", json!({"reason": "invite_used"})));
                    continue;
                }
                store.config_set(&used_key, "1").ok();
                let _ = std::fs::remove_file(home.join(format!("{}.json", invite.invite_id)));
                let mut rs = crate::remote::RemoteSession::from_invite(&invite, &peer.peer_id);
                rs.state = crate::remote::SessionState::Active;
                store.save_remote_session(&rs);
                store.log("info", "remote_start", &format!("{} perm={:?}", rs.session_id, rs.permission));
                let _ = session.send_value(&frame("remote_accept", json!({
                    "session_id": rs.session_id,
                    "permission": rs.permission.as_str(),
                    "expires_at": rs.expires_at
                })));
            }
            Some("remote_input") => {
                let Some(p) = frame_payload(&v) else { continue };
                let sid = p.get("session_id").and_then(|x| x.as_str()).unwrap_or_default();
                let Some(mut sess) = store.remote_session(sid) else {
                    let _ = session.send_value(&frame("remote_input_ack", json!({"session_id": sid, "ok": false, "reason": "no_session"})));
                    continue;
                };
                // 只允许会话登记的主控端、未过期且权限允许时输入
                if !sess.is_active_for_guest(&peer.peer_id) || !sess.can_input() {
                    let _ = session.send_value(&frame("remote_input_ack", json!({"session_id": sid, "ok": false, "reason": "permission_denied"})));
                    continue;
                }
                let custom = store.config_get("remote_input_cmd");
                let injected = crate::remote::inject_input(p, custom.as_deref());
                match &injected {
                    Ok(()) => {
                        sess.record_input();
                        store.save_remote_session(&sess);
                        store.log("info", "remote_input", &format!("{sid} {}", p.get("action").and_then(|x| x.as_str()).unwrap_or("")));
                        let _ = session.send_value(&frame("remote_input_ack", json!({"session_id": sid, "ok": true})));
                    }
                    Err(e) => {
                        store.log("error", "remote_input_fail", &format!("{sid}: {e}"));
                        let _ = session.send_value(&frame("remote_input_ack", json!({"session_id": sid, "ok": false, "reason": "inject_failed", "error": e})));
                    }
                }
            }
            Some("remote_screenshot") | Some("rc_shot") => {
                // 远程单帧截图：沿用三档远控会话（仅观看也允许看画面），内置抓屏后经加密会话回传 base64 BMP
                let Some(p) = frame_payload(&v) else { continue };
                let sid = p.get("session_id").and_then(|x| x.as_str()).unwrap_or_default();
                let valid = store
                    .remote_session(sid)
                    .map(|s| s.is_active_for_guest(&peer.peer_id))
                    .unwrap_or(false);
                if !valid {
                    let _ = session.send_value(&frame("remote_screenshot_resp", json!({"session_id": sid, "ok": false, "reason": "no_session_or_expired"})));
                    continue;
                }
                let max = p.get("max").and_then(|x| x.as_u64()).unwrap_or(1280).clamp(320, 1920) as u32;
                match crate::rd::capture::screenshot_bmp_base64(max) {
                    Ok((w, h, data)) => {
                        store.log("info", "remote_screenshot", &format!("{sid} {w}x{h} {} bytes(b64)", data.len()));
                        let _ = session.send_value(&frame("remote_screenshot_resp", json!({
                            "session_id": sid, "ok": true, "width": w, "height": h, "format": "bmp", "data": data
                        })));
                    }
                    Err(e) => {
                        store.log("error", "remote_screenshot_fail", &format!("{sid}: {e}"));
                        let _ = session.send_value(&frame("remote_screenshot_resp", json!({"session_id": sid, "ok": false, "reason": "capture_failed", "error": e})));
                    }
                }
            }
            Some("rc_frames") => {
                // RustDesk 编码帧通道：连续抓屏 → VP8(IVF) → Message.video_frame.vp8s protobuf
                let Some(p) = frame_payload(&v) else { continue };
                let sid = p.get("session_id").and_then(|x| x.as_str()).unwrap_or_default();
                let valid = store
                    .remote_session(sid)
                    .map(|s| s.is_active_for_guest(&peer.peer_id))
                    .unwrap_or(false);
                if !valid {
                    let _ = session.send_value(&frame("rc_frames_resp", json!({"session_id": sid, "ok": false, "reason": "no_session_or_expired"})));
                    continue;
                }
                let max = p.get("max").and_then(|x| x.as_u64()).unwrap_or(800).clamp(320, 1280) as u32;
                if p.get("key").and_then(|x| x.as_bool()) == Some(true) {
                    crate::rd::stream::request_key(sid);
                }
                use crate::rd::proto::{EncodedVideoFrame, Message, VideoCodec, VideoFrame};
                match crate::rd::stream::take_frames(sid, max) {
                    Ok((w, h, frames)) => {
                        let list: Vec<serde_json::Value> = frames.into_iter().map(|f| {
                            let vf = VideoFrame {
                                codec: VideoCodec::Vp8(vec![EncodedVideoFrame { data: f.data, key: f.key, pts: f.pts }]),
                                display: 0,
                            };
                            let m = Message::VideoFrame(vf).encode();
                            json!({"m": crate::rd::capture::base64(&m), "k": f.key, "p": f.pts})
                        }).collect();
                        let _ = session.send_value(&frame("rc_frames_resp", json!({
                            "session_id": sid, "ok": true, "w": w, "h": h, "codec": "vp8", "frames": list
                        })));
                    }
                    Err(e) => {
                        store.log("error", "rc_frames_fail", &format!("{sid}: {e}"));
                        let _ = session.send_value(&frame("rc_frames_resp", json!({"session_id": sid, "ok": false, "reason": "encode_failed", "error": e})));
                    }
                }
            }
            Some("rc_dfr") => {
                // 内置远控的分块增量帧通道（纯 Rust 抓屏，无 ffmpeg 依赖）：按 32×32 块只回传变化部分
                let Some(p) = frame_payload(&v) else { continue };
                let sid = p.get("session_id").and_then(|x| x.as_str()).unwrap_or_default();
                let valid = store
                    .remote_session(sid)
                    .map(|s| s.is_active_for_guest(&peer.peer_id))
                    .unwrap_or(false);
                if !valid {
                    let _ = session.send_value(&frame("rc_dfr_resp", json!({"session_id": sid, "ok": false, "reason": "no_session_or_expired"})));
                    continue;
                }
                let max = p.get("max").and_then(|x| x.as_u64()).unwrap_or(1024).clamp(320, 1600) as u32;
                let force = p.get("full").and_then(|x| x.as_bool()).unwrap_or(false);
                match crate::rd::tiles::delta(sid, max, force) {
                    Ok(d) => {
                        let tiles: Vec<serde_json::Value> = d.tiles.iter().map(|(x, y, b)| json!({"x": x, "y": y, "d": crate::rd::capture::base64(b)})).collect();
                        let _ = session.send_value(&frame("rc_dfr_resp", json!({
                            "session_id": sid, "ok": true, "w": d.w, "h": d.h, "full": d.full, "seq": d.seq, "tile": crate::rd::tiles::TILE, "tiles": tiles
                        })));
                    }
                    Err(e) => {
                        store.log("error", "rc_dfr_fail", &format!("{sid}: {e}"));
                        let _ = session.send_value(&frame("rc_dfr_resp", json!({"session_id": sid, "ok": false, "reason": "capture_failed", "error": e})));
                    }
                }
            }
            Some("rc_clip_get") | Some("rc_clip_set") => {
                // 远控剪贴板：仅会话登记的主控端可读；写入等同一次输入动作（一次性授权会消耗）
                let Some(p) = frame_payload(&v) else { continue };
                let sid = p.get("session_id").and_then(|x| x.as_str()).unwrap_or_default();
                let Some(mut sess) = store.remote_session(sid) else {
                    let _ = session.send_value(&frame("rc_clip_resp", json!({"session_id": sid, "ok": false, "reason": "no_session"})));
                    continue;
                };
                if !sess.is_active_for_guest(&peer.peer_id) {
                    let _ = session.send_value(&frame("rc_clip_resp", json!({"session_id": sid, "ok": false, "reason": "permission_denied"})));
                    continue;
                }
                if frame_kind(&v) == Some("rc_clip_get") {
                    match crate::clipboard::get_text() {
                        Ok(text) => {
                            store.log("info", "rc_clip_get", &format!("{sid} {} chars", text.chars().count()));
                            use crate::rd::proto::{Clipboard, Message};
                            let wire = crate::rd::capture::base64(&Message::Clipboard(Clipboard::text(&text)).encode());
                            let _ = session.send_value(&frame("rc_clip_resp", json!({"session_id": sid, "ok": true, "text": text, "m": wire})));
                        }
                        Err(e) => {
                            store.log("error", "rc_clip_get_fail", &format!("{sid}: {e}"));
                            let _ = session.send_value(&frame("rc_clip_resp", json!({"session_id": sid, "ok": false, "reason": "clipboard_failed", "error": e})));
                        }
                    }
                } else {
                    if !sess.can_input() {
                        let _ = session.send_value(&frame("rc_clip_resp", json!({"session_id": sid, "ok": false, "reason": "permission_denied"})));
                        continue;
                    }
                    // 优先解析 RustDesk Message.clipboard（protobuf），旧版只发 text 时向后兼容
                    use crate::rd::proto::Message;
                    let wire_text: Option<String> = p.get("m").and_then(|x| x.as_str())
                        .and_then(crate::rd::capture::base64_decode)
                        .and_then(|raw| Message::decode(&raw).ok())
                        .and_then(|m| if let Message::Clipboard(c) = m { c.text_content().map(str::to_string) } else { None });
                    let text: &str = wire_text.as_deref().or_else(|| p.get("text").and_then(|x| x.as_str())).unwrap_or("");
                    match crate::clipboard::set_text(text) {
                        Ok(()) => {
                            sess.record_input();
                            store.save_remote_session(&sess);
                            store.log("info", "rc_clip_set", &format!("{sid} {} chars", text.chars().count()));
                            let _ = session.send_value(&frame("rc_clip_resp", json!({"session_id": sid, "ok": true})));
                        }
                        Err(e) => {
                            store.log("error", "rc_clip_set_fail", &format!("{sid}: {e}"));
                            let _ = session.send_value(&frame("rc_clip_resp", json!({"session_id": sid, "ok": false, "reason": "clipboard_failed", "error": e})));
                        }
                    }
                }
            }
            Some("rtc_offer") | Some("rtc_answer") | Some("rtc_ice") => {
                // 信令中转：媒体流不进消息通道，只搬 SDP/ICE
                let _ = session.send_value(&frame("rtc_relay", json!({"forwarded": true})));
            }
            Some("remote_bye") => {
                let Some(p) = frame_payload(&v) else { continue };
                let sid = p.get("session_id").and_then(|x| x.as_str()).unwrap_or_default();
                crate::rd::stream::stop(sid);
                store.log("info", "remote_end", sid);
                let _ = session.send_value(&frame("remote_bye_ack", json!({"session_id": sid})));
            }
            Some("sync_req") => {
                let Some(p) = frame_payload(&v) else { continue };
                let offer: SyncOffer = serde_json::from_value(p.clone()).unwrap_or_default();
                let data = collect(store, &offer, PAGE, &id.peer_id(), &peer.peer_id);
                let _ = session.send_value(&frame("sync_resp", serde_json::to_value(&data).unwrap_or(serde_json::Value::Null)));

            }
            Some("sync_push") => {
                let Some(p) = frame_payload(&v) else { continue };
                let mut need: Vec<String> = Vec::new();
                if let Ok(data) = serde_json::from_value::<SyncData>(p.clone()) {
                    let (g, m, c) = apply(store, &data, id, &peer.peer_id);
                    if g + m + c > 0 {
                        store.log("info", "sync_push", &format!("groups={g} msgs={m} conflicts={c}"));
                    }
                    // 用对方给的摘要检查我这边：摘要对不上的，说明我这条和它不一样（可能我被改坏了），
                    // 让它把正确版本补发过来。这样「服务端被改坏」也能被修好。
                    for fp in &data.recent {
                        let Some((body, sig, _se, _sp, _sq, _ts, local_hlc)) = store.message_full(&fp.uuid) else {
                            continue;
                        };
                        let same_hlc = fp.hlc.is_empty() || fp.hlc == local_hlc;
                        let same_digest = fp.digest.is_empty() || fp.digest == crate::store::digest_of(&body, &sig);
                        if !(same_hlc && same_digest) {
                            need.push(fp.uuid.clone());
                        }
                    }
                }
                let _ = session.send_value(&frame("sync_ack", json!({"ok": true, "need": need})));
            }
            _ => {}
        }
    }
    log_peer_edge_throttled(store, "peer_out", &peer.peer_id, &peer.peer_id);
}

/// 供 CLI 使用：把地址列表补齐（配置里的 peers）
pub fn addresses_from_config(store: &Store) -> Vec<String> {
    let mut addrs: Vec<String> = store
        .contacts()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|c| c.addr)
        .collect();
    if let Some(extra) = store.config_get("manual_peers") {
        addrs.extend(extra.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()));
    }
    // 公网直连开启时，为每个好友追加确定性虚拟地址（旧地址失效也能经公共网络找到）
    if store.config_get("public_mesh").map(|v| v == "1").unwrap_or(false) {
        for c in store.contacts().unwrap_or_default() {
            if crate::easytier::is_peer_id(&c.peer_id) {
                addrs.push(crate::easytier::public_mesh_addr(&c.peer_id));
            }
        }
    }
    addrs.sort();
    addrs.dedup();
    addrs
}

/// 只测公共节点（命令 `fxqe et probe` 用）
pub fn probe_public() -> Vec<easytier::ProbeResult> {
    easytier::probe_all(1200)
}

/// 判断本机是否已有 EasyTier 运行中的端口（默认 11010）
pub fn easytier_local_alive() -> bool {
    TcpStream::connect_timeout(
        &"127.0.0.1:11010".parse().unwrap_or_else(|_| std::net::SocketAddr::from(([127, 0, 0, 1], 11010))),
        std::time::Duration::from_millis(600),
    )
    .is_ok()
}


// ---------------------------------------------------------------------------
// 节点列表传播（借鉴 FOC）：连接后互发签名过的节点列表；
// 接收方只把它当「候选」，必须逐条实连并通过身份校验才写入本机联系人表。
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PeerEntry {
    pub peer_id: String,
    pub addr: String,
}

#[derive(Serialize)]
struct PeerListBody<'a> {
    from: &'a str,
    ts: i64,
    peers: &'a [PeerEntry],
}

/// 本机愿意分享给别人的节点（联系人里有地址的那些）
pub fn local_peers(store: &Store) -> Vec<PeerEntry> {
    let me = store.config_get("peer_id_placeholder").unwrap_or_default();
    let _ = me;
    let mut out = Vec::new();
    for c in store.contacts().unwrap_or_default() {
        let Some(addr) = c.addr else { continue };
        let addr = addr.trim().to_string();
        if addr.is_empty() || addr.starts_with("127.") || addr.starts_with("169.254.") {
            continue;
        }
        out.push(PeerEntry { peer_id: c.peer_id, addr });
        if out.len() >= 32 {
            break;
        }
    }
    out
}

/// 给连接的对端发一份签名节点列表（尽力而为，失败不影响主流程）
pub fn send_node_list(session: &mut Session, id: &Identity, store: &Store) {
    let peers = local_peers(store);
    if peers.is_empty() {
        return;
    }
    let ts = crate::now();
    let body = PeerListBody { from: &id.peer_id(), ts, peers: &peers };
    let sig = id.sign_canonical(&body);
    let _ = session.send_value(&frame(
        "node_list",
        json!({"from": id.peer_id(), "ts": ts, "peers": peers, "sig": sig}),
    ));
}

/// 处理对端发来的节点列表：验签 → 逐条候选 → 后台实连验身份后才入库
pub fn handle_node_list(v: &serde_json::Value, peer: &crate::link::PeerInfo, id: &Identity, home: &std::path::Path) {
    let Some(p) = frame_payload(v) else { return };
    let from = p.get("from").and_then(|x| x.as_str()).unwrap_or("");
    if from != peer.peer_id {
        return;
    }
    let ts = p.get("ts").and_then(|x| x.as_i64()).unwrap_or(0);
    if (crate::now() - ts).abs() > 600 {
        return;
    }
    let peers: Vec<PeerEntry> = p
        .get("peers")
        .and_then(|x| serde_json::from_value(x.clone()).ok())
        .unwrap_or_default();
    let sig = p.get("sig").and_then(|x| x.as_str()).unwrap_or("");
    let body = PeerListBody { from, ts, peers: &peers };
    if !crate::identity::verify_canonical(&peer.public_key, &body, sig) {
        return;
    }
    let my_pid = id.peer_id();
    let from_pid = peer.peer_id.clone();
    let home2 = home.to_path_buf();
    let id2 = id.clone();
    let _ = std::thread::Builder::new().name("fxqe-sync-bg".into()).stack_size(16 * 1024 * 1024).spawn(move || {
        let Ok(st) = Store::open(&home2.join("fxqe.db")) else { return };
        for cand in peers.into_iter().take(32) {
            if cand.peer_id == my_pid || cand.peer_id == from_pid {
                continue;
            }
            if cand.addr.starts_with("127.") || cand.addr.starts_with("169.254.") {
                continue;
            }
            // 已经在联系人表里、且地址有效的就不重复测了
            if st.contacts().unwrap_or_default().iter().any(|c| c.peer_id == cand.peer_id && c.addr.is_some()) {
                continue;
            }
            let Ok(mut sess) = link::dial(&cand.addr, &id2) else { continue };
            if sess.peer.peer_id != cand.peer_id {
                st.log("warn", "node_list_mismatch", &format!("{} != {}", sess.peer.peer_id, cand.peer_id));
                continue;
            }
            let pub_hex = hex::encode(&sess.peer.public_key);
            let _ = st.upsert_contact_soft(&cand.peer_id, &pub_hex, &cand.addr, None);
            st.log("info", "node_list_verified", &format!("{} @ {}", cand.peer_id, cand.addr));
        }
    });
}

/// 指纹归一化：去掉连字符、转大写后比较（SecureJoin 式互验用）
pub fn norm_fp(fp: &str) -> String {
    fp.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(st: &Store, uuid: &str, conv: &str, sender: &str, text: &str, hlc: &str) {
        let body = crate::proto::MessageBody {
            conv: conv.to_string(),
            text: text.to_string(),
            kind: "text".to_string(),
            thread: String::new(),
            expires_at: 0,
            font: String::new(),
        };
        st.insert_message_at(
            uuid, conv, sender, "sp", 1, "text",
            &serde_json::to_string(&body).unwrap(), "sig", "delivered", Some(1), Some(hlc),
        ).unwrap();
    }

    #[test]
    fn push_only_current_peer_conversation() {
        let st = Store::open_memory().unwrap();
        put(&st, "u-c", "peerC", "me", "to-c", "0001");
        put(&st, "u-b", "peerB", "peerB", "secret-with-b", "0002");
        let data = collect_for_push(&st, "peerC", 100);
        assert_eq!(data.messages.len(), 1);
        assert_eq!(data.messages[0].uuid, "u-c");
        assert!(data.recent.iter().all(|f| f.uuid == "u-c"));
    }

    #[test]
    fn collect_refuses_other_conversations() {
        let st = Store::open_memory().unwrap();
        put(&st, "u-c", "peerC", "me", "to-c", "0001");
        put(&st, "u-b", "peerB", "peerB", "secret-with-b", "0002");
        // 恶意方 peerC 伪造 peerB 的游标和最近摘要，不能拿到与 peerB 的聊天
        let offer = SyncOffer {
            groups: vec![],
            msg_cursors: vec![crate::proto::ConvCursor {
                conv: "peerB".into(), seq: 0, hlc: String::new(),
            }],
            need: vec![],
            recent: vec![crate::proto::MsgFingerprint {
                uuid: "u-b".into(), hlc: "0".into(), digest: String::new(),
            }],
        };
        let data = collect(&st, &offer, 100, "me", "peerC");
        assert!(data.messages.is_empty(), "不应返回与请求方无关的会话");
        // 正常请求自己的单聊会话（对方视角写的是我的 ID "me"）可以拿到
        let ok_offer = SyncOffer {
            groups: vec![],
            msg_cursors: vec![crate::proto::ConvCursor {
                conv: "me".into(), seq: 0, hlc: String::new(),
            }],
            need: vec![],
            recent: vec![],
        };
        let ok = collect(&st, &ok_offer, 100, "me", "peerC");
        assert_eq!(ok.messages.len(), 1);
        assert_eq!(ok.messages[0].uuid, "u-c");
    }
}
