//! SQLite 存储层：按已确认表结构建库，消息分库预留接口。

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS config (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS public_keys (
  public_key TEXT PRIMARY KEY,
  peer_id TEXT NOT NULL,
  name TEXT,
  first_seen INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS contacts (
  peer_id TEXT PRIMARY KEY,
  name TEXT,
  addr TEXT,
  public_key TEXT NOT NULL,
  last_seen INTEGER,
  msg_cursor INTEGER DEFAULT 0
);

CREATE TABLE IF NOT EXISTS groups (
  id TEXT PRIMARY KEY,
  name TEXT,
  owner_pub TEXT NOT NULL,
  version INTEGER NOT NULL,
  ts INTEGER NOT NULL,
  mode TEXT NOT NULL DEFAULT 'A',
  meta_json TEXT NOT NULL,
  signature TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS group_members (
  group_id TEXT NOT NULL,
  peer_id TEXT NOT NULL,
  public_key TEXT NOT NULL,
  title TEXT,
  role TEXT NOT NULL DEFAULT 'member',
  addr TEXT,
  muted INTEGER NOT NULL DEFAULT 0,
  muted_until INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (group_id, peer_id)
);

CREATE TABLE IF NOT EXISTS messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  uuid TEXT NOT NULL UNIQUE,
  conv TEXT NOT NULL,
  sender TEXT NOT NULL,
  sender_public TEXT NOT NULL DEFAULT '',
  seq INTEGER NOT NULL,
  kind TEXT NOT NULL DEFAULT 'text',
  body TEXT NOT NULL,
  sig TEXT NOT NULL,
  state TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  user_deleted INTEGER NOT NULL DEFAULT 0,
  revoked INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_messages_conv ON messages(conv, seq);

CREATE TABLE IF NOT EXISTS conv_cursors (
  conv TEXT PRIMARY KEY,
  seq INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS receipts (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  conv TEXT NOT NULL,
  peer_id TEXT NOT NULL,
  uuid TEXT NOT NULL,
  state TEXT NOT NULL,
  ts INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS pending_outbox (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  uuid TEXT NOT NULL,
  conv TEXT NOT NULL,
  to_peer TEXT NOT NULL,
  payload TEXT NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS upload_tasks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  path TEXT NOT NULL,
  hash TEXT,
  hosted TEXT,
  state TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS emojis (
  hash TEXT PRIMARY KEY,
  path TEXT NOT NULL,
  group_name TEXT,
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS revoked_keys (
  public_key TEXT PRIMARY KEY,
  statement TEXT NOT NULL,
  ts INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS file_transfers (
  uuid TEXT PRIMARY KEY,
  meta_json TEXT NOT NULL,
  got_json TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS remote_sessions (
  session_id TEXT PRIMARY KEY,
  invite_id TEXT NOT NULL,
  host_peer TEXT NOT NULL,
  guest_peer TEXT NOT NULL,
  permission TEXT NOT NULL,
  state TEXT NOT NULL,
  started_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  consumed INTEGER NOT NULL DEFAULT 0,
  input_actions INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS folder_shares (
  id TEXT PRIMARY KEY,
  path TEXT NOT NULL,
  name TEXT NOT NULL,
  mode TEXT NOT NULL DEFAULT 'ro',
  allowed TEXT NOT NULL DEFAULT '[]',
  created_at INTEGER NOT NULL,
  owner TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS peer_sync_state (
  peer_id TEXT NOT NULL,
  conv TEXT NOT NULL,
  seq INTEGER NOT NULL DEFAULT 0,
  hlc TEXT NOT NULL DEFAULT '',
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (peer_id, conv)
);

CREATE TABLE IF NOT EXISTS sync_conflicts (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  uuid TEXT NOT NULL,
  conv TEXT NOT NULL,
  winner TEXT NOT NULL,
  loser_hlc TEXT NOT NULL,
  win_hlc TEXT NOT NULL,
  ts INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS event_log (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  level TEXT NOT NULL,
  kind TEXT NOT NULL,
  detail TEXT NOT NULL,
  ts INTEGER NOT NULL
);
"#;


/// 迁移：老库补 hlc 列 + 索引。用 table_info 判断，重复执行无副作用。
fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let has_hlc: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name='hlc'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false);
    if !has_hlc {
        conn.execute_batch("ALTER TABLE messages ADD COLUMN hlc TEXT NOT NULL DEFAULT ''")?;
    }
    // contacts.verified：SecureJoin 式二维码指纹互验通过后置 1
    let has_verified: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('contacts') WHERE name='verified'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false);
    if !has_verified {
        let _ = conn.execute_batch("ALTER TABLE contacts ADD COLUMN verified INTEGER NOT NULL DEFAULT 0");
    }
    // 借鉴 SimpleX：联系人表存对方的静态 X448 包裹公钥；群表存群 content_key；逐成员包裹表
    for (tbl, col, ddl) in [
        ("contacts", "wrap_pub", "ALTER TABLE contacts ADD COLUMN wrap_pub TEXT NOT NULL DEFAULT ''"),
        ("contacts", "public_key_sealed", "ALTER TABLE contacts ADD COLUMN public_key_sealed TEXT NOT NULL DEFAULT ''"),
        ("groups", "content_key", "ALTER TABLE groups ADD COLUMN content_key TEXT NOT NULL DEFAULT ''"),
    ] {
        let has: bool = conn
            .query_row(&format!("SELECT COUNT(*) FROM pragma_table_info('{tbl}') WHERE name='{col}'"), [], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)
            .unwrap_or(true);
        if !has {
            let _ = conn.execute_batch(ddl);
        }
    }
    let _ = conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS group_key_wraps (
            group_id TEXT NOT NULL,
            peer_id TEXT NOT NULL,
            wrapped TEXT NOT NULL,
            ts INTEGER NOT NULL,
            PRIMARY KEY (group_id, peer_id)
         );",
    );
    // 迁移：老版的 offline_archive 以 uuid 单列为主键，同一条群消息只能存给一个成员；
    // 改成 (uuid,target) 复合主键，一条消息可给多个成员各留一份
    let old_single_pk: bool = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='offline_archive'",
            [],
            |r| r.get::<_, String>(0),
        )
        .map(|sql| sql.contains("uuid TEXT PRIMARY KEY"))
        .unwrap_or(false);
    if old_single_pk {
        let _ = conn.execute_batch("DROP TABLE offline_archive");
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS offline_archive (
            uuid TEXT NOT NULL,
            target TEXT NOT NULL,
            conv TEXT NOT NULL,
            sealed TEXT NOT NULL,
            ts INTEGER NOT NULL,
            PRIMARY KEY (uuid, target)
         );
         CREATE INDEX IF NOT EXISTS idx_offline_target ON offline_archive(target, ts);
         CREATE INDEX IF NOT EXISTS idx_messages_hlc ON messages(conv, hlc);
         CREATE INDEX IF NOT EXISTS idx_messages_conv_seq ON messages(conv, seq);
         CREATE TABLE IF NOT EXISTS relay_seen (digest TEXT PRIMARY KEY, ts INTEGER NOT NULL);",
    )?;
    // 工作量证明列（老库补列）
    let has_pow: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name='pow'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false);
    if !has_pow {
        let _ = conn.execute_batch("ALTER TABLE messages ADD COLUMN pow TEXT NOT NULL DEFAULT ''");
    }
    // 话题线程 + 阅后即焚到期列（老库补列）
    for (col, ddl) in [
        ("thread", "ALTER TABLE messages ADD COLUMN thread TEXT NOT NULL DEFAULT ''"),
        ("expires_at", "ALTER TABLE messages ADD COLUMN expires_at INTEGER NOT NULL DEFAULT 0"),
    ] {
        let has: bool = conn
            .query_row(&format!("SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name='{col}'"), [], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)
            .unwrap_or(true);
        if !has { let _ = conn.execute_batch(ddl); }
    }
    // 群成员禁言列（老库补列）
    let has_muted: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('group_members') WHERE name='muted'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false);
    if !has_muted {
        let _ = conn.execute_batch("ALTER TABLE group_members ADD COLUMN muted INTEGER NOT NULL DEFAULT 0");
        let _ = conn.execute_batch("ALTER TABLE group_members ADD COLUMN muted_until INTEGER NOT NULL DEFAULT 0");
    }

    // 老数据补 hlc：用 created_at 毫秒 + seq 兜底，保证可排序
    conn.execute(
        "UPDATE messages SET hlc = printf('%013d-%05d-%s', created_at*1000, seq, substr(sender,1,8))
         WHERE hlc IS NULL OR hlc = ''",
        [],
    )?;
    Ok(())
}

/// 混合逻辑时钟：毫秒 + 同毫秒单调计数 + 本机前缀。
/// 作用是把「谁先谁后」变成一个跨设备可比较的字符串，解决多端消息乱序。
pub fn hlc_now(node_prefix: &str) -> String {
    use std::sync::{Mutex, OnceLock};
    static LAST: OnceLock<Mutex<(i64, u32)>> = OnceLock::new();
    let lock = LAST.get_or_init(|| Mutex::new((0, 0)));
    let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
    // 真实毫秒，别再往里掺随机数：一掺随机，同一秒内的消息顺序就是掷骰子
    let real_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_else(|_| crate::now() * 1000);
    let (ms, counter) = if real_ms > g.0 {
        (real_ms, 0u32)
    } else {
        // 同一毫秒内又来了：计数递增，保证严格单调
        (g.0, g.1.saturating_add(1))
    };
    *g = (ms, counter);
    format!("{ms:013}-{counter:05}-{}", &node_prefix[..node_prefix.len().min(8)])
}

/// 内容摘要：body+sig 的 sha256 前 8 字节。用来发现「hlc 没变但内容被改」的条目
pub fn digest_of(body: &str, sig: &str) -> String {
    let mut buf = body.as_bytes().to_vec();
    buf.extend_from_slice(b"|");
    buf.extend_from_slice(sig.as_bytes());
    crate::crypto::sha256_hex(&buf)[..16].to_string()
}

/// 判断两个 hlc 谁更新（字符串比较即可，格式定长且高位是时间）
pub fn hlc_newer(a: &str, b: &str) -> bool {
    a > b
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    Inserted,
    Replaced,
    Kept,
}

pub struct Store {
    conn: Connection,
    #[allow(dead_code)]
    path: PathBuf,
}

/// 是否为真实磁盘文件（排除内存库 :memory:）
fn is_real_file(p: &Path) -> bool {
    p.to_string_lossy() != ":memory:" && !p.as_os_str().is_empty()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub conv: String,
    pub sender: String,
    pub uuid: String,
    pub body: String,
    pub ts: i64,
}

#[derive(Clone)]
pub struct Contact {
    pub peer_id: String,
    pub name: Option<String>,
    pub addr: Option<String>,
    pub public_key: String,
    pub last_seen: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupRow {
    pub id: String,
    pub name: Option<String>,
    pub owner_pub: String,
    pub version: i64,
    pub ts: i64,
    pub mode: String,
    pub meta_json: String,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemberRow {
    pub peer_id: String,
    pub public_key: String,
    pub title: Option<String>,
    pub role: String,
    pub addr: Option<String>,
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        // 安全整改：数据库文件（含加密后的会话状态等）仅当前用户可读写（0600）。
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if self::is_real_file(path) {
                if let Ok(md) = std::fs::metadata(path) {
                    let mut perm = md.permissions();
                    perm.set_mode(0o600);
                    let _ = std::fs::set_permissions(path, perm);
                }
            }
        }
        // 多线程（界面请求 / 自动同步 / 后台 GC）会同时读写同一库：给足等锁时间，
        // WAL 下 synchronous=NORMAL 兼顾安全与写入速度
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA temp_store = MEMORY;")?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(Self { conn, path: path.to_path_buf() })
    }

    pub fn open_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(Self { conn, path: PathBuf::from(":memory:") })
    }

    /// 清理过旧的运行日志，避免 event_log 长期无限增长
    pub fn prune_event_log(&self, keep_days: i64) -> usize {
        let cutoff = crate::now() - keep_days.max(1) * 86400;
        self.conn
            .execute("DELETE FROM event_log WHERE ts < ?1", params![cutoff])
            .unwrap_or(0)
    }

    pub fn log(&self, level: &str, kind: &str, detail: &str) {
        let _ = self.conn.execute(
            "INSERT INTO event_log(level,kind,detail,ts) VALUES (?1,?2,?3,?4)",
            params![level, kind, detail, crate::now()],
        );
        // 日志分级 + 安全告警单独落盘（P4）：warn/error 及以上级别追加写入 <数据目录>/security.log，
        // 与普通运行日志物理分离，方便审计与排查；文件权限 0600。
        let lv = level.to_ascii_lowercase();
        if matches!(lv.as_str(), "warn" | "warning" | "error" | "fatal") && self::is_real_file(&self.path) {
            if let Some(dir) = self.path.parent() {
                let p = dir.join("security.log");
                let safe_detail = detail.replace(['\r', '\n'], " ");
                let line = format!("{} [{}] {} {}\n", crate::now(), lv.to_uppercase(), kind, safe_detail);
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
                    use std::io::Write as _;
                    let _ = f.write_all(line.as_bytes());
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
                    }
                }
            }
        }
        if level == "debug" {
            eprintln!("[{kind}] {detail}");
        }
    }

    pub fn config_set(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO config(key,value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn config_get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM config WHERE key=?1", params![key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    /// 删除某个配置项（例如删除好友时清掉对方网络邀请与成员记录）
    pub fn config_del(&self, key: &str) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM config WHERE key=?1", params![key])?;
        Ok(())
    }

    /// 取出某个前缀的全部配置项（用于 lan_join_ / lan_mem_ 等按前缀存的记录）
    pub fn config_prefix(&self, prefix: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let pat = format!("{prefix}%");
        if let Ok(mut st) = self.conn.prepare("SELECT key,value FROM config WHERE key LIKE ?1") {
            if let Ok(rows) = st.query_map(params![pat], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
                for row in rows.flatten() {
                    out.push(row);
                }
            }
        }
        out
    }

    pub fn upsert_public_key(&self, public_key: &str, peer_id: &str, name: Option<&str>) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO public_keys(public_key,peer_id,name,first_seen) VALUES (?1,?2,?3,?4)
             ON CONFLICT(public_key) DO UPDATE SET name=COALESCE(excluded.name, public_keys.name)",
            params![public_key, peer_id, name, crate::now()],
        )?;
        Ok(())
    }

    pub fn upsert_contact(&self, peer_id: &str, public_key: &str, addr: &str, name: Option<&str>) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO contacts(peer_id,name,addr,public_key,last_seen) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(peer_id) DO UPDATE SET addr=excluded.addr, last_seen=excluded.last_seen,
             name=COALESCE(excluded.name, contacts.name), public_key=excluded.public_key",
            params![peer_id, name, addr, public_key, crate::now()],
        )?;
        Ok(())
    }

    /// SecureJoin 式互验通过：把联系人标记为「已核验」
    pub fn mark_contact_verified(&self, peer_id: &str) {
        let _ = self.conn.execute(
            "UPDATE contacts SET verified=1 WHERE peer_id=?1",
            params![peer_id],
        );
    }

    pub fn contact_verified(&self, peer_id: &str) -> bool {
        self.conn
            .query_row("SELECT verified FROM contacts WHERE peer_id=?1", params![peer_id], |r| r.get::<_, i64>(0))
            .map(|v| v != 0)
            .unwrap_or(false)
    }

    // ---- 离线托管（借鉴 Cwtch 的群宿主/离线服务器）：只存中继转来的信封，配额裁剪 ----
    pub fn offline_archive_put(&self, target: &str, uuid: &str, conv: &str, sealed: &str) {
        let now = crate::now();
        let _ = self.conn.execute(
            "INSERT OR IGNORE INTO offline_archive(uuid,target,conv,sealed,ts) VALUES (?1,?2,?3,?4,?5)",
            params![uuid, target, conv, sealed, now],
        );
        // 过期清理（72 小时）+ 每目标配额（只留最新 100 条）
        let _ = self.conn.execute(
            "DELETE FROM offline_archive WHERE ts < ?1",
            params![now - 72 * 3600],
        );
        let _ = self.conn.execute(
            "DELETE FROM offline_archive WHERE target=?1 AND uuid NOT IN
                (SELECT uuid FROM offline_archive WHERE target=?1 ORDER BY ts DESC LIMIT 100)",
            params![target],
        );
    }

    /// 取走发给某个 peer 的全部离线信封（取走即删）
    pub fn offline_take(&self, target: &str) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare("SELECT sealed FROM offline_archive WHERE target=?1 ORDER BY ts ASC") {
            if let Ok(rows) = stmt.query_map(params![target], |r| r.get::<_, String>(0)) {
                for r in rows.flatten() {
                    out.push(r);
                }
            }
        }
        let _ = self.conn.execute("DELETE FROM offline_archive WHERE target=?1", params![target]);
        out
    }

    pub fn offline_count(&self) -> i64 {
        self.conn
            .query_row("SELECT COUNT(*) FROM offline_archive", [], |r| r.get(0))
            .unwrap_or(0)
    }

    /// 只记录「这个人见过」，不覆盖已有可用地址。
    /// 入站连接的源地址带的是对方的临时端口，拿来回连必然失败，
    /// 所以只有本地还没有地址时才把它填进去。
    pub fn upsert_contact_soft(&self, peer_id: &str, public_key: &str, addr: &str, name: Option<&str>) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO contacts(peer_id,name,addr,public_key,last_seen) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(peer_id) DO UPDATE SET
               addr=CASE WHEN contacts.addr IS NULL OR contacts.addr='' THEN excluded.addr ELSE contacts.addr END,
               last_seen=excluded.last_seen,
               name=COALESCE(excluded.name, contacts.name),
               public_key=excluded.public_key",
            params![peer_id, name, addr, public_key, crate::now()],
        )?;
        Ok(())
    }

    pub fn contacts(&self) -> rusqlite::Result<Vec<Contact>> {
        let mut stmt = self
            .conn
            .prepare("SELECT peer_id,name,addr,public_key,last_seen FROM contacts")?;
        let rows = stmt.query_map([], |r| {
            Ok(Contact {
                peer_id: r.get(0)?,
                name: r.get(1)?,
                addr: r.get(2)?,
                public_key: r.get(3)?,
                last_seen: r.get(4)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn insert_message(
        &self,
        uuid: &str,
        conv: &str,
        sender: &str,
        sender_public: &str,
        seq: i64,
        kind: &str,
        body: &str,
        sig: &str,
        state: &str,
    ) -> rusqlite::Result<bool> {
        self.insert_message_at(uuid, conv, sender, sender_public, seq, kind, body, sig, state, None, None)
    }

    /// 带原始时间戳写入。created_at 必须存「签名里的那个 ts」，
    /// 否则从库里读出来重建 SignedMessage 会验签失败——这是同步推送曾经丢消息的根因。
    #[allow(clippy::too_many_arguments)]
    pub fn insert_message_at(
        &self,
        uuid: &str,
        conv: &str,
        sender: &str,
        sender_public: &str,
        seq: i64,
        kind: &str,
        body: &str,
        sig: &str,
        state: &str,
        signed_ts: Option<i64>,
        signed_hlc: Option<&str>,
    ) -> rusqlite::Result<bool> {
        // hlc 一旦进了签名就必须原样落库，不能再生成一个新的，否则重建后验签必失败
        let hlc = match signed_hlc {
            Some(h) if !h.is_empty() => h.to_string(),
            _ => hlc_now(&sender[..sender.len().min(8)]),
        };
        let meta: crate::proto::MessageBody = serde_json::from_str(body).unwrap_or_default();
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO messages(uuid,conv,sender,sender_public,seq,kind,body,sig,state,created_at,hlc,thread,expires_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![uuid, conv, sender, sender_public, seq, kind, body, sig, state, signed_ts.unwrap_or_else(crate::now), hlc, meta.thread, meta.expires_at],
        )?;
        Ok(n > 0)
    }

    /// 带冲突合并的写入：同一 uuid 已存在时比较 hlc，新的赢。
    /// 这样两端同时改一条消息，也不会出现「谁最后同步谁赢」的随机结果。
    pub fn merge_message(
        &self,
        uuid: &str,
        conv: &str,
        sender: &str,
        sender_public: &str,
        seq: i64,
        kind: &str,
        body: &str,
        sig: &str,
        state: &str,
        incoming_hlc: Option<&str>,
        signed_ts: Option<i64>,
    ) -> rusqlite::Result<MergeOutcome> {
        let incoming = match incoming_hlc {
            Some(h) if !h.is_empty() => h.to_string(),
            _ => hlc_now(&sender[..sender.len().min(8)]),
        };
        let existing: Option<(String, String, String, i64, i64, String, String)> = self
            .conn
            .query_row(
                "SELECT hlc, body, sig, seq, created_at, sender, sender_public FROM messages WHERE uuid=?1",
                params![uuid],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                    ))
                },
            )
            .optional()?;
        match existing {
            None => {
                let meta: crate::proto::MessageBody = serde_json::from_str(body).unwrap_or_default();
                let n = self.conn.execute(
                    "INSERT OR IGNORE INTO messages(uuid,conv,sender,sender_public,seq,kind,body,sig,state,created_at,hlc,thread,expires_at)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                    params![uuid, conv, sender, sender_public, seq, kind, body, sig, state, crate::now(), incoming, meta.thread, meta.expires_at],
                )?;
                Ok(if n > 0 { MergeOutcome::Inserted } else { MergeOutcome::Kept })
            }
            Some((old_hlc, old_body, old_sig, old_seq, old_ts, old_sender, old_sp)) => {
                if old_body == body {
                    return Ok(MergeOutcome::Kept);
                }
                // 本地这条如果自己都验不过（被人直接改库、或传输中损坏），就没有资格参与比大小
                let local_intact = crate::proto::SignedMessage {
                    uuid: uuid.to_string(),
                    seq: old_seq,
                    ts: old_ts,
                    sender: old_sender,
                    sender_public: old_sp,
                    body: serde_json::from_str::<crate::proto::MessageBody>(&old_body).unwrap_or(
                        crate::proto::MessageBody { conv: String::new(), text: String::new(), kind: String::new(), ..Default::default() },
                    ),
                    signature: old_sig.clone(),
                    hlc: Some(old_hlc.clone()),
                    pow: None,
                }
                .verify();
                if !local_intact {
                    self.conn.execute(
                        "UPDATE messages SET body=?2, sig=?3, hlc=?4, seq=?5, sender_public=?6 WHERE uuid=?1",
                        params![uuid, body, sig, incoming, seq, sender_public],
                    )?;
                    let _ = self.conn.execute(
                        "INSERT INTO sync_conflicts(uuid,conv,winner,loser_hlc,win_hlc,ts) VALUES (?1,?2,?3,?4,?5,?6)",
                        params![uuid, conv, "repair", old_hlc, incoming, crate::now()],
                    );
                    return Ok(MergeOutcome::Replaced);
                }
                let incoming_digest = digest_of(body, sig);
                let old_digest = digest_of(&old_body, &old_sig);
                // hlc 相同时按内容摘要决胜负：双方独立计算也一定得到同一个赢家，避免来回推
                let incoming_wins = if incoming == old_hlc {
                    incoming_digest > old_digest
                } else {
                    hlc_newer(&incoming, &old_hlc)
                };
                if incoming_wins {
                    self.conn.execute(
                        "UPDATE messages SET body=?2, sig=?3, hlc=?4, seq=?5, sender_public=?6 WHERE uuid=?1",
                        params![uuid, body, sig, incoming, seq, sender_public],
                    )?;
                    let _ = self.conn.execute(
                        "INSERT INTO sync_conflicts(uuid,conv,winner,loser_hlc,win_hlc,ts) VALUES (?1,?2,?3,?4,?5,?6)",
                        params![uuid, conv, "incoming", old_hlc, incoming, crate::now()],
                    );
                    let _ = old_sig;
                    Ok(MergeOutcome::Replaced)
                } else {
                    let _ = self.conn.execute(
                        "INSERT INTO sync_conflicts(uuid,conv,winner,loser_hlc,win_hlc,ts) VALUES (?1,?2,?3,?4,?5,?6)",
                        params![uuid, conv, "local", incoming, old_hlc, crate::now()],
                    );
                    Ok(MergeOutcome::Kept)
                }
            }
        }
    }

    /// 取出某条消息的 hlc（同步时带给对方，让对方自己判胜负）
    pub fn hlc_of(&self, uuid: &str) -> Option<String> {
        self.conn
            .query_row("SELECT hlc FROM messages WHERE uuid=?1", params![uuid], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    /// 最近 n 条消息的 (uuid, hlc) 摘要，同步时用来互相对账
    pub fn recent_fingerprints(&self, limit: i64) -> Vec<(String, String, String)> {
        let mut stmt = match self
            .conn
            .prepare("SELECT uuid, hlc, body, sig FROM messages ORDER BY hlc DESC LIMIT ?1")
        {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map(params![limit], |r| {
            let uuid: String = r.get(0)?;
            let hlc: String = r.get(1)?;
            let body: String = r.get(2)?;
            let sig: String = r.get(3)?;
            Ok((uuid, hlc, digest_of(&body, &sig)))
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => vec![],
        }
    }

    /// 只取某个会话的最近摘要（同步对账用；不要把其他好友的聊天 UUID/摘要暴露给对端）
    pub fn recent_fingerprints_conv(&self, conv: &str, limit: i64) -> Vec<(String, String, String)> {
        let mut stmt = match self
            .conn
            .prepare("SELECT uuid, hlc, body, sig FROM messages WHERE conv=?1 ORDER BY hlc DESC LIMIT ?2")
        {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map(params![conv, limit], |r| {
            let uuid: String = r.get(0)?;
            let hlc: String = r.get(1)?;
            let body: String = r.get(2)?;
            let sig: String = r.get(3)?;
            Ok((uuid, hlc, digest_of(&body, &sig)))
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => vec![],
        }
    }

    /// 中继去重表：见过的信封摘要落库，重启后也不会重复转发
    pub fn relay_seen(&self, digest: &str) -> bool {
        self.conn
            .query_row("SELECT 1 FROM relay_seen WHERE digest=?1", params![digest], |_| Ok(()))
            .is_ok()
    }

    pub fn mark_relay_seen(&self, digest: &str) {
        let _ = self.conn.execute(
            "INSERT OR IGNORE INTO relay_seen(digest, ts) VALUES (?1, ?2)",
            params![digest, crate::now()],
        );
        // 只保留最近 5000 条，防止表无限膨胀
        let _ = self.conn.execute(
            "DELETE FROM relay_seen WHERE digest NOT IN (SELECT digest FROM relay_seen ORDER BY ts DESC LIMIT 5000)",
            [],
        );
    }

    /// 记录某条消息的工作量证明（`bits:nonce`）。重建 SignedMessage 时必须带上，
    /// 否则对方按新规则会以「缺 PoW」拒收。
    pub fn set_message_pow(&self, uuid: &str, pow_db: &str) {
        let _ = self.conn.execute(
            "UPDATE messages SET pow=?2 WHERE uuid=?1 AND (pow IS NULL OR pow='')",
            params![uuid, pow_db],
        );
    }

    /// presence：记录对方心跳时间（只接受合理时间窗内的心跳，调用方先判断）
    pub fn set_last_seen(&self, peer_id: &str, ts: i64) {
        let _ = self.conn.execute(
            "UPDATE contacts SET last_seen=?2 WHERE peer_id=?1",
            params![peer_id, ts],
        );
    }

    /// 取一条消息在本机库里所属的会话键（单聊是对方 peer_id，群聊是群 id）
    pub fn message_conv(&self, uuid: &str) -> Option<String> {
        self.conn
            .query_row("SELECT conv FROM messages WHERE uuid=?1", params![uuid], |r| r.get::<_, String>(0))
            .ok()
    }

    pub fn message_pow(&self, uuid: &str) -> String {
        self.conn
            .query_row("SELECT pow FROM messages WHERE uuid=?1", params![uuid], |r| r.get::<_, String>(0))
            .unwrap_or_default()
    }

    /// 按 uuid 取完整消息（补齐字段后可直接重建成 SignedMessage）
    #[allow(clippy::type_complexity)]
    pub fn message_full(&self, uuid: &str) -> Option<(String, String, String, String, i64, i64, String)> {
        self.conn
            .query_row(
                "SELECT body,sig,sender,sender_public,seq,created_at,hlc FROM messages WHERE uuid=?1",
                params![uuid],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, String>(6)?,
                    ))
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    /// 按 hlc 取的增量消息：比 seq 更靠谱（跨设备时钟可比）
    pub fn messages_since_hlc(&self, conv: &str, after_hlc: &str, limit: i64) -> Vec<(String, String, String, String, String, i64, i64, String)> {
        let mut stmt = match self.conn.prepare(
            "SELECT uuid,body,sig,sender,sender_public,seq,created_at,hlc FROM messages
             WHERE conv=?1 AND hlc>?2 AND state != 'failed'
               AND (expires_at = 0 OR expires_at > strftime('%s','now')) ORDER BY hlc ASC LIMIT ?3",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map(params![conv, after_hlc, limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, String>(7)?,
            ))
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => vec![],
        }
    }

    /// 每个会话当前最大 hlc（同步游标用）
    pub fn max_hlc(&self, conv: &str) -> String {
        self.conn
            .query_row(
                "SELECT COALESCE(MAX(hlc),'') FROM messages WHERE conv=?1",
                params![conv],
                |r| r.get(0),
            )
            .unwrap_or_default()
    }

    /// 与某个 peer 就某个会话的同步进度（推过到哪儿）
    pub fn peer_cursor(&self, peer_id: &str, conv: &str) -> (i64, String) {
        self.conn
            .query_row(
                "SELECT seq, hlc FROM peer_sync_state WHERE peer_id=?1 AND conv=?2",
                params![peer_id, conv],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or((0, String::new()))
    }

    pub fn set_peer_cursor(&self, peer_id: &str, conv: &str, seq: i64, hlc: &str) {
        let _ = self.conn.execute(
            "INSERT INTO peer_sync_state(peer_id,conv,seq,hlc,updated_at) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(peer_id,conv) DO UPDATE SET seq=excluded.seq, hlc=excluded.hlc, updated_at=excluded.updated_at",
            params![peer_id, conv, seq, hlc, crate::now()],
        );
    }

    /// 某会话所有消息（按 hlc 排，给界面用，保证同秒消息不乱）
    pub fn conv_messages_ordered(&self, conv: &str, limit: i64) -> Vec<(String, String, String, i64, String)> {
        let mut stmt = match self.conn.prepare(
            "SELECT uuid,sender,body,created_at,hlc FROM messages WHERE conv=?1 ORDER BY hlc ASC LIMIT ?2",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map(params![conv, limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
            ))
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => vec![],
        }
    }

    pub fn public_key_of(&self, peer_id: &str) -> Option<String> {
        self.conn
            .query_row("SELECT public_key FROM contacts WHERE peer_id=?1", params![peer_id], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn remove_contact(&self, peer_id: &str) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM contacts WHERE peer_id=?1", params![peer_id])?;
        Ok(())
    }

    pub fn remove_member(&self, group_id: &str, peer_id: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "DELETE FROM group_members WHERE group_id=?1 AND peer_id=?2",
            params![group_id, peer_id],
        )?;
        Ok(())
    }

    /// 文件夹共享：新增/更新一条共享记录
    pub fn save_share(&self, id: &str, path: &str, name: &str, mode: &str, allowed_json: &str) {
        let _ = self.conn.execute(
            "INSERT INTO folder_shares(id,path,name,mode,allowed,created_at,owner) VALUES (?1,?2,?3,?4,?5,?6,'')
             ON CONFLICT(id) DO UPDATE SET path=excluded.path, name=excluded.name, mode=excluded.mode, allowed=excluded.allowed",
            params![id, path, name, mode, allowed_json, crate::now()],
        );
    }

    pub fn shares(&self) -> Vec<(String, String, String, String, String, i64)> {
        let mut stmt = match self.conn.prepare("SELECT id,path,name,mode,allowed,created_at FROM folder_shares ORDER BY created_at DESC") {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)));
        match rows { Ok(rows) => rows.filter_map(|r| r.ok()).collect(), Err(_) => vec![] }
    }

    pub fn share(&self, id: &str) -> Option<(String, String, String, String, String, i64)> {
        self.shares().into_iter().find(|s| s.0 == id)
    }

    pub fn remove_share(&self, id: &str) {
        let _ = self.conn.execute("DELETE FROM folder_shares WHERE id=?1", params![id]);
    }

    /// 彻底删掉本地的某个群（被踢/退群后不再显示）
    pub fn delete_group(&self, group_id: &str) {
        let _ = self.conn.execute("DELETE FROM group_members WHERE group_id=?1", params![group_id]);
        let _ = self.conn.execute("DELETE FROM group_key_wraps WHERE group_id=?1", params![group_id]);
        let _ = self.conn.execute("DELETE FROM groups WHERE id=?1", params![group_id]);
    }

    /// 禁言 / 解除禁言。until=0 表示一直禁到手动解除。
    pub fn set_member_muted(&self, group_id: &str, peer_id: &str, muted: bool, until: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE group_members SET muted=?3, muted_until=?4 WHERE group_id=?1 AND peer_id=?2",
            params![group_id, peer_id, if muted { 1 } else { 0 }, until],
        )?;
        Ok(())
    }

    /// 查某成员当前是否处于禁言（含到期判定）
    pub fn member_muted(&self, group_id: &str, peer_id: &str) -> bool {
        let row: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT muted, muted_until FROM group_members WHERE group_id=?1 AND peer_id=?2",
                params![group_id, peer_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        match row {
            Some((m, until)) if m != 0 => until == 0 || until > crate::now(),
            _ => false,
        }
    }

    pub fn recent_conflicts(&self, limit: i64) -> Vec<(String, String, String, String, i64)> {
        let mut stmt = match self.conn.prepare(
            "SELECT uuid,conv,winner,win_hlc,ts FROM sync_conflicts ORDER BY id DESC LIMIT ?1",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map(params![limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
            ))
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => vec![],
        }
    }

    /// 取出某会话在 seq 之后的消息，用于上线增量同步
    /// 清理已到期的阅后即焚消息（Signal 式消失消息），返回删除条数
    pub fn purge_expired(&self) -> usize {
        let now = crate::now();
        self.conn.execute("DELETE FROM messages WHERE expires_at > 0 AND expires_at <= ?1", params![now]).unwrap_or(0)
    }

    pub fn messages_since(&self, conv: &str, after_seq: i64, limit: i64) -> Vec<(String, String, String, String, String, i64, i64)> {
        let mut stmt = match self.conn.prepare(
            "SELECT uuid,body,sig,sender,sender_public,seq,created_at FROM messages
             WHERE conv=?1 AND seq>?2 AND (expires_at = 0 OR expires_at > strftime('%s','now')) ORDER BY seq ASC LIMIT ?3",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map(params![conv, after_seq, limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
            ))
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => vec![],
        }
    }

    /// 取某会话最近 limit 条未过期消息（按 seq 升序返回）。
    /// 用于 UI 会话页 / 会话预览：避免长会话只显示最早的 200 条而看不到新消息。
    pub fn messages_recent(&self, conv: &str, limit: i64) -> Vec<(String, String, String, String, String, i64, i64, String)> {
        let mut stmt = match self.conn.prepare(
            "SELECT uuid,body,sig,sender,sender_public,seq,created_at,state FROM messages
             WHERE conv=?1 AND (expires_at = 0 OR expires_at > strftime('%s','now')) ORDER BY seq DESC LIMIT ?2",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map(params![conv, limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, String>(7)?,
            ))
        });
        let mut out: Vec<_> = match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => return vec![],
        };
        out.reverse();
        out
    }

    /// 取某个话题的根消息 + 全部回复（即使根消息已不在最近 200 条窗口内）
    pub fn thread_messages(&self, conv: &str, root: &str, limit: i64) -> Vec<(String, String, String, String, String, i64, i64, String)> {
        let mut stmt = match self.conn.prepare(
            "SELECT uuid,body,sig,sender,sender_public,seq,created_at,state FROM messages
             WHERE conv=?1 AND (uuid=?2 OR thread=?2) AND (expires_at = 0 OR expires_at > strftime('%s','now'))
             ORDER BY seq ASC LIMIT ?3",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map(params![conv, root, limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, String>(7)?,
            ))
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => vec![],
        }
    }

    pub fn conv_cursor(&self, conv: &str) -> i64 {
        self.conn
            .query_row(
                "SELECT COALESCE(MAX(seq),0) FROM messages WHERE conv=?1",
                params![conv],
                |r| r.get(0),
            )
            .unwrap_or(0)
    }

    pub fn set_state(&self, uuid: &str, state: &str) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE messages SET state=?2 WHERE uuid=?1", params![uuid, state])?;
        Ok(())
    }

    pub fn mark_revoked(&self, uuid: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE messages SET revoked=1, state='revoked' WHERE uuid=?1",
            params![uuid],
        )?;
        Ok(())
    }

    pub fn message_state(&self, uuid: &str) -> Option<String> {
        self.conn
            .query_row("SELECT state FROM messages WHERE uuid=?1", params![uuid], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn add_receipt(&self, conv: &str, peer_id: &str, uuid: &str, state: &str) {
        let _ = self.conn.execute(
            "INSERT INTO receipts(conv,peer_id,uuid,state,ts) VALUES (?1,?2,?3,?4,?5)",
            params![conv, peer_id, uuid, state, crate::now()],
        );
    }

    pub fn enqueue_outbox(&self, uuid: &str, conv: &str, to_peer: &str, payload: &str) {
        let _ = self.conn.execute(
            "INSERT INTO pending_outbox(uuid,conv,to_peer,payload,created_at) VALUES (?1,?2,?3,?4,?5)",
            params![uuid, conv, to_peer, payload, crate::now()],
        );
    }

    pub fn pending_count(&self) -> i64 {
        self.conn
            .query_row("SELECT COUNT(*) FROM pending_outbox", [], |r| r.get(0))
            .unwrap_or(0)
    }

    /// 尚未同步给对方的自己消息（离线暂存队列，状态 pending 且未过期）
    pub fn pending_messages_count(&self, sender: &str) -> i64 {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE sender=?1 AND state='pending' AND (expires_at = 0 OR expires_at > strftime('%s','now'))",
                params![sender],
                |r| r.get(0),
            )
            .unwrap_or(0)
    }

    pub fn add_upload_task(&self, path: &str, hash: &str, hosted: &str, state: &str) {
        let _ = self.conn.execute(
            "INSERT INTO upload_tasks(path,hash,hosted,state,created_at) VALUES (?1,?2,?3,?4,?5)",
            params![path, hash, hosted, state, crate::now()],
        );
    }

    pub fn is_revoked(&self, public_key: &str) -> bool {
        self.conn
            .query_row("SELECT 1 FROM revoked_keys WHERE public_key=?1", params![public_key], |_| Ok(()))
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    pub fn add_revoked(&self, public_key: &str, statement: &str) {
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO revoked_keys(public_key,statement,ts) VALUES (?1,?2,?3)",
            params![public_key, statement, crate::now()],
        );
    }

    pub fn upsert_group(&self, g: &GroupRow) -> rusqlite::Result<()> {
        let ts = crate::now();
        let _ = ts;
        self.conn.execute(
            "INSERT INTO groups(id,name,owner_pub,version,ts,mode,meta_json,signature)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, owner_pub=excluded.owner_pub,
             version=excluded.version, ts=excluded.ts, mode=excluded.mode,
             meta_json=excluded.meta_json, signature=excluded.signature",
            params![g.id, g.name, g.owner_pub, g.version, g.ts, g.mode, g.meta_json, g.signature],
        )?;
        Ok(())
    }

    pub fn groups(&self) -> Vec<GroupRow> {
        let mut stmt = match self
            .conn
            .prepare("SELECT id,name,owner_pub,version,ts,mode,meta_json,signature FROM groups")
        {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map([], |r| {
            Ok(GroupRow {
                id: r.get(0)?,
                name: r.get(1)?,
                owner_pub: r.get(2)?,
                version: r.get(3)?,
                ts: r.get(4)?,
                mode: r.get(5)?,
                meta_json: r.get(6)?,
                signature: r.get(7)?,
            })
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => vec![],
        }
    }

    pub fn add_member(&self, group_id: &str, m: &MemberRow) {
        let _ = self.conn.execute(
            "INSERT INTO group_members(group_id,peer_id,public_key,title,role,addr)
             VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(group_id,peer_id) DO UPDATE SET public_key=excluded.public_key,
             title=excluded.title, role=excluded.role, addr=excluded.addr",
            params![group_id, m.peer_id, m.public_key, m.title, m.role, m.addr],
        );
    }

    pub fn set_member_role(&self, group_id: &str, peer_id: &str, role: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE group_members SET role=?3 WHERE group_id=?1 AND peer_id=?2",
            params![group_id, peer_id, role],
        )?;
        Ok(())
    }

    pub fn member_public(&self, group_id: &str, peer_id: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT public_key FROM group_members WHERE group_id=?1 AND peer_id=?2",
                params![group_id, peer_id],
                |r| r.get::<_, String>(0),
            )
            .ok()
    }

    pub fn members(&self, group_id: &str) -> Vec<MemberRow> {
        let mut stmt = match self.conn.prepare(
            "SELECT peer_id,public_key,title,role,addr FROM group_members WHERE group_id=?1",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map(params![group_id], |r| {
            Ok(MemberRow {
                peer_id: r.get(0)?,
                public_key: r.get(1)?,
                title: r.get(2)?,
                role: r.get(3)?,
                addr: r.get(4)?,
            })
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => vec![],
        }
    }

    /// 对方的公钥用「我自己的私钥」封起来落盘（收消息时按它核对发送者）
    pub fn set_contact_pub_sealed(&self, peer_id: &str, sealed: &str) {
        let _ = self.conn.execute(
            "UPDATE contacts SET public_key_sealed=?2 WHERE peer_id=?1",
            params![peer_id, sealed],
        );
    }
    pub fn contact_pub_sealed(&self, peer_id: &str) -> String {
        self.conn
            .query_row("SELECT public_key_sealed FROM contacts WHERE peer_id=?1", params![peer_id], |r| r.get::<_, String>(0))
            .unwrap_or_default()
    }

    // ---- SimpleX 式群密钥包裹 ----
    pub fn set_contact_wrap_pub(&self, peer_id: &str, wp: &str) {
        let _ = self.conn.execute(
            "UPDATE contacts SET wrap_pub=?2 WHERE peer_id=?1",
            params![peer_id, wp],
        );
    }
    pub fn contact_wrap_pub(&self, peer_id: &str) -> String {
        self.conn
            .query_row("SELECT wrap_pub FROM contacts WHERE peer_id=?1", params![peer_id], |r| r.get::<_, String>(0))
            .unwrap_or_default()
    }
    pub fn set_group_content_key(&self, gid: &str, key_hex: &str) {
        let _ = self.conn.execute("UPDATE groups SET content_key=?2 WHERE id=?1", params![gid, key_hex]);
    }
    pub fn group_content_key(&self, gid: &str) -> String {
        self.conn
            .query_row("SELECT content_key FROM groups WHERE id=?1", params![gid], |r| r.get::<_, String>(0))
            .unwrap_or_default()
    }
    pub fn put_group_wrap(&self, gid: &str, peer_id: &str, wrapped: &str) {
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO group_key_wraps(group_id,peer_id,wrapped,ts) VALUES (?1,?2,?3,?4)",
            params![gid, peer_id, wrapped, crate::now()],
        );
    }
    pub fn group_wrap_for(&self, gid: &str, peer_id: &str) -> Option<String> {
        self.conn
            .query_row("SELECT wrapped FROM group_key_wraps WHERE group_id=?1 AND peer_id=?2", params![gid, peer_id], |r| r.get::<_, String>(0))
            .ok()
    }
    pub fn group_wrap_count(&self, gid: &str) -> i64 {
        self.conn
            .query_row("SELECT COUNT(*) FROM group_key_wraps WHERE group_id=?1", params![gid], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
    }

    pub fn recent_events(&self, limit: i64) -> Vec<(String, String, i64)> {
        let mut stmt = match self
            .conn
            .prepare("SELECT kind,detail,ts FROM event_log ORDER BY id DESC LIMIT ?1")
        {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map(params![limit], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => vec![],
        }
    }

    pub fn save_transfer(&self, uuid: &str, meta_json: &str, got_json: &str) {
        let _ = self.conn.execute(
            "INSERT INTO file_transfers(uuid,meta_json,got_json,updated_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(uuid) DO UPDATE SET got_json=excluded.got_json, updated_at=excluded.updated_at",
            params![uuid, meta_json, got_json, crate::now()],
        );
    }

    pub fn load_transfer(&self, uuid: &str) -> Option<(String, String)> {
        self.conn
            .query_row(
                "SELECT meta_json,got_json FROM file_transfers WHERE uuid=?1",
                params![uuid],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn drop_transfer(&self, uuid: &str) {
        let _ = self.conn.execute("DELETE FROM file_transfers WHERE uuid=?1", params![uuid]);
    }

    pub fn save_remote_session(&self, s: &crate::remote::RemoteSession) {
        let _ = self.conn.execute(
            "INSERT INTO remote_sessions(session_id,invite_id,host_peer,guest_peer,permission,state,started_at,expires_at,consumed,input_actions)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
             ON CONFLICT(session_id) DO UPDATE SET state=excluded.state, consumed=excluded.consumed,
             input_actions=excluded.input_actions",
            params![
                s.session_id, s.invite_id, s.host_peer, s.guest_peer,
                s.permission.as_str(),
                format!("{:?}", s.state).to_lowercase(),
                s.started_at, s.expires_at, s.consumed as i32, s.input_actions
            ],
        );
    }

    /// 按 session_id 取完整远控会话（给 sync 里的输入/截屏/编码帧/剪贴板统一校验用）
    pub fn remote_session(&self, session_id: &str) -> Option<crate::remote::RemoteSession> {
        use crate::remote::{Permission, RemoteSession, SessionState};
        let mut stmt = self.conn.prepare(
            "SELECT session_id,invite_id,host_peer,guest_peer,permission,state,started_at,expires_at,consumed,input_actions
             FROM remote_sessions WHERE session_id=?1",
        ).ok()?;
        stmt.query_row([session_id], |r| {
            let perm_s: String = r.get(4)?;
            let state_s: String = r.get(5)?;
            let permission = match perm_s.as_str() {
                "control" => Permission::Control,
                "temp_control" => Permission::TempControl,
                _ => Permission::ViewOnly,
            };
            let state = match state_s.as_str() {
                "invited" => SessionState::Invited,
                "accepted" => SessionState::Accepted,
                "active" => SessionState::Active,
                "ended" => SessionState::Ended,
                "denied" => SessionState::Denied,
                _ => SessionState::Expired,
            };
            Ok(RemoteSession {
                session_id: r.get(0)?,
                invite_id: r.get(1)?,
                host_peer: r.get(2)?,
                guest_peer: r.get(3)?,
                permission,
                state,
                started_at: r.get(6)?,
                expires_at: r.get(7)?,
                consumed: r.get::<_, i64>(8)? != 0,
                input_actions: r.get::<_, i64>(9)? as u32,
            })
        }).ok()
    }

    pub fn remote_sessions(&self) -> Vec<(String, String, String, String, String, i64, bool, i64)> {
        let mut stmt = match self.conn.prepare(
            "SELECT session_id,host_peer,guest_peer,permission,state,expires_at,consumed,input_actions FROM remote_sessions",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get::<_, i64>(6).unwrap_or(0) != 0, r.get(7)?))
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => vec![],
        }
    }

    // ---------- 15 条扩展：联系人 / 未读 / 搜索 / 删除 / 表情包 / 待发队列 ----------

    /// 给联系人改备注名（只改本地显示，不动公钥）
    pub fn set_contact_name(&self, peer_id: &str, name: &str) {
        let _ = self.conn.execute("UPDATE contacts SET name=?1 WHERE peer_id=?2", [name, peer_id]);
        let _ = self.conn.execute("UPDATE public_keys SET name=?1 WHERE peer_id=?2", [name, peer_id]);
    }

    /// 未读数：对方发来的、序号超过已读游标、未被本地删除的消息条数
    pub fn unread_count(&self, conv: &str, me: &str) -> i64 {
        let cursor = self.read_cursor(conv);
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE conv=?1 AND sender<>?2 AND seq>?3 AND user_deleted=0",
                rusqlite::params![conv, me, cursor],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
    }

    /// 已读游标推进到该会话最新序号
    pub fn mark_read(&self, conv: &str) -> i64 {
        let max: i64 = self
            .conn
            .query_row("SELECT COALESCE(MAX(seq),0) FROM messages WHERE conv=?1", [conv], |r| r.get(0))
            .unwrap_or(0);
        self.set_cursor(conv, max);
        max
    }

    /// 已读游标（与「我已收到的最大序号」不是一回事，后者是 conv_cursor）
    pub fn read_cursor(&self, conv: &str) -> i64 {
        self.conn
            .query_row("SELECT COALESCE(seq,0) FROM conv_cursors WHERE conv=?1", [conv], |r| r.get(0))
            .unwrap_or(0)
    }

    pub fn set_cursor(&self, conv: &str, seq: i64) {
        let _ = self.conn.execute(
            "INSERT INTO conv_cursors(conv,seq) VALUES(?1,?2)
             ON CONFLICT(conv) DO UPDATE SET seq=MAX(seq, excluded.seq)",
            rusqlite::params![conv, seq],
        );
    }

    /// 本地全文搜索（会话内或全局），只搜未删除消息
    pub fn search(&self, keyword: &str, conv: Option<&str>, limit: i64) -> Vec<SearchHit> {
        let escaped = keyword.replace('%', "\\%");
        let pat = format!("%{}%", escaped);
        let mut out = Vec::new();
        let sql_all = "SELECT conv,sender,uuid,body,created_at FROM messages
                       WHERE body LIKE ?1 ESCAPE '\\' AND user_deleted=0 ORDER BY created_at DESC LIMIT ?2";
        let sql_conv = "SELECT conv,sender,uuid,body,created_at FROM messages
                        WHERE body LIKE ?1 ESCAPE '\\' AND user_deleted=0 AND conv=?3 ORDER BY created_at DESC LIMIT ?2";
        let map = |r: &rusqlite::Row| -> rusqlite::Result<SearchHit> {
            Ok(SearchHit {
                conv: r.get(0)?,
                sender: r.get(1)?,
                uuid: r.get(2)?,
                body: r.get(3)?,
                ts: r.get(4)?,
            })
        };
        match conv {
            Some(c) => {
                if let Ok(mut st) = self.conn.prepare(sql_conv) {
                    if let Ok(rows) = st.query_map(rusqlite::params![pat, limit, c], |r| map(r)) {
                        out.extend(rows.flatten());
                    }
                }
            }
            None => {
                if let Ok(mut st) = self.conn.prepare(sql_all) {
                    if let Ok(rows) = st.query_map(rusqlite::params![pat, limit], |r| map(r)) {
                        out.extend(rows.flatten());
                    }
                }
            }
        }
        out
    }

    /// 单条本地删除：只打标记，不通知对方
    pub fn delete_local(&self, uuid: &str) -> bool {
        let n = self
            .conn
            .execute("UPDATE messages SET user_deleted=1 WHERE uuid=?1 AND revoked=0", [uuid])
            .unwrap_or(0);
        n > 0
    }

    /// 编辑消息体：写入新正文与新签名（旧内容不再保留在库中，但对方可有历史版本）
    pub fn replace_body(&self, uuid: &str, body: &str, sig: &str) -> bool {
        let n = self
            .conn
            .execute(
                "UPDATE messages SET body=?1, sig=?2, state='sent' WHERE uuid=?3 AND revoked=0",
                rusqlite::params![body, sig, uuid],
            )
            .unwrap_or(0);
        n > 0
    }

    /// 表情包入库
    pub fn emoji_add(&self, hash: &str, path: &str, group: &str) {
        let _ = self.conn.execute(
            "INSERT INTO emojis(hash,path,group_name,created_at) VALUES(?1,?2,?3,?4)
             ON CONFLICT(hash) DO UPDATE SET path=excluded.path",
            rusqlite::params![hash, path, group, crate::now()],
        );
    }

    pub fn emojis(&self) -> Vec<(String, String, String)> {
        let mut st = match self.conn.prepare("SELECT hash,path,COALESCE(group_name,'') FROM emojis ORDER BY created_at DESC") {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// 清理表情包索引里已丢失文件的记录
    pub fn emoji_gc(&self) -> usize {
        let list = self.emojis();
        let mut n = 0;
        for (hash, path, _) in list {
            if !std::path::Path::new(&path).exists() {
                let _ = self.conn.execute("DELETE FROM emojis WHERE hash=?1", [&hash]);
                n += 1;
            }
        }
        n
    }

    /// 待发队列：取一批要重试的
    pub fn pending_batch(&self, limit: i64) -> Vec<(String, String, String, String, i64)> {
        let mut st = match self.conn.prepare(
            "SELECT uuid,conv,to_peer,payload,attempts FROM pending_outbox WHERE attempts<6 ORDER BY id LIMIT ?1",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        st.query_map([limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    pub fn bump_attempt(&self, uuid: &str) -> i64 {
        let _ = self.conn.execute("UPDATE pending_outbox SET attempts=attempts+1 WHERE uuid=?1", [uuid]);
        self.conn
            .query_row("SELECT attempts FROM pending_outbox WHERE uuid=?1", [uuid], |r| r.get(0)).unwrap_or(6)
    }

    pub fn drop_pending(&self, uuid: &str) {
        let _ = self.conn.execute("DELETE FROM pending_outbox WHERE uuid=?1", [uuid]);
    }

    /// 会话导出用的连续消息（按时间正序）
    pub fn conv_messages(&self, conv: &str, limit: i64) -> Vec<SearchHit> {
        let mut st = match self.conn.prepare(
            "SELECT conv,sender,uuid,body,created_at FROM messages
             WHERE conv=?1 AND user_deleted=0 ORDER BY created_at ASC, id ASC LIMIT ?2",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        st.query_map(rusqlite::params![conv, limit], |r| {
            Ok(SearchHit {
                conv: r.get(0)?,
                sender: r.get(1)?,
                uuid: r.get(2)?,
                body: r.get(3)?,
                ts: r.get(4)?,
            })
        })
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    /// 统计（界面概览用）
    pub fn stats(&self) -> (i64, i64, i64, i64) {
        let m = self.conn.query_row("SELECT COUNT(*) FROM messages WHERE user_deleted=0", [], |r| r.get(0)).unwrap_or(0);
        let f = self.conn.query_row("SELECT COUNT(*) FROM messages WHERE kind='file'", [], |r| r.get(0)).unwrap_or(0);
        let g = self.conn.query_row("SELECT COUNT(*) FROM groups", [], |r| r.get(0)).unwrap_or(0);
        let c = self.conn.query_row("SELECT COUNT(*) FROM contacts", [], |r| r.get(0)).unwrap_or(0);
        (m, f, g, c)
    }

    /// 清空会话（物理删除，谨慎使用）
    pub fn purge_conv(&self, conv: &str) -> usize {
        self.conn.execute("DELETE FROM messages WHERE conv=?1", [conv]).unwrap_or(0)
    }

    /// 按时间清理会话里过期的消息
    pub fn purge_before(&self, conv: &str, cutoff: i64) -> usize {
        self.conn
            .execute("DELETE FROM messages WHERE conv=?1 AND created_at<?2", rusqlite::params![conv, cutoff])
            .unwrap_or(0)
    }

    pub fn message_count(&self) -> i64 {
        self.conn
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
            .unwrap_or(0)
    }
}

impl Store {
    // ---- 一次性邀请码（借鉴 SimpleX 的一次性标识：不暴露永久网络 ID 也能建立联系）----
    pub fn create_invite(&self) -> String {
        let _ = self.conn.execute("CREATE TABLE IF NOT EXISTS invites(token TEXT PRIMARY KEY, created INTEGER)", []);
        let mut t = [0u8; 16];
        rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut t);
        let token = hex::encode(t);
        let _ = self.conn.execute("INSERT INTO invites(token,created) VALUES (?1,?2)", params![token, crate::now()]);
        token
    }
    /// 用掉一个邀请码：存在且未过期则删除并返回 true（一次性）
    pub fn consume_invite(&self, token: &str) -> bool {
        let _ = self.conn.execute("CREATE TABLE IF NOT EXISTS invites(token TEXT PRIMARY KEY, created INTEGER)", []);
        let created: Option<i64> = self.conn.query_row("SELECT created FROM invites WHERE token=?1", params![token], |r| r.get(0)).ok();
        if let Some(c) = created {
            let _ = self.conn.execute("DELETE FROM invites WHERE token=?1", params![token]);
            return crate::now() - c <= 3600;
        }
        false
    }
}

impl Store {
    pub fn ratchet_get(&self, ch: &str) -> Option<String> {
        let _ = self.conn.execute("CREATE TABLE IF NOT EXISTS ratchet_state(ch TEXT PRIMARY KEY, state TEXT)", []);
        self.conn.query_row("SELECT state FROM ratchet_state WHERE ch=?1", params![ch], |r| r.get(0)).ok()
    }
    pub fn ratchet_set(&self, ch: &str, state: &str) {
        let _ = self.conn.execute("CREATE TABLE IF NOT EXISTS ratchet_state(ch TEXT PRIMARY KEY, state TEXT)", []);
        let _ = self.conn.execute("INSERT OR REPLACE INTO ratchet_state(ch,state) VALUES (?1,?2)", params![ch, state]);
    }
    /// 已解密明文缓存（P0 安全整改）：落库前用本机私钥派生的密钥加密（ps1:<hex>），
    /// 拿到 fxqe.db 但没有私钥无法直接读出聊天内容；旧版明文缓存读取时自动迁移为密文。
    pub fn plain_cache_get(&self, id: &crate::identity::Identity, uuid: &str) -> Option<String> {
        let _ = self.conn.execute("CREATE TABLE IF NOT EXISTS plain_cache(uuid TEXT PRIMARY KEY, plain TEXT)", []);
        let raw: String = self.conn.query_row("SELECT plain FROM plain_cache WHERE uuid=?1", params![uuid], |r| r.get(0)).ok()?;
        if let Some(hexs) = raw.strip_prefix("ps1:") {
            return id.self_open(hexs);
        }
        // 旧版明文缓存：迁移为加密存储
        self.plain_cache_put(id, uuid, &raw);
        Some(raw)
    }
    pub fn plain_cache_put(&self, id: &crate::identity::Identity, uuid: &str, plain: &str) {
        let sealed = id.self_seal(plain);
        if sealed.is_empty() {
            return;
        }
        let _ = self.conn.execute("CREATE TABLE IF NOT EXISTS plain_cache(uuid TEXT PRIMARY KEY, plain TEXT)", []);
        let _ = self.conn.execute("INSERT OR REPLACE INTO plain_cache(uuid,plain) VALUES (?1,?2)", params![uuid, format!("ps1:{sealed}")]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{Permission, RemoteSession, SessionState};

    #[test]
    fn prune_event_log_keeps_recent_rows() {
        let store = Store::open_memory().unwrap();
        store.log("info", "old-event", "a");
        store.log("info", "new-event", "b");
        store
            .conn
            .execute(
                "UPDATE event_log SET ts=?1 WHERE kind='old-event'",
                params![crate::now() - 40 * 86400],
            )
            .unwrap();
        assert_eq!(store.prune_event_log(30), 1);
        let left: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM event_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 1);
    }

    #[test]
    fn remote_session_roundtrip() {
        let store = Store::open_memory().unwrap();
        let mut s = RemoteSession {
            session_id: "rs-test".into(), invite_id: "inv-1".into(),
            host_peer: "host".into(), guest_peer: "guest".into(),
            permission: Permission::TempControl, state: SessionState::Active,
            started_at: 100, expires_at: crate::now() + 600,
            consumed: false, input_actions: 0,
        };
        store.save_remote_session(&s);
        let got = store.remote_session("rs-test").expect("应能读回会话");
        assert_eq!(got.guest_peer, "guest");
        assert_eq!(got.permission, Permission::TempControl);
        assert!(got.is_active_for_guest("guest"));
        s.consumed = true;
        s.input_actions = 1;
        store.save_remote_session(&s);
        let got = store.remote_session("rs-test").unwrap();
        assert!(got.consumed && got.input_actions == 1);
        assert!(!got.can_input(), "一次性授权消费后不能再输入");
        assert!(store.remote_session("nope").is_none());
    }

    #[test]
    fn thread_and_disappearing_meta_roundtrip() {
        let store = Store::open_memory().unwrap();
        let now = crate::now();
        let body = serde_json::to_string(&crate::proto::MessageBody {
            conv: "c".into(), text: "隐".into(), kind: "text".into(), thread: "root-1".into(), expires_at: now + 60, ..Default::default()
        }).unwrap();
        store.insert_message("u-doom", "c", "me", "pk", 1, "text", &body, "sig", "delivered").unwrap();
        let got: (String, i64) = store.conn.query_row("SELECT thread, expires_at FROM messages WHERE uuid='u-doom'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(got.0, "root-1"); assert_eq!(got.1, now + 60);
        // 已过期的消息在查询与清理中消失
        let old = serde_json::to_string(&crate::proto::MessageBody {
            conv: "c".into(), text: "旧".into(), kind: "text".into(), thread: "".into(), expires_at: now - 5, ..Default::default()
        }).unwrap();
        store.insert_message("u-old", "c", "me", "pk", 2, "text", &old, "sig", "delivered").unwrap();
        assert_eq!(store.messages_since("c", 0, 10).len(), 1);
        assert_eq!(store.purge_expired(), 1);
        let cnt: i64 = store.conn.query_row("SELECT COUNT(*) FROM messages WHERE uuid='u-old'", [], |r| r.get(0)).unwrap();
        assert_eq!(cnt, 0);
    }

    #[test]
    fn recent_messages_returns_latest_window() {
        let store = Store::open_memory().unwrap();
        for seq in 1..=250i64 {
            let body = serde_json::to_string(&crate::proto::MessageBody {
                conv: "c".into(), text: format!("m{seq}"), kind: "text".into(), ..Default::default()
            }).unwrap();
            store.insert_message(&format!("u{seq}"), "c", "me", "pk", seq, "text", &body, "sig", "delivered").unwrap();
        }
        let recent = store.messages_recent("c", 200);
        assert_eq!(recent.len(), 200);
        assert_eq!(recent.first().unwrap().0, "u51");
        assert_eq!(recent.last().unwrap().0, "u250");
        assert_eq!(store.messages_recent("c", 1).last().unwrap().0, "u250");
        // 旧语义（增量同步用）仍从 seq 0 起按升序取最早的 200 条
        assert_eq!(store.messages_since("c", 0, 200).last().unwrap().0, "u200");
        // 更早的话题根 + 最近的话题回复：常规窗口看不到根，但 thread_messages 能取回完整话题
        let root_body = serde_json::to_string(&crate::proto::MessageBody {
            conv: "c".into(), text: "根".into(), kind: "text".into(), ..Default::default()
        }).unwrap();
        store.insert_message("root-old", "c", "me", "pk", 251, "text", &root_body, "sig", "delivered").unwrap();
        for seq in 252..=451i64 {
            let b = serde_json::to_string(&crate::proto::MessageBody {
                conv: "c".into(), text: format!("t{seq}"), kind: "text".into(), thread: "root-old".into(), ..Default::default()
            }).unwrap();
            store.insert_message(&format!("tr{seq}"), "c", "me", "pk", seq, "text", &b, "sig", "delivered").unwrap();
        }
        let recent = store.messages_recent("c", 200);
        assert!(!recent.iter().any(|r| r.0 == "root-old"));
        let thr = store.thread_messages("c", "root-old", 300);
        assert_eq!(thr.len(), 201);
        assert_eq!(thr.first().unwrap().0, "root-old");
        assert_eq!(thr.last().unwrap().0, "tr451");
    }
}
