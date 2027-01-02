//! 应用自身更新与开机自启（PCL2 式：启动时检查、下载校验、直接替换旧文件、下次启动生效）。
//!
//! - 版本源：**国内优先**——jsDelivr CDN / gh-proxy / ghproxy 镜像 / GitHub Pages / raw / Releases API 依次回退；
//!   `FXQE_UPDATE_FEED` 可指定自定义源（镜像 URL 或本地 JSON 文件）
//! - 下载：同一份资产按「直连 GitHub → gh-proxy → ghproxy → ghfast」逐个尝试，每个都校验 SHA-256，
//!   首个校验通过的才用；低速（<4KB/s 持续 60s）自动放弃换下一个源，避免卡死在慢镜像上
//! - 完整性：同 release 的 `SHA256SUMS.txt` 逐文件比对 SHA-256 后才替换
//! - 替换：先把当前可执行文件改名为 `*.old-<时间戳>` 备份，再写入新文件（Windows 允许改名正在运行的 exe）
//! - 离线兜底：`fxqe update --file <下载好的 pc.zip>` 可直接校验并安装本地包
//! - 开机自启：Windows 注册表 Run 项 / Linux `~/.config/autostart/*.desktop` / macOS LaunchAgents
//! - 开关：配置项 `auto_update`（启动时自动检查并更新，默认开）、`autostart`（默认关，用户显式开启）

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::store::Store;

/// 当前版本标签（与 GitHub Release tag 一致，例如 `b3.7.1`）
pub fn current_tag() -> String {
    format!("b{}", env!("CARGO_PKG_VERSION"))
}

/// 静态版本清单（GitHub Pages 上随站点发布，免 API 限流）
pub const VERSION_URL: &str = "https://mtp939.github.io/FXQE/version.json";
/// 兜底的 GitHub Releases API（未登录时 60 次/小时/IP，国内常被限流）
pub const API_URL: &str = "https://api.github.com/repos/MTP939/FXQE/releases/latest";

/// 下载加速镜像前缀：把 `https://github.com/...` 原样拼在后面即可（国内可用性比直连高）
pub(crate) const GH_MIRRORS: [&str; 3] = [
    "https://gh-proxy.com/",
    "https://ghproxy.net/",
    "https://ghfast.top/",
];

/// 版本清单的镜像清单（按「国内能不能打开」排序，越靠前越优先）
pub fn feed_urls() -> Vec<String> {
    if let Some(custom) = std::env::var("FXQE_UPDATE_FEED")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return vec![custom];
    }
    vec![
        // 1) gh-proxy / ghproxy 反代 raw：国内可通、缓存只几分钟，优先于 jsDelivr
        "https://gh-proxy.com/https://raw.githubusercontent.com/MTP939/FXQE/gh-pages/version.json".to_string(),
        "https://ghproxy.net/https://raw.githubusercontent.com/MTP939/FXQE/gh-pages/version.json".to_string(),
        // 2) jsDelivr：国内有节点，但发版后缓存最长 12 小时，放后面兜底
        "https://cdn.jsdelivr.net/gh/MTP939/FXQE@gh-pages/version.json".to_string(),
        // 3) 原始地址
        "https://raw.githubusercontent.com/MTP939/FXQE/gh-pages/version.json".to_string(),
        VERSION_URL.to_string(),
        // 4) API 兜底（可能被限流）
        API_URL.to_string(),
    ]
}

/// 兼容展示：第一个更新源
pub fn feed_url() -> String {
    feed_urls().into_iter().next().unwrap_or_else(|| API_URL.to_string())
}

/// 给一份 GitHub 资产地址生成「直连 + 多个国内镜像」的候选下载地址
pub fn download_candidates(url: &str) -> Vec<String> {
    let mut out = vec![url.to_string()];
    if url.contains("github.com/") || url.contains("githubusercontent.com/") {
        for m in GH_MIRRORS {
            out.push(format!("{m}{url}"));
        }
    }
    out
}

/// curl 是否可用（缓存在进程内，避免每次都试）
fn curl_available() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        Command::new("curl")
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
            || Command::new("curl.exe")
                .arg("--version")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
    })
}

/// 没有 curl 时（老 Win10、精简系统、Wine）的兜底下载：wget → PowerShell → certutil
/// 只依赖系统自带工具，不引入新依赖；失败时返回写明原因的错误
pub(crate) fn alt_download(url: &str, dest: &Path) -> Result<(), String> {
    let d = dest.to_string_lossy().to_string();
    let mut errs: Vec<String> = Vec::new();
    // 1) wget（Linux/macOS 常见；Git for Windows 也带）
    let st = Command::new("wget")
        .args(["-q", "-O", &d, "--timeout=30", "--tries=2", url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if st.map(|s| s.success()).unwrap_or(false) && std::fs::metadata(dest).map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(());
    }
    errs.push("wget 不可用".into());
    // 2) PowerShell（Windows 自带）
    if cfg!(windows) {
        let script = format!(
            "$ProgressPreference='SilentlyContinue'; Invoke-WebRequest -UseBasicParsing -TimeoutSec 1800 -Uri '{}' -OutFile '{}'",
            url.replace('\'', "''"),
            d.replace('\'', "''")
        );
        let st = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if st.map(|s| s.success()).unwrap_or(false) && std::fs::metadata(dest).map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(());
        }
        errs.push("PowerShell Invoke-WebRequest 不可用".into());
        // 3) certutil（Windows 自带，最老的兜底）
        let st = Command::new("certutil")
            .args(["-urlcache", "-split", "-f", url, &d])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if st.map(|s| s.success()).unwrap_or(false) && std::fs::metadata(dest).map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(());
        }
        errs.push("certutil 不可用".into());
    }
    Err(errs.join("；"))
}

fn run_curl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("curl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("无法运行 curl：{e}"))?;
    if !out.status.success() {
        return Err(format!("网络请求失败（curl 退出码 {:?}）", out.status.code()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn run_curl_owned(args: &[String]) -> Result<(), String> {
    let out = Command::new("curl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("无法运行 curl：{e}"))?;
    if !out.status.success() {
        return Err(format!("下载失败（curl 退出码 {:?}）", out.status.code()));
    }
    Ok(())
}

/// 探测单个源：拉 64KB 看看能不能连上、大概多快（失败返回 None）
fn probe_source(url: &str) -> Option<f64> {
    if !curl_available() {
        // 没有 curl（PE / 精简系统 / Wine）：用进程内 HTTP 客户端探测，字节/毫秒
        let t = std::time::Instant::now();
        return match crate::net::https::get(url, None, Some(65536), "FXQE-Updater") {
            Ok((g, _)) => {
                let ms = t.elapsed().as_millis().max(1) as f64;
                Some(g.bytes as f64 / ms)
            }
            Err(_) => None,
        };
    }
    let out = Command::new("curl")
        .args([
            "-sL", "-o", if cfg!(windows) { "NUL" } else { "/dev/null" }, "-r", "0-65535", "--max-time", "8",
            "--connect-timeout", "5", "-A", "FXQE-Updater",
            "-w", "%{http_code} %{speed_download}",
            url,
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut it = text.split_whitespace();
    let code = it.next().unwrap_or("");
    let speed: f64 = it.next().unwrap_or("0").parse().unwrap_or(0.0);
    if code.starts_with('2') { Some(speed) } else { None }
}

/// 按实测速度给下载源排序：快的在前，连不上的直接剔除（只剩一个时就不探测，省时间）
pub fn rank_sources(urls: &[String]) -> Vec<String> {
    if urls.len() <= 1 {
        return urls.to_vec();
    }
    let mut scored: Vec<(f64, String)> = Vec::new();
    for u in urls {
        if let Some(sp) = probe_source(u) {
            scored.push((sp, u.clone()));
        }
    }
    if scored.is_empty() {
        return urls.to_vec();
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().map(|(_, u)| u).collect()
}

/// 逐个源下载；给了 expect 就顺手校验 SHA-256，校验不过换下一个源。
/// 单源低速（<4KB/s 持续 60s）或超时会自动放弃，避免卡在打不开的镜像上。
fn download_verified(urls: &[String], dest: &Path, expect: Option<&str>) -> Result<String, String> {
    let dest_s = dest.to_string_lossy().to_string();
    let mut last = String::new();
    let ranked = rank_sources(urls);
    for u in ranked.iter() {
        let _ = std::fs::remove_file(dest);
        let args: Vec<String> = vec![
            "-fL".into(), "-sS".into(),
            "--connect-timeout".into(), "15".into(),
            "--max-time".into(), "1800".into(),
            "--speed-limit".into(), "4096".into(),
            "--speed-time".into(), "60".into(),
            "-A".into(), "FXQE-Updater".into(),
            "-o".into(), dest_s.clone(),
            u.clone(),
        ];
        // 内置 HTTP（rustls + 内置根证书）优先：PE / 精简系统 / Wine 里没有 curl 也能更新
        let got_it = match crate::net::https::download(u, dest, "FXQE-Updater") {
            Ok(g) if g.bytes > 0 => Ok(()),
            Ok(_) => Err("下载内容为空".to_string()),
            Err(e_builtin) => {
                if curl_available() {
                    run_curl_owned(&args)
                } else {
                    alt_download(u, dest)
                }
                .map_err(|e| format!("{e_builtin}；外部工具也失败：{e}"))
            }
        };
        if let Err(e) = got_it {
            last = format!("{u} → {e}");
            continue;
        }
        let size = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        if size == 0 {
            last = format!("{u} → 下载内容为空");
            continue;
        }
        match expect {
            None => return Ok(u.clone()),
            Some(exp) => {
                let got = crate::crypto::sha256_file(dest).unwrap_or_default();
                if got.eq_ignore_ascii_case(exp) {
                    return Ok(u.clone());
                }
                last = format!("{u} → SHA-256 不匹配（{got}）");
                let _ = std::fs::remove_file(dest);
            }
        }
    }
    Err(format!("所有下载源都失败：{last}"))
}

/// 把 `v1.2.3` / `b3.7.1` / `3.7.1` 解析成可比较的数字段
pub fn parse_version(tag: &str) -> Vec<u64> {
    let t = tag.trim().trim_start_matches(['b', 'B', 'v', 'V']);
    t.split('.')
        .map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>())
        .map(|p| p.parse::<u64>().unwrap_or(0))
        .collect()
}

/// `remote` 是否比当前版本新（逐段比较，缺省段按 0 处理）
pub fn is_newer_than_current(remote: &str) -> bool {
    let a = parse_version(remote);
    let b = parse_version(&current_tag());
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn read_feed(feed: &str) -> Result<String, String> {
    if feed.starts_with("file://") || feed.ends_with(".json") && !feed.starts_with("http") {
        let p = feed.trim_start_matches("file://");
        return std::fs::read_to_string(p).map_err(|e| format!("读取更新源失败：{e}"));
    }
    // 内置 HTTP 优先（不需要 curl），失败再退回外部工具
    let mut builtin_err = String::new();
    match crate::net::https::get_text(feed, "FXQE-Updater") {
        Ok(t) if !t.trim().is_empty() => return Ok(t),
        Ok(_) => builtin_err = "内置 HTTP 返回空内容".into(),
        Err(e) => builtin_err = format!("内置 HTTP：{e}"),
    }
    if curl_available() {
        if let Ok(t) = run_curl(&[
            "-sL", "--max-time", "20",
            "-H", "User-Agent: FXQE-Updater",
            "-H", "Accept: application/vnd.github+json",
            feed,
        ]) {
            if !t.trim().is_empty() {
                return Ok(t);
            }
        }
    }
    // 没有 curl：用系统自带工具下到临时文件再读
    let tmp = crate::default_home().join("update").join("feed.json");
    if let Some(dir) = tmp.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    alt_download(feed, &tmp).map_err(|e| format!("下载更新源失败（{builtin_err}；{e}）"))?;
    std::fs::read_to_string(&tmp).map_err(|e| format!("读取更新源失败：{e}"))
}

fn parse_release(body: &str) -> Result<Release, String> {
    let v: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("更新源返回内容不是合法 JSON：{e}"))?;
    let tag = v
        .get("tag_name")
        .or_else(|| v.get("tag"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tag.is_empty() {
        let hint = v.get("message").and_then(|x| x.as_str()).unwrap_or("");
        return Err(if hint.is_empty() {
            "更新源没有返回版本号（可能被限流或仓库改名），稍后再试".to_string()
        } else {
            format!("更新源没有返回版本号：{hint}")
        });
    }
    let page = v
        .get("html_url")
        .or_else(|| v.get("page"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let mut assets = Vec::new();
    if let Some(list) = v.get("assets").and_then(|x| x.as_array()) {
        for a in list {
            let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("");
            let url = a
                .get("browser_download_url")
                .or_else(|| a.get("url"))
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if !name.is_empty() && !url.is_empty() {
                assets.push((name.to_string(), url.to_string()));
            }
        }
    }
    Ok(Release { tag, page, assets })
}

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    pub page: String,
    pub assets: Vec<(String, String)>,
}

impl Release {
    pub fn asset_url(&self, name: &str) -> Option<&str> {
        self.assets.iter().find(|(n, _)| n == name).map(|(_, u)| u.as_str())
    }
}

/// 标签版本比较：b3.7.10 > b3.7.9；解析不出的按字符串比
fn tag_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn nums(t: &str) -> Option<Vec<u64>> {
        let d: String = t.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        if d.is_empty() { return None; }
        Some(d.split('.').filter(|x| !x.is_empty()).filter_map(|x| x.parse().ok()).collect())
    }
    match (nums(a), nums(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => a.cmp(b),
    }
}

/// 拉取最新版本信息：多源并查、取版本号最高的可用清单
///
/// 不再「第一个源成功就用」——镜像源（尤其 jsDelivr）在发版后可能仍返回旧清单，
/// 那会让客户端误判「已是最新」而永远收不到新版本。这里把每个能给出
/// 当前平台精简包的清单都收集起来，优先挑比当前版本新的最高者。
pub fn fetch_release() -> Result<Release, String> {
    let feeds = feed_urls();
    let plat = if cfg!(windows) { "win-x64" } else if cfg!(target_os = "macos") { "macos" } else { "linux-x64" };
    let cur = current_tag();
    let mut last = String::new();
    let mut best: Option<Release> = None;      // 版本最高的完整清单
    let mut best_new: Option<Release> = None;  // 其中比当前版本新的
    for f in &feeds {
        match read_feed(f).and_then(|b| parse_release(&b)) {
            Ok(r) => {
                // 清单里还没有当前平台的精简包（多为缓存陈旧），跳过该源
                let slim = format!("FXQE-{}-{plat}.zip", r.tag);
                if r.asset_url(&slim).is_none() {
                    continue;
                }
                let newer = tag_cmp(&r.tag, &cur) == std::cmp::Ordering::Greater;
                if best.as_ref().map(|b| tag_cmp(&r.tag, &b.tag) == std::cmp::Ordering::Greater).unwrap_or(true) {
                    best = Some(r.clone());
                }
                if newer
                    && best_new.as_ref().map(|b| tag_cmp(&r.tag, &b.tag) == std::cmp::Ordering::Greater).unwrap_or(true)
                {
                    best_new = Some(r);
                }
            }
            Err(e) => last = format!("{f} → {e}"),
        }
    }
    best_new.or(best).ok_or_else(|| format!("所有更新源都不可用：{last}"))
}

/// 由发布页地址推出同一 tag 的资产下载基址（用于清单里缺精简包时按命名约定直接试）
fn download_base(page: &str) -> Option<String> {
    let idx = page.find("/releases/tag/")?;
    let host_part = &page[..idx];
    let tag = page[idx + "/releases/tag/".len()..].trim_end_matches('/');
    if tag.is_empty() { return None; }
    Some(format!("{host_part}/releases/download/{tag}"))
}

/// 当前平台要替换的可执行文件名 / 安装包内路径
pub fn host_binary_name() -> &'static str {
    if cfg!(windows) {
        "FXQE.exe"
    } else {
        "FXQE-linux-x64"
    }
}

fn cfg_get(store: &Store, key: &str) -> Option<String> {
    store.config_get(key).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn cfg_bool(store: &Store, key: &str, default: bool) -> bool {
    match cfg_get(store, key).as_deref() {
        Some("1") | Some("true") | Some("on") => true,
        Some("0") | Some("false") | Some("off") => false,
        _ => default,
    }
}

/// 启动时自动检查更新（默认开启，可在设置/CLI 关闭）
pub fn auto_update_enabled(store: &Store) -> bool {
    cfg_bool(store, "auto_update", true)
}

pub fn set_auto_update(store: &Store, on: bool) -> Result<(), String> {
    store.config_set("auto_update", if on { "1" } else { "0" }).map_err(|e| e.to_string())?;
    store.log("info", "auto_update_setting", &format!("enabled={on}"));
    Ok(())
}

/// 状态快照（给界面显示）
pub fn status(store: &Store) -> serde_json::Value {
    serde_json::json!({
        "ok": true,
        "version": current_tag(),
        "pkg_version": env!("CARGO_PKG_VERSION"),
        "auto_update": auto_update_enabled(store),
        "autostart": autostart_enabled(),
        "pending_restart": cfg_get(store, "update_pending_restart").as_deref() == Some("1"),
        "updated_tag": cfg_get(store, "update_applied_tag").unwrap_or_default(),
        "last_check": cfg_get(store, "update_last_check").unwrap_or_default(),
        "last_result": cfg_get(store, "update_last_result").unwrap_or_default(),
        "platform": std::env::consts::OS,
        "binary": host_binary_name(),
        "exe": std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
        "feed": feed_url(),
    })
}

/// 发布清单签名公钥（Ed25519，32 字节 HEX）。由 `crates/core/assets/update_pubkey.hex` 编译期注入。
/// 自行编译源码时该文件可以是空的：为空的含义是"没有配置发布密钥"，此时只提示、不做强制校验。
pub const UPDATE_PUBKEY_HEX: &str = include_str!("../assets/update_pubkey.hex");

fn feed_pubkey() -> String {
    UPDATE_PUBKEY_HEX.lines().next().unwrap_or("").trim().to_string()
}

/// 验证 `SHA256SUMS.txt` 的 detached Ed25519 签名（`SHA256SUMS.txt.sig`，64 字节原始签名）
pub fn verify_sums_signature(msg: &[u8], sig: &[u8], pub_hex: &str) -> bool {
    let Ok(pk) = hex::decode(pub_hex.trim()) else { return false };
    if pk.len() != 32 || sig.len() != 64 { return false; }
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, pk).verify(msg, sig).is_ok()
}

/// 清单是否可信：优先用发布私钥签名验证；没有配置公钥（自行编译）或显式设置 FXQE_UPDATE_INSECURE=1 时为兼容放行。
/// 这样即使镜像站把 `SHA256SUMS.txt` 整份换掉（连同里面哈希），也无法通过签名验证。
fn sums_signature_ok(sums_url: &str, text: &str) -> bool {
    if std::env::var("FXQE_UPDATE_INSECURE").map(|v| v == "1").unwrap_or(false) {
        return true;
    }
    let pubkey = feed_pubkey();
    if pubkey.is_empty() {
        return true; // 自行编译版本：没有发布密钥可验，保持可用
    }
    let sig_url = format!("{sums_url}.sig");
    let tmp = std::env::temp_dir().join(format!("fxqe-sums-{}.sig", std::process::id()));
    for u in download_candidates(&sig_url) {
        if download_verified(&[u], &tmp, None).is_err() {
            continue;
        }
        let sig = match std::fs::read(&tmp) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let _ = std::fs::remove_file(&tmp);
        if verify_sums_signature(text.as_bytes(), &sig, &pubkey) {
            return true;
        }
    }
    let _ = std::fs::remove_file(&tmp);
    false
}

/// 解析 SHA256SUMS.txt 里某个文件的哈希
fn sha_from_sums(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let sha = it.next()?;
        let file = it.next()?.trim_start_matches('*');
        if file.rsplit('/').next().unwrap_or(file) == name { Some(sha.to_string()) } else { None }
    })
}

fn unzip_one(zip: &Path, want: &str, dest_dir: &Path) -> Result<PathBuf, String> {
    // 1) 纯 Rust 解压（首选）：任何 Windows（含老版本/Wine/精简系统）都能用
    if let Err(e) = zip_entry_bytes(zip, Some(want)) {
        eprintln!("[解包] 包里没有 {want}（{e}），改找包内任意可执行文件");
    }
    if let Ok((_name, bytes)) = zip_entry_bytes(zip, Some(want)) {
        let _ = std::fs::create_dir_all(dest_dir);
        let dst = dest_dir.join(want);
        if std::fs::write(&dst, &bytes).is_ok() && std::fs::metadata(&dst).map(|m| m.len() > 1_000_000).unwrap_or(false) {
            return Ok(dst);
        }
    }
    // 精确名没命中时，退回「包里任意可执行文件」

    let z = zip.to_string_lossy().to_string();
    let d = dest_dir.to_string_lossy().to_string();
    let _ = std::fs::create_dir_all(dest_dir);
    // 依次尝试 unzip / tar(bsdtar) / powershell，与 EasyTier 更新同一套兜底
    let tries: Vec<(&str, Vec<String>)> = if cfg!(windows) {
        vec![
            ("tar", vec!["-xf".into(), z.clone(), "-C".into(), d.clone()]),
            ("powershell", vec!["-NoProfile".into(), "-Command".into(),
                format!("Expand-Archive -Force -Path '{z}' -DestinationPath '{d}'")]),
        ]
    } else {
        vec![
            ("unzip", vec!["-o".into(), "-q".into(), z.clone(), "-d".into(), d.clone()]),
            ("tar", vec!["-xf".into(), z.clone(), "-C".into(), d.clone()]),
        ]
    };
    for (prog, args) in tries {
        let st = Command::new(prog).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        if st.map(|s| s.success()).unwrap_or(false) {
            if let Some(f) = find_named(dest_dir, want, 4) {
                return Ok(f);
            }
        }
    }
    // 安全底线：只认精确文件名（FXQE.exe / FXQE-linux-x64，或目录里的同名文件）。
    // 不再"取包里最大的那个文件当程序"——本地导入的包一旦被改名/替换成塞了恶意 EXE 的压缩包，
    // 这种兜底会让它在下次重启时被直接跑起来。
    Err(format!("安装包里没有找到 {want}"))

}


/// 纯 Rust 读 ZIP：从包里取出第一个符合条件的文件内容（支持 store / deflate），
/// 不依赖系统 tar / unzip / powershell —— 老 Win10、精简系统、Wine 都能装更新
pub(crate) fn zip_entry_bytes(zip: &Path, want: Option<&str>) -> Result<(String, Vec<u8>), String> {
    let data = std::fs::read(zip).map_err(|e| format!("读取安装包失败：{e}"))?;
    let mut i = 0usize;
    let mut best: Option<(String, Vec<u8>)> = None;
    while i + 30 <= data.len() {
        // 找本地文件头 PK\x03\x04
        if &data[i..i + 4] != b"PK\x03\x04" {
            i += 1;
            continue;
        }
        let method = u16::from_le_bytes([data[i + 8], data[i + 9]]);
        let mut csize = u32::from_le_bytes([data[i + 18], data[i + 19], data[i + 20], data[i + 21]]) as usize;
        let mut usize_ = u32::from_le_bytes([data[i + 22], data[i + 23], data[i + 24], data[i + 25]]) as usize;
        let nlen = u16::from_le_bytes([data[i + 26], data[i + 27]]) as usize;
        let elen = u16::from_le_bytes([data[i + 28], data[i + 29]]) as usize;
        let name_start = i + 30;
        if name_start + nlen > data.len() {
            break;
        }
        let name = String::from_utf8_lossy(&data[name_start..name_start + nlen]).to_string();
        let body_start = name_start + nlen + elen;
        // 数据描述符（flag bit3）时，压缩长度写在头之后，这里按中央目录不方便，直接跳到下一个头
        let flags = u16::from_le_bytes([data[i + 6], data[i + 7]]);
        if flags & 0x08 != 0 {
            // 有描述符：扫描下一个 PK\x03\x04 或 PK\x01\x02 作为边界
            let mut j = body_start;
            while j + 4 <= data.len() {
                if (&data[j..j + 4] == b"PK\x03\x04") || (&data[j..j + 4] == b"PK\x01\x02") {
                    break;
                }
                j += 1;
            }
            csize = j.saturating_sub(body_start);
        }
        let body_end = (body_start + csize).min(data.len());
        let raw = &data[body_start..body_end];
        let matched = match want {
            Some(w) => name.eq_ignore_ascii_case(w) || name.ends_with(&format!("/{w}")),
            None => true,
        };
        if matched && !name.ends_with('/') {
            let content = match method {
                0 => raw.to_vec(),
                8 => {
                    match miniz_oxide::inflate::decompress_to_vec(raw) {
                        Ok(v) => v,
                        Err(_) => miniz_oxide::inflate::decompress_to_vec_with_limit(raw, 64 << 20).unwrap_or_default(),
                    }
                }
                m => return Err(format!("不支持的压缩方式 {m}")),
            };
            if usize_ == 0 || content.len() >= usize_.saturating_sub(1) {
                // 长度合理（allow 描述符情况下的差一）
            }
            let better = match &best {
                Some((_, b)) => content.len() > b.len(),
                None => true,
            };
            if better {
                best = Some((name.clone(), content));
                if want.is_some() {
                    break; // 精确命中，直接返回
                }
            }
        }
        i = if csize == 0 { body_start } else { body_end };
    }
    best.ok_or_else(|| "解包没找到可执行文件".to_string())
}

fn find_named(dir: &Path, want: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 { return None; }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.is_file() {
            if p.file_name().and_then(|x| x.to_str()).map(|x| x.eq_ignore_ascii_case(want)).unwrap_or(false) {
                return Some(p);
            }
        } else if p.is_dir() {
            subdirs.push(p);
        }
    }
    subdirs.into_iter().find_map(|d| find_named(&d, want, depth - 1))
}

/// 把当前可执行文件改名为备份，再把新文件写回原路径（Windows 允许给正在运行的 exe 改名）
pub fn replace_binary(new_bin: &Path) -> Result<PathBuf, String> {
    let cur = std::env::current_exe().map_err(|e| format!("拿不到当前程序路径：{e}"))?;
    let dir = cur.parent().ok_or("程序路径异常")?;
    let ts = crate::now();
    let backup = dir.join(format!(
        "{}.old-{ts}",
        cur.file_name().and_then(|x| x.to_str()).unwrap_or("fxqe")
    ));
    // 1) 备份旧文件；改名失败（只读目录/权限）就直接尝试覆盖写
    let renamed = std::fs::rename(&cur, &backup).is_ok();
    // 2) 写入新文件
    let copied = std::fs::copy(new_bin, &cur).is_ok();
    if !copied {
        // 回滚：把备份改回去，避免用户手里没有可执行的程序
        if renamed { let _ = std::fs::rename(&backup, &cur); }
        return Err("写入新版本失败（目录可能只读或文件被占用）".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&cur, std::fs::Permissions::from_mode(0o755));
    }
    // 3) 清理更早的备份（保留最近 2 个，避免目录里堆一串）
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut olds: Vec<PathBuf> = rd.flatten().map(|e| e.path())
            .filter(|p| p.file_name().and_then(|x| x.to_str()).map(|x| x.contains(".old-")).unwrap_or(false))
            .collect();
        olds.sort();
        while olds.len() > 2 {
            let p = olds.remove(0);
            let _ = std::fs::remove_file(p);
        }
    }
    Ok(backup)
}

/// 检查 + 下载 + 校验 + 替换。`force=false` 时若已是最新就直接返回。
/// 返回给人看的说明（会写进 `update_last_result`，界面据此提示“重启生效”）。
pub fn update_now(store: &Store, force: bool) -> Result<String, String> {
    store.config_set("update_last_check", &crate::time_stamp()).ok();
    if cfg!(target_os = "macos") {
        let msg = "macOS 版没有预编译更新包，请拉取源码自行编译（cargo build --release -p fxqe）".to_string();
        store.config_set("update_last_result", &msg).ok();
        return Err(msg);
    }
    let rel = match fetch_release() {
        Ok(r) => r,
        Err(e) => {
            store.config_set("update_last_result", &format!("检查失败：{e}")).ok();
            return Err(e);
        }
    };
    if !is_newer_than_current(&rel.tag) && !force {
        let msg = format!("已是最新版本 {}", current_tag());
        store.config_set("update_last_result", &msg).ok();
        return Ok(msg);
    }
    // 优先用「按平台的精简包」（只含一个可执行文件，2~3MB，国内下载更现实），没有再退回整包
    let plat = if cfg!(windows) { "win-x64" } else if cfg!(target_os = "macos") { "macos" } else { "linux-x64" };
    let slim = format!("FXQE-{}-{}.zip", rel.tag, plat);
    let full = format!("FXQE-{}-pc.zip", rel.tag);
    // 候选包：先精简包（2~3MB），再整包；清单里没写精简包就按命名约定拼 URL 直接试
    let mut zip_cands: Vec<(String, String)> = Vec::new();
    if let Some(u) = rel.asset_url(&slim) {
        zip_cands.push((slim.clone(), u.to_string()));
    } else if let Some(base) = download_base(&rel.page) {
        zip_cands.push((slim.clone(), format!("{base}/{slim}")));
    }
    if let Some(u) = rel.asset_url(&full) {
        zip_cands.push((full.clone(), u.to_string()));
    }
    if zip_cands.is_empty() {
        return Err(format!("新版本 {} 没有任何可用安装包", rel.tag));
    }
    let sums_name = "SHA256SUMS.txt".to_string();
    let sums_url = rel.asset_url(&sums_name).ok_or("新版本没有 SHA256SUMS.txt，拒绝更新")?.to_string();

    let work = crate::default_home().join("update");
    std::fs::create_dir_all(&work).map_err(|e| format!("创建更新目录失败：{e}"))?;
    let sums_path = work.join("SHA256SUMS.txt");

    // 1) 校验清单 + 2) 安装包：清单按「多源」逐个取，源 1 缓存陈旧（哈希对不上新包）就自动换源 2
    //    （CDN 会把 @gh-pages 分支缓存很久，版本号不变时最容易撞上这个问题）
    let mut expect_v: Vec<String> = Vec::new();
    let mut used: Option<(String, String)> = None; // (清单来源, 包来源)
    let mut last_err = String::from("拿不到 SHA256SUMS.txt（网络或镜像不通）");
    let sums_candidates = rank_sources(&download_candidates(&sums_url));
    for su in &sums_candidates {
        if download_verified(&[su.clone()], &sums_path, None).is_err() {
            continue;
        }
        let t = match std::fs::read_to_string(&sums_path) {
            Ok(t) => t,
            Err(_) => continue,
        };
        if !sums_signature_ok(su, &t) {
            store.log("error", "app_update_sums_sig_bad", &format!("清单来源 {su} 的签名校验失败，已拒绝（可能是镜像替换或篡改）"));
            last_err = format!("校验清单签名不通过（来源 {su}），为防止被替换已拒绝更新");
            continue;
        }
        let mut hit: Option<(String, String)> = None;
        for (zname, zurl) in &zip_cands {
            let exp = match sha_from_sums(&t, zname) {
                Some(e) => e,
                None => continue, // 这份清单里没这个包（可能是旧清单），换下一个候选包
            };
            if expect_v.iter().any(|x| x.eq_ignore_ascii_case(&exp)) {
                continue; // 同一份清单（内容相同）不用重复下载
            }
            expect_v.push(exp.clone());
            let zpath = work.join(zname);
            match download_verified(&download_candidates(zurl), &zpath, Some(&exp)) {
                Ok(u) => {
                    hit = Some((su.clone(), u));
                    break;
                }
                Err(e) => {
                    last_err = format!("下载安装包失败：{e}");
                    store.log("warn", "app_update_source_rejected", &format!("{zname}（清单源 {su}）校验/下载未通过，换下一个候选：{e}"));
                }
            }
        }
        if let Some(h) = hit {
            used = Some(h);
            break;
        }
    }
    if expect_v.is_empty() && used.is_none() {
        let msg = last_err;
        store.config_set("update_last_result", &msg).ok();
        store.log("error", "app_update_download_failed", &msg);
        return Err(msg);
    }
    let (sums_src, used) = match used {
        Some(v) => v,
        None => {
            let msg = last_err;
            store.config_set("update_last_result", &msg).ok();
            store.log("error", "app_update_download_failed", &msg);
            return Err(msg);
        }
    };
    let expect = expect_v.last().cloned().unwrap_or_default();
    let zip_name = std::path::Path::new(&used)
        .file_name()
        .and_then(|x| x.to_str())
        .unwrap_or("update.zip")
        .to_string();
    let zip_path = work.join(&zip_name);
    let via = if used.starts_with("https://github.com/") { "直连".to_string() } else { format!("镜像 {}", mirror_of(&used)) };
    store.log("info", "app_update_download", &format!("{zip_name} 来自 {via}；校验清单来自 {}", if sums_src == sums_url { "直连".into() } else { mirror_of(&sums_src) }));
    let msg = install_from_zip(store, &zip_path, Some(&expect), &rel.tag, &format!("{}（{} · {via}）", rel.tag, zip_name))?;
    let _ = std::fs::remove_file(&zip_path);
    Ok(msg)
}

/// 从镜像地址里取出镜像前缀（仅用于日志提示）
fn mirror_of(url: &str) -> String {
    for m in GH_MIRRORS {
        if url.starts_with(m) {
            return m.trim_end_matches('/').to_string();
        }
    }
    "直连".to_string()
}

/// 解包 + 替换 + 记账（更新与「本地导入 zip」共用）
fn install_from_zip(store: &Store, zip_path: &Path, expect: Option<&str>, tag: &str, what: &str) -> Result<String, String> {
    if let Some(exp) = expect {
        let got = crate::crypto::sha256_file(zip_path).ok_or("计算安装包 SHA-256 失败")?;
        if !got.eq_ignore_ascii_case(exp) {
            let msg = format!("安装包校验失败：期望 {exp}，实际 {got}");
            store.config_set("update_last_result", &msg).ok();
            store.log("error", "app_update_verify_failed", &msg);
            return Err(msg);
        }
    }
    let work = zip_path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| crate::default_home().join("update"));
    let ex_dir = work.join("ex");
    let _ = std::fs::remove_dir_all(&ex_dir);
    std::fs::create_dir_all(&ex_dir).ok();
    let bin = unzip_one(zip_path, host_binary_name(), &ex_dir)?;
    let size = std::fs::metadata(&bin).map(|m| m.len()).unwrap_or(0);
    if size < 1_000_000 {
        let _ = std::fs::remove_dir_all(&ex_dir);
        return Err(format!("安装包里的可执行文件异常（仅 {size} 字节），拒绝替换"));
    }
    let backup = replace_binary(&bin)?;
    let msg = format!(
        "已更新到 {what}（旧版本备份为 {}），重启后生效",
        backup.file_name().and_then(|x| x.to_str()).unwrap_or("old")
    );
    let applied = if tag.is_empty() { current_tag() } else { tag.to_string() };
    store.config_set("update_applied_tag", &applied).ok();
    store.config_set("update_pending_restart", "1").ok();
    store.config_set("update_last_result", &msg).ok();
    store.log("warn", "app_updated", &format!("-> {what} backup={}", backup.display()));
    let _ = std::fs::remove_dir_all(&ex_dir);
    Ok(msg)
}

/// 用本地下载好的安装包更新（离线/国内网络下最稳的方式）：`fxqe update --file 包.zip`
/// 校验顺序：同版本远程 `SHA256SUMS.txt`（走镜像）→ 同目录/更新目录里的本地清单 → 都没有则只做结构校验并如实提示
pub fn update_from_file(store: &Store, zip_path: &Path, allow_unsafe: bool) -> Result<String, String> {
    if cfg!(target_os = "macos") {
        return Err("macOS 版没有预编译更新包，请拉取源码自行编译".to_string());
    }
    if !zip_path.exists() {
        return Err(format!("找不到文件：{}", zip_path.display()));
    }
    let name = zip_path.file_name().and_then(|x| x.to_str()).unwrap_or("").to_string();
    let got = crate::crypto::sha256_file(zip_path).ok_or("计算本地包 SHA-256 失败")?;
    let mut expect: Option<String> = None;
    let mut why = String::new();

    // 1) 远程清单（这份最可信，也避免用上次遗留的旧清单误判）
    if let Ok(rel) = fetch_release() {
        if let Some(url) = rel.asset_url("SHA256SUMS.txt").map(|s| s.to_string()) {
            let work = crate::default_home().join("update");
            std::fs::create_dir_all(&work).ok();
            let sums_path = work.join("SHA256SUMS.txt");
            let sums_urls = download_candidates(&url);
            let mut sums_text: Option<String> = None;
            for u in &sums_urls {
                if download_verified(&[u.clone()], &sums_path, None).is_err() { continue; }
                let t = match std::fs::read_to_string(&sums_path) { Ok(t) => t, Err(_) => continue };
                if sums_signature_ok(u, &t) { sums_text = Some(t); break; }
                store.log("error", "app_update_sums_sig_bad", &format!("本地导入取清单 {u} 签名不通过，换下一个源"));
            }
            if let Some(t) = sums_text {
                if let Some(h) = sha_from_sums(&t, &name) {
                    expect = Some(h);
                    why = format!("远程清单 {}", rel.tag);
                }
            }
        }
    }
    // 2) 本地清单兜底
    if expect.is_none() {
        for cand in [
            zip_path.with_file_name("SHA256SUMS.txt"),
            crate::default_home().join("update").join("SHA256SUMS.txt"),
            crate::default_home().join("SHA256SUMS.txt"),
        ] {
            if let Ok(t) = std::fs::read_to_string(&cand) {
                // 本地清单同样要验签：否则「把 zip 和同目录 SHA256SUMS.txt 一起换掉」就能绕过比对。
                // 只有随包附带的 .sig 能被内置公钥验过才算可信；自行编译（公钥为空）时保持可用。
                let pk = feed_pubkey();
                if !pk.is_empty() {
                    let sig_path = std::path::PathBuf::from(format!("{}.sig", cand.to_string_lossy()));
                    let sig_ok = std::fs::read(&sig_path)
                        .ok()
                        .or_else(|| {
                            // 也接受文本形式的十六进制签名
                            std::fs::read_to_string(&sig_path).ok().and_then(|s| hex::decode(s.trim()).ok())
                        })
                        .map(|sig| verify_sums_signature(t.as_bytes(), &sig, &pk))
                        .unwrap_or(false);
                    if !sig_ok {
                        store.log("error", "app_update_local_sums_sig_bad", &format!("本地清单 {} 缺少或签名不通过，跳过", cand.display()));
                        continue;
                    }
                }
                if let Some(h) = sha_from_sums(&t, &name) {
                    expect = Some(h);
                    why = format!("本地清单 {}", cand.display());
                    break;
                }
            }
        }
    }
    if expect.is_none() {
        // 安全底线：没有可信校验清单时，不再"照着提示继续装"。
        // 因为安装包里只认精确文件名，但如果包本身被换成别的东西（例如内含同名恶意 EXE），
        // 只有哈希比对才能发现；宁可不装，也不执行来路不明的可执行文件。
        let msg = format!(
            "没有可信的校验清单，已拒绝安装：{name}（SHA-256 {got}）。\n             请从官方 Release 下载随包的 SHA256SUMS.txt 一起放进同一个文件夹（程序会用内置公钥验签），\n             或直接联网执行 fxqe update。确实清楚风险时，可加 --force-unsafe 强制安装。"
        );
        if !allow_unsafe {
            store.config_set("update_last_result", &msg).ok();
            store.log("error", "app_update_local_no_sums", &format!("{name} sha256={got}（无校验清单，已拒绝）"));
            return Err(msg);
        }
        store.log("warn", "app_update_local_no_sums", &format!("{name} sha256={got}（用户加 --force-unsafe 强制安装）"));
    }
    if let Some(exp) = expect.as_deref() {
        if !got.eq_ignore_ascii_case(exp) {
            let msg = format!("本地包与校验清单不符（{why}）：期望 {exp}，实际 {got}，已拒绝安装");
            store.config_set("update_last_result", &msg).ok();
            store.log("error", "app_update_verify_failed", &msg);
            return Err(msg);
        }
    }
    let tag = name.trim_start_matches("FXQE-").split("-pc.zip").next().unwrap_or("").to_string();
    let what = if tag.is_empty() { name.clone() } else { format!("{tag}（本地包）") };
    let msg = install_from_zip(store, zip_path, expect.as_deref(), &tag, &what)?;
    Ok(format!("{msg}\n本地包 SHA-256：{got}"))
}

/// 用新的可执行文件重启自己（PCL2 式“重启生效”），调用后当前进程退出
pub fn relaunch_and_exit() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    Command::new(&exe)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("重启失败：{e}"))?;
    std::process::exit(0);
}

/// 启动时的后台检查：开启 auto_update 时自动下载替换；结果写日志与配置，界面只读展示
pub fn spawn_startup_check(store: Store) {
    // 上一次替换完成、这次已经用新文件启动：清掉“待重启”，避免反复提示重启
    if cfg_get(&store, "update_pending_restart").as_deref() == Some("1") {
        store.config_set("update_pending_restart", "0").ok();
        let tag = cfg_get(&store, "update_applied_tag").unwrap_or_default();
        store
            .config_set("update_last_result", &format!("已在运行更新后的版本 {tag}（当前 {}）", current_tag()))
            .ok();
        store.log("info", "app_update_applied", &format!("running {tag}"));
    }
    if !auto_update_enabled(&store) {
        return;
    }
    std::thread::Builder::new()
        .name("fxqe-app-update".into())
        .spawn(move || {
            match update_now(&store, false) {
                Ok(msg) => println!("[更新] {msg}"),
                Err(e) => println!("[更新] 跳过：{e}"),
            }
        })
        .ok();
}

// ---------------------------------------------------------------- 开机自启

fn autostart_dir() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let base = std::env::var("XDG_CONFIG_HOME").ok().filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".config")))?;
        return Some(base.join("autostart"));
    }
    #[cfg(target_os = "macos")]
    {
        return std::env::var("HOME").ok().map(|h| PathBuf::from(h).join("Library/LaunchAgents"));
    }
    #[allow(unreachable_code)]
    None
}

fn run_quiet(prog: &str, args: &[&str]) -> bool {
    Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// 是否已设置开机自启
pub fn autostart_enabled() -> bool {
    #[cfg(windows)]
    {
        let out = Command::new("reg")
            .args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "FXQE"])
            .stdin(Stdio::null())
            .output();
        return out.map(|o| o.status.success()).unwrap_or(false);
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        if let Some(d) = autostart_dir() {
            if cfg!(target_os = "linux") {
                return d.join("fxqe.desktop").exists();
            }
            return d.join("top.fxqe.app.plist").exists();
        }
        return false;
    }
    #[allow(unreachable_code)]
    false
}

/// 开机自启「落在哪里」，供状态输出显示
pub fn autostart_where() -> String {
    if cfg!(windows) {
        return r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run → FXQE".to_string();
    }
    match autostart_dir() {
        Some(d) => {
            let f = if cfg!(target_os = "linux") { "fxqe.desktop" } else { "top.fxqe.app.plist" };
            d.join(f).to_string_lossy().to_string()
        }
        None => "（无权限目录）".to_string(),
    }
}

/// 开启/关闭开机自启；返回给人看的说明
pub fn set_autostart(on: bool) -> Result<String, String> {
    if cfg!(target_os = "android") {
        return Err("Android 端由系统“自启动/后台运行”权限管理，请在手机设置里给 FXQE 允许自启动".into());
    }
    let exe = std::env::current_exe().map_err(|e| format!("拿不到程序路径：{e}"))?;

    #[cfg(windows)]
    {
        let exe_s = exe.to_string_lossy().to_string();
        if on {
            let ok = run_quiet(
                "reg",
                &[
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v", "FXQE",
                    "/t", "REG_SZ",
                    "/d", &format!("\"{exe_s}\""),
                    "/f",
                ],
            );
            if !ok {
                return Err("写入注册表失败（可能被安全软件拦截）".into());
            }
            return Ok("已加入开机自启（登录 Windows 后自动打开 FXQE）".to_string());
        }
        let _ = run_quiet(
            "reg",
            &["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "FXQE", "/f"],
        );
        return Ok("已取消开机自启".to_string());
    }

    #[cfg(not(windows))]
    {
        let dir = autostart_dir().ok_or("找不到当前用户的自启动目录")?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("创建自启动目录失败：{e}"))?;
        if cfg!(target_os = "macos") {
            let p = dir.join("top.fxqe.app.plist");
            if on {
                let plist = format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>top.fxqe.app</string>
  <key>ProgramArguments</key><array><string>{}</string><string>run</string><string>--no-open</string></array>
  <key>RunAtLoad</key><true/>
</dict></plist>
"#,
                    exe.to_string_lossy()
                );
                std::fs::write(&p, plist).map_err(|e| format!("写入 LaunchAgents 失败：{e}"))?;
                return Ok("已加入登录启动项（~/Library/LaunchAgents）".to_string());
            }
            let _ = std::fs::remove_file(p);
            return Ok("已取消开机自启".to_string());
        }
        let p = dir.join("fxqe.desktop");
        if on {
            let desk = format!(
                "[Desktop Entry]\nType=Application\nName=FXQE\nComment=FXQE 去中心化聊天（开机自启）\nExec=\"{}\" run --no-open\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
                exe.to_string_lossy()
            );
            std::fs::write(&p, desk).map_err(|e| format!("写入自启动项失败：{e}"))?;
            return Ok(format!("已加入登录自启（{}）", p.display()));
        }
        let _ = std::fs::remove_file(p);
        return Ok("已取消开机自启".to_string());
    }

    #[allow(unreachable_code)]
    Err("当前平台不支持开机自启".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert_eq!(parse_version("b3.7.1"), vec![3, 7, 1]);
        assert_eq!(parse_version("v3.10"), vec![3, 10]);
        assert!(parse_version("b3.10.0") > parse_version("b3.9.9"));
        assert!(!is_newer_than_current(&current_tag()));
    }

    #[test]
    fn download_base_from_page() {
        let b = download_base("https://github.com/MTP939/FXQE/releases/tag/b3.7.1").unwrap();
        assert_eq!(b, "https://github.com/MTP939/FXQE/releases/download/b3.7.1");
        assert!(download_base("https://example.com/nothing").is_none());
    }

    #[test]
    fn mirror_candidates_cover_cn_mirrors() {
        let c = download_candidates("https://github.com/MTP939/FXQE/releases/download/b3.7.1/FXQE-b3.7.1-pc.zip");
        assert!(c.len() >= 4, "应当有直连 + 多个镜像：{c:?}");
        assert_eq!(c[0], "https://github.com/MTP939/FXQE/releases/download/b3.7.1/FXQE-b3.7.1-pc.zip");
        assert!(c.iter().any(|u| u.contains("gh-proxy.com")));
        assert!(c.iter().any(|u| u.contains("ghproxy.net")));
        // 非 GitHub 地址不该被塞镜像前缀
        let local = download_candidates("file:///tmp/x.zip");
        assert_eq!(local.len(), 1);
    }

    #[test]
    fn feed_list_prefers_cn_cdns() {
        if std::env::var("FXQE_UPDATE_FEED").map(|s| !s.trim().is_empty()).unwrap_or(false) {
            return; // 测试环境自定义了源就跳过
        }
        let f = feed_urls();
        // 首发版后 jsDelivr 缓存最长 12 小时，因此把「反代 raw」排在最前，jsDelivr 兜底
        assert!(f[0].contains("gh-proxy.com"), "首个源应是 gh-proxy 反代 raw：{f:?}");
        assert!(f.iter().any(|u| u.contains("cdn.jsdelivr.net")), "jsDelivr 仍在候选里：{f:?}");
        assert!(f.iter().any(|u| u.contains("ghproxy.net")));
        assert_eq!(f.last().map(|s| s.as_str()), Some(API_URL));
    }

    #[test]
    fn tag_cmp_orders_build_numbers() {
        use std::cmp::Ordering::*;
        assert_eq!(tag_cmp("b3.7.2", "b3.7.1"), Greater);
        assert_eq!(tag_cmp("b3.7.10", "b3.7.9"), Greater);
        assert_eq!(tag_cmp("b3.7.2", "b3.7.2"), Equal);
        assert_eq!(tag_cmp("v3.7.100", "3.7.99"), Greater);
        assert_eq!(tag_cmp("b3.7.1", "b3.7.2"), Less);
    }

    #[test]
    fn sha_parse_from_sums() {
        let t = "aaa111  FXQE-b3.7.1-pc.zip\nbbb222 *FXQE-b3.7.1-arm64.apk\n";
        assert_eq!(sha_from_sums(t, "FXQE-b3.7.1-pc.zip").as_deref(), Some("aaa111"));
        assert_eq!(sha_from_sums(t, "FXQE-b3.7.1-arm64.apk").as_deref(), Some("bbb222"));
        assert!(sha_from_sums(t, "nope.zip").is_none());
    }
}

/// 进程内把 ZIP 全部条目解到 dest（只保留文件名，不还原目录层级），返回解出的文件数。
/// 给 FFmpeg / EasyTier 的安装用：Windows PE、精简系统、Wine 里没有 tar/unzip 也能装。
pub(crate) fn unzip_all(zip: &Path, dest: &Path) -> Result<usize, String> {
    let data = std::fs::read(zip).map_err(|e| format!("读取压缩包失败：{e}"))?;
    let _ = std::fs::create_dir_all(dest);
    let mut i = 0usize;
    let mut n = 0usize;
    while i + 30 <= data.len() {
        if &data[i..i + 4] != b"PK\x03\x04" { i += 1; continue; }
        let flags = u16::from_le_bytes([data[i + 6], data[i + 7]]);
        let method = u16::from_le_bytes([data[i + 8], data[i + 9]]);
        let mut csize = u32::from_le_bytes([data[i + 18], data[i + 19], data[i + 20], data[i + 21]]) as usize;
        let nlen = u16::from_le_bytes([data[i + 26], data[i + 27]]) as usize;
        let elen = u16::from_le_bytes([data[i + 28], data[i + 29]]) as usize;
        let name_start = i + 30;
        if name_start + nlen > data.len() { break; }
        let name = String::from_utf8_lossy(&data[name_start..name_start + nlen]).to_string();
        let body_start = name_start + nlen + elen;
        if body_start > data.len() { break; }
        if flags & 0x08 != 0 {
            let mut j = body_start;
            while j + 4 <= data.len() {
                if &data[j..j + 4] == b"PK\x03\x04" || &data[j..j + 4] == b"PK\x01\x02" { break; }
                j += 1;
            }
            csize = j.saturating_sub(body_start);
        }
        let body_end = (body_start + csize).min(data.len());
        let raw = &data[body_start..body_end];
        let base = name.rsplit('/').next().unwrap_or("");
        if !name.ends_with('/') && !base.is_empty() {
            let content = match method {
                0 => Some(raw.to_vec()),
                8 => miniz_oxide::inflate::decompress_to_vec(raw)
                    .or_else(|_| miniz_oxide::inflate::decompress_to_vec_with_limit(raw, 256 << 20))
                    .ok(),
                _ => None,
            };
            if let Some(c) = content {
                if std::fs::write(dest.join(base), &c).is_ok() { n += 1; }
            }
        }
        i = if csize == 0 { i + 30 } else { body_end };
    }
    if n == 0 { return Err("压缩包里没有可用文件".into()); }
    Ok(n)
}

/// 统一「联网下载」入口：直连 → GitHub 镜像逐个回退；每种源再到「无 curl 兜底」。
/// 内置资源（EasyTier / FFmpeg）与自动更新共用这一条路，保证国内网络与精简系统都能下。
/// 返回实际成功的源描述（给用户看"走的是哪个源"）。
pub(crate) fn download_any(url: &str, dest: &Path) -> Result<String, String> {
    let mut cands: Vec<(String, String)> = vec![(url.to_string(), "直连".to_string())];
    if url.starts_with("https://github.com/") {
        for m in GH_MIRRORS {
            cands.push((format!("{m}{url}"), format!("镜像 {m}")));
        }
    }
    let mut errs: Vec<String> = Vec::new();
    for (u, label) in cands {
        if curl_available() {
            let _ = run_curl(&["-fL", "--retry", "1", "--connect-timeout", "15", "-m", "1800", "-sS", "-o", &dest.to_string_lossy(), &u]);
            if std::fs::metadata(dest).map(|m| m.len() > 0).unwrap_or(false) {
                return Ok(label);
            }
            let _ = std::fs::remove_file(dest);
        }
        if alt_download(&u, dest).is_ok() {
            return Ok(format!("{label}（无 curl 兜底）"));
        }
        errs.push(label);
    }
    Err(format!("下载失败，已尝试：{}", errs.join("、")))
}

#[cfg(test)]
mod zipread {
    use super::*;

    /// 构造一个最小 ZIP（method 0，无描述符），用于验证进程内解包
    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        for (name, body) in entries {
            let off = out.len() as u32;
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // ver/flags/method/time/date
            out.extend_from_slice(&crc32(body).to_le_bytes());
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(body);
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&crc32(body).to_le_bytes());
            central.extend_from_slice(&(body.len() as u32).to_le_bytes());
            central.extend_from_slice(&(body.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&off.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cstart = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cstart.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn crc32(b: &[u8]) -> u32 {
        let mut c: u32 = 0xffff_ffff;
        for &x in b {
            c ^= x as u32;
            for _ in 0..8 {
                let m = (c & 1) != 0;
                c >>= 1;
                if m { c ^= 0xEDB8_8320; }
            }
        }
        !c
    }

    #[test]
    fn zip_entry_by_exact_name_and_subdir() {
        let dir = std::env::temp_dir().join(format!("fxqe-zipread-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let z = dir.join("a.zip");
        std::fs::write(&z, make_zip(&[("pc/FXQE.exe", b"BINARY-PAYLOAD")])).unwrap();
        // 顶层名精确命中
        let (n, b) = zip_entry_bytes(&z, Some("FXQE.exe")).unwrap();
        assert_eq!(n, "pc/FXQE.exe");
        assert_eq!(b, b"BINARY-PAYLOAD");
        // 全部解开（只保留文件名）
        let out = dir.join("x");
        assert_eq!(unzip_all(&z, &out).unwrap(), 1);
        assert_eq!(std::fs::read(out.join("FXQE.exe")).unwrap(), b"BINARY-PAYLOAD");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zip_entry_missing_returns_error() {
        let dir = std::env::temp_dir().join(format!("fxqe-zipread2-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let z = dir.join("b.zip");
        std::fs::write(&z, make_zip(&[("qt/ffmpeg", b"X")])).unwrap();
        assert!(zip_entry_bytes(&z, Some("nope.exe")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn signed_sums_verifies_and_tamper_fails() {
        // 这条防线：清单(piece)必须带发布私钥签名，镜像站把 SHA256SUMS.txt 整份换掉也验不过。
        // 签名/公钥都由 openssl 预生成（私钥不在仓库里），这里只验「通过 / 被改 / 换公钥 / 截断」四种情况。
        const PUB: &str = "0e86a683c9e81965d8b2fde8132faaa2ff2646b9d2a592cba232ee8f152724bb";
        const SIG: &str = "52ff806a2f4121f350f04bfe17d7ca69050c161a9097e45360d2a9fa4027ad92f03a11d86d04423740c7aadd8e98d3470b817dab5e428af7ce524b234e088100";
        let good = b"aaaa  FXQE-b3.7.2-pc.zip\n";
        let sig = hex::decode(SIG).unwrap();
        assert!(verify_sums_signature(good, &sig, PUB));
        let mut bad = good.to_vec();
        bad[0] = b'b';
        assert!(!verify_sums_signature(&bad, &sig, PUB), "清单被改一个字必须验不过");
        let other = "1111111111111111111111111111111111111111111111111111111111111111";
        assert!(!verify_sums_signature(good, &sig, other));
        assert!(!verify_sums_signature(good, &sig[..63], PUB), "截断签名必须验不过");
    }
}
