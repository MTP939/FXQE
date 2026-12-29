//! Android 壳的 JNI 入口：把 fxqe-core 的监听与界面服务跑在 App 进程里。
//! 界面本身由 MainActivity 的原生 Android 控件直接访问 127.0.0.1:<端口> 的 HTTP 接口。
//!
//! 关键点：
//! - 端口**先绑成功**再把监听器交给后台线程，避免界面先到、服务未起的竞态；
//! - 端口被占时从给定值顺延找空闲端口，并把实际端口返回给 Java；
//! - 重复调用 nativeStart（如重试）直接返回已启动的端口，不会重复起监听/发现线程；
//! - 启动过程写 `startup.log`，手机上排错能直接看文件。

use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jboolean, jint};
use jni::JNIEnv;
use fxqe_core::identity::Identity;
use fxqe_core::link;
use fxqe_core::store::Store;
use fxqe_core::sync;
use std::net::{TcpListener, UdpSocket};
use std::path::Path;
use std::sync::atomic::{AtomicI32, Ordering};

/// 已成功启动后的界面端口；重复调用 nativeStart 直接复用，避免重复绑定/重复起后台线程
static STARTED_UI_PORT: AtomicI32 = AtomicI32::new(0);

fn jstring(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(|v| v.into()).unwrap_or_default()
}

fn log(home: &Path, msg: &str) {
    use std::io::Write as _;
    let line = format!("[{}] {}\n", fxqe_core::time_stamp(), msg);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(home.join("startup.log"))
    {
        let _ = f.write_all(line.as_bytes());
    }
}

/// 取本机在局域网里的出口 IP（发一个不产生流量的 connect，让系统挑网卡）
fn local_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("223.5.5.5:53").ok()?;
    match sock.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_link_local() => Some(v4.to_string()),
        _ => None,
    }
}

/// 返回值：> 0 = 实际使用的界面端口（WebView 要访问的端口）
///         -1 身份/存储初始化失败   -2 密码错误   -3 界面端口全部绑不上   -4 数据目录为空
#[no_mangle]
pub extern "system" fn Java_top_fxqe_app_MainActivity_nativeStart(
    mut env: JNIEnv,
    _class: JClass,
    home: JString,
    password: JString,
    p2p_port: jint,
    ui_port: jint,
    lib_dir: JString,
) -> jint {
    let dir = jstring(&mut env, &home);
    let pwd = jstring(&mut env, &password);
    let libdir = jstring(&mut env, &lib_dir);
    if dir.is_empty() {
        return -4;
    }
    // 关键修复：ML-DSA-87（尤其是从磁盘解密加载私钥 / 签名 / 验签）需要 >1.5MB 栈，
    // 安卓 Java Thread 默认只有 1MB 栈，直接在调用线程里跑会「stack overflow」被 abort 闪退
    // （表现为：第二次启动输完密码 → 正在启动 FXQE → 直接闪退）。
    // 这里把全部原生启动逻辑丢进一个 32MB 栈的 Rust 线程，并 catch_unwind 兜底。
    let dir2 = dir.clone();
    let pwd2 = pwd.clone();
    let worker = std::thread::Builder::new()
        .name("fxqe-native".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(move || {
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                native_start_inner(&dir2, &pwd2, p2p_port, ui_port, &libdir)
            })) {
                Ok(v) => v,
                Err(_) => {
                    let _ = std::fs::create_dir_all(Path::new(&dir2));
                    log(Path::new(&dir2), "PANIC in nativeStart (caught)");
                    -98
                }
            }
        });
    match worker {
        Ok(h) => h.join().unwrap_or(-97),
        Err(_) => -97,
    }
}

fn port_alive(port: i32) -> bool {
    use std::net::SocketAddr;
    let addr: SocketAddr = match format!("127.0.0.1:{port}").parse() { Ok(a) => a, Err(_) => return false };
    std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(250)).is_ok()
}

fn native_start_inner(dir: &str, pwd: &str, p2p_port: jint, ui_port: jint, lib_dir: &str) -> jint {
    let dir = dir.to_string();
    let pwd = pwd.to_string();
    let home_path = Path::new(&dir);
    let _ = std::fs::create_dir_all(home_path);
    // 已有身份时：无论如何先验证密码，密码不对就返回 -2（复用旧服务也不能跳过验证）
    let identity_exists = home_path.join("identity.keystore.json").exists();
    if identity_exists {
        match Identity::load_encrypted(home_path, &pwd) {
            Ok(_) => {}
            Err(e) => {
                log(home_path, &format!("load identity failed: {e}"));
                return -2;
            }
        }
    }
    let started = STARTED_UI_PORT.load(Ordering::SeqCst);
    if started > 0 {
        if port_alive(started) {
            log(home_path, &format!("reuse running ui port = {started}"));
            return started;
        }
        STARTED_UI_PORT.store(0, Ordering::SeqCst);
        log(home_path, "previous ui port dead, restarting services");
    }
    std::env::set_var("FXQE_HOME", &dir);

    log(home_path, "---- nativeStart ----");

    let id = match std::fs::metadata(home_path.join("identity.keystore.json")) {
        Ok(_) => match Identity::load_encrypted(home_path, &pwd) {
            Ok(id) => id,
            Err(e) => {
                log(home_path, &format!("load identity failed: {e}"));
                return -2;
            }
        },
        Err(_) => {
            let id = Identity::generate();
            if let Err(e) = id.save_encrypted(home_path, &pwd) {
                log(home_path, &format!("save identity failed: {e}"));
                return -1;
            }
            log(home_path, "identity created");
            id
        }
    };
    let Ok(store) = Store::open(&home_path.join("fxqe.db")) else {
        log(home_path, "open db failed");
        return -1;
    };
    if store
        .config_get("nickname")
        .map(|s| s.trim().is_empty())
        .unwrap_or(true)
    {
        store.config_set("nickname", "我").ok();
    }
    // Android：默认开启「公网直连」，并在启动时自动拉起内置的 easytier-core（arm64 静态可执行文件，
    // 打包为 libeasytier-core.so 随 APK 安装到 nativeLibraryDir）。用户不需要手动点任何开关。
    if store.config_get("public_mesh").is_none() {
        store.config_set("public_mesh", "1").ok();
        log(home_path, "public_mesh default = 1 (Android)");
    }
    let public_on = store.config_get("public_mesh").map(|v| v == "1").unwrap_or(false);
    let et_socks5 = if public_on {
        fxqe_core::easytier::public_mesh_socks5_port(&id.peer_id())
    } else {
        0
    };
    if public_on {
        // 无 TUN 模式：EasyTier 在本机起 SOCKS5，FXQE 主动访问 10.126.* 时通过它走虚拟网
        std::env::set_var("FXQE_SOCKS5", format!("127.0.0.1:{et_socks5}"));
        let home_et = home_path.to_path_buf();
        let lib_et = lib_dir.to_string();
        let pid_et = id.peer_id();
        let nick_et = store.config_get("nickname").unwrap_or_else(|| "我".into());
        let _ = std::thread::Builder::new()
            .name("fxqe-et-start".into())
            .stack_size(4 * 1024 * 1024)
            .spawn(move || start_easytier_android(&home_et, &lib_et, &pid_et, &nick_et, et_socks5));
    }
    log(home_path, &format!("peer_id={}", id.peer_id()));

    // ---- 1) 收消息端口：从 p2p_port 起顺延到第一个能绑上的 ----
    // 公网直连开启时：监听端口用 peer_id 确定性推导的端口，与桌面端公网地址一致
    let base_p2p = if public_on {
        fxqe_core::easytier::public_mesh_port(&id.peer_id())
    } else if p2p_port > 0 {
        p2p_port as u16
    } else {
        12000
    };
    let mut p2p_bound = None;
    for p in base_p2p..base_p2p.saturating_add(20) {
        if let Ok(l) = TcpListener::bind(("0.0.0.0", p)) {
            p2p_bound = Some((p, l));
            break;
        }
    }
    let actual_p2p = match &p2p_bound {
        Some((p, _)) => *p,
        None => base_p2p,
    };
    log(home_path, &format!("p2p port = {actual_p2p} (bound={})", p2p_bound.is_some()));

    // 记下「别人能连到我的地址」，二维码 / 加群回传都要用；每次启动按当前网络重算
    let hint = if public_on {
        format!("{}:{actual_p2p}", fxqe_core::easytier::public_mesh_ip(&id.peer_id()))
    } else {
        match local_ip() {
            Some(ip) => format!("{ip}:{actual_p2p}"),
            None => String::new(),
        }
    };
    store.config_set("listen_addr", &hint).ok();
    log(home_path, &format!("listen_addr = {hint}"));

    // ---- 2) 局域网发现：手机上「附近」和「只给网络 ID 加好友」靠它 ----
    let nick = store.config_get("nickname").unwrap_or_else(|| "我".into());
    match fxqe_core::discovery::spawn_announcer(
        id.peer_id(),
        nick,
        actual_p2p,
        home_path.to_path_buf(),
    ) {
        Ok(_) => log(home_path, "discovery announcer started"),
        Err(e) => log(home_path, &format!("discovery failed: {e}")),
    }

    // ---- 2.5) 中继批量转发 + 汇聚服务器地址发布（跨公网加好友/离线托管用）----
    if let Ok(st) = Store::open(&home_path.join("fxqe.db")) {
        fxqe_core::relay::spawn_worker(id.clone(), st);
    }
    if let Ok(st) = Store::open(&home_path.join("fxqe.db")) {
        let rdv = st.config_get("rendezvous_server").unwrap_or_default();
        if !rdv.trim().is_empty() {
            let me = id.peer_id();
            let pub_addr = if !hint.is_empty() { hint.clone() } else { format!("127.0.0.1:{actual_p2p}") };
            let _ = std::thread::Builder::new().name("fxqe-rdv".into()).stack_size(16 * 1024 * 1024).spawn(move || loop {
                let _ = fxqe_core::punch::publish(&rdv, &me, &pub_addr, 1500);
                std::thread::sleep(std::time::Duration::from_secs(45));
            });
        }
    }

    // ---- 3) 收消息线程 ----
    if let Some((_, listener)) = p2p_bound {
        let id_p2p = id.clone();
        let home_p2p = home_path.to_path_buf();
        let _ = std::thread::Builder::new().name("fxqe-p2p".into()).stack_size(16 * 1024 * 1024).spawn(move || {
            for st in listener.incoming() {
                let Ok(st) = st else { continue };
                let addr = st.peer_addr().map(|a| a.to_string()).unwrap_or_default();
                let id2 = id_p2p.clone();
                let home2 = home_p2p.clone();
                let _ = std::thread::Builder::new().name("fxqe-sess".into()).stack_size(16 * 1024 * 1024).spawn(move || {
                    if let Ok(session) = link::accept(st, &id2, addr) {
                        if let Ok(store) = Store::open(&home2.join("fxqe.db")) {
                            sync::serve_session(session, &id2, &store);
                        }
                    }
                });
            }
        });
    }

    // ---- 4) 上线同步（后台，失败不影响界面）----
    {
        let id_s = id.clone();
        let home_s = home_path.to_path_buf();
        let _ = std::thread::Builder::new().name("fxqe-sync".into()).stack_size(16 * 1024 * 1024).spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1200));
            let Ok(store) = Store::open(&home_s.join("fxqe.db")) else { return };
            let addrs = sync::addresses_from_config(&store);
            if addrs.is_empty() {
                return;
            }
            let _ = sync::startup_sync(&id_s, &store, &addrs);
        });
    }

    // ---- 5) 界面端口：先绑成功再起线程，返回实际端口给 Java ----
    let base_ui = if ui_port > 0 { ui_port as u16 } else { 8737 };
    for p in base_ui..base_ui.saturating_add(20) {
        if let Ok(l) = TcpListener::bind(("127.0.0.1", p)) {
            let id_ui = id.clone();
            let home_ui = home_path.to_path_buf();
            let _ = std::thread::Builder::new().name("fxqe-ui".into()).stack_size(16 * 1024 * 1024).spawn(move || {
                let _ = fxqe_core::ui_server::serve_listener(l, id_ui, home_ui);
            });
            log(home_path, &format!("ui port = {p}"));
            STARTED_UI_PORT.store(p as i32, Ordering::SeqCst);
            return p as jint;
        }
    }
    log(home_path, "no free ui port");
    -3
}

/// 安卓端自动启动内置 EasyTier：写公共网络配置 → 找 nativeLibraryDir/libeasytier-core.so → 后台拉起并记录日志。
/// 说明：EasyTier 需要创建 TUN 虚拟网卡；有权限（root / 已授权内核环境）时能直接连通公共网络，
/// 无权限的设备会在 easytier.log 写明失败原因（不会影响 FXQE 本身与汇聚服务器等其它连接方式）。
fn start_easytier_android(home: &Path, lib_dir: &str, peer_id: &str, nick: &str, socks5_port: u16) {
    use std::io::Write as _;
    let etlog = home.join("easytier.log");
    let mut lf = std::fs::OpenOptions::new().create(true).append(true).open(&etlog).ok();
    let mut say = |msg: &str| {
        if let Some(f) = lf.as_mut() {
            let _ = writeln!(f, "[{}] {}", fxqe_core::time_stamp(), msg);
            let _ = f.flush();
        }
    };
    let cfg_path = home.join("easytier-public.toml");
    let cfg_toml = fxqe_core::easytier::public_mesh_config_toml(peer_id, nick, true, socks5_port);
    if let Err(e) = std::fs::write(&cfg_path, cfg_toml) {
        say(&format!("[EasyTier] 写配置失败：{e}"));
        return;
    }
    let mut cands: Vec<std::path::PathBuf> = Vec::new();
    if !lib_dir.trim().is_empty() {
        cands.push(Path::new(lib_dir).join("libeasytier-core.so"));
        cands.push(Path::new(lib_dir).join("easytier-core"));
    }
    cands.push(home.join("easytier-core"));
    cands.push(std::path::PathBuf::from("/data/local/tmp/easytier-core"));
    let bin = match cands.into_iter().find(|p| p.exists()) {
        Some(p) => p,
        None => {
            say("[EasyTier] 未找到内置 easytier-core（应随 APK 提供 libeasytier-core.so）");
            return;
        }
    };
    // 能设权限就设 755（nativeLibraryDir 一般已是只读可执行）
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755));
    }
    say(&format!(
        "[EasyTier] 自动启动（无 TUN 模式，SOCKS5 端口 {}）{} -c {} --no-tun（公共网络 {}，节点 {} 个）",
        socks5_port,
        bin.display(),
        cfg_path.display(),
        fxqe_core::easytier::PUBLIC_MESH_NETWORK,
        fxqe_core::easytier::PUBLIC_NODES.len()
    ));
    let out = std::fs::OpenOptions::new().create(true).append(true).open(&etlog).ok();
    let err = std::fs::OpenOptions::new().create(true).append(true).open(&etlog).ok();
    let mut cmd = std::process::Command::new(&bin);
    cmd.arg("-c").arg(&cfg_path).arg("--no-tun");
    if let Some(o) = out {
        cmd.stdout(std::process::Stdio::from(o));
    }
    if let Some(e) = err {
        cmd.stderr(std::process::Stdio::from(e));
    }
    match cmd.spawn() {
        Ok(mut child) => {
            say(&format!("[EasyTier] 已启动 pid={}", child.id()));
            match child.wait() {
                Ok(st) => say(&format!(
                    "[EasyTier] 进程退出：{st}（无 TUN 模式日志见本文件上方；若解析配置失败或端口被占用，可在 FXQE 设置里关闭再重新开启公网直连）"
                )),
                Err(e) => say(&format!("[EasyTier] 等待进程失败：{e}")),
            }
        }
        Err(e) => say(&format!(
            "[EasyTier] 启动失败：{e}（Android 10+ 只能从 nativeLibraryDir 执行；请确认 APK 内含 libeasytier-core.so）"
        )),
    }
}

#[no_mangle]
pub extern "system" fn Java_top_fxqe_app_MainActivity_nativePeerId(
    mut env: JNIEnv,
    _class: JClass,
    home: JString,
    password: JString,
) -> jni::sys::jstring {
    let dir = jstring(&mut env, &home);
    let pwd = jstring(&mut env, &password);
    let peer = Identity::load_encrypted(Path::new(&dir), &pwd)
        .map(|i| i.peer_id())
        .unwrap_or_else(|_| "".into());
    env.new_string(peer).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_top_fxqe_app_MainActivity_nativeVersion(
    mut env: JNIEnv,
    _class: JClass,
) -> jni::sys::jstring {
    env.new_string("FXQE b3.6.0 Beta Android")
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

// ---------------- Android 被控端桥（MediaProjection / 无障碍 / 剪贴板） ----------------
// 字符串统一用 Base64(UTF-8) 跨 JNI，避免 NewStringUTF 对 Emoji 等 4 字节 UTF-8 的兼容问题。

#[no_mangle]
pub extern "system" fn Java_top_fxqe_app_FxqeScreenService_nativeSetScreenFrame(
    mut env: JNIEnv,
    _class: JClass,
    data: JByteArray,
    w: jint,
    h: jint,
    stride: jint,
) {
    let Ok(bytes) = env.convert_byte_array(&data) else { return };
    let _ = fxqe_core::rd::android_bridge::set_screen_rgba(bytes, w.max(0) as u32, h.max(0) as u32, stride.max(0) as u32);
}

#[no_mangle]
pub extern "system" fn Java_top_fxqe_app_FxqeScreenService_nativePollHostAction(
    mut env: JNIEnv,
    _class: JClass,
) -> jni::sys::jstring {
    match fxqe_core::rd::android_bridge::poll_action() {
        Some(cmd) => {
            let b64 = fxqe_core::rd::capture::base64(cmd.as_bytes());
            env.new_string(b64).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
        }
        None => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "system" fn Java_top_fxqe_app_FxqeScreenService_nativeHostResult(
    mut env: JNIEnv,
    _class: JClass,
    id: jint,
    ok: jboolean,
    text_b64: JString,
) {
    let raw = jstring(&mut env, &text_b64);
    let text = if raw.is_empty() {
        String::new()
    } else {
        fxqe_core::rd::capture::base64_decode(&raw)
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_default()
    };
    fxqe_core::rd::android_bridge::deliver_result(id.max(0) as u32, ok != 0, text);
}

#[no_mangle]
pub extern "system" fn Java_top_fxqe_app_FxqeScreenService_nativeSetHostState(
    _env: JNIEnv,
    _class: JClass,
    capture: jboolean,
    accessibility: jboolean,
) {
    fxqe_core::rd::android_bridge::set_host_state(capture != 0, accessibility != 0);
}
