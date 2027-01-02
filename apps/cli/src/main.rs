//! FXQE（原 fxqe）CLI：一个可执行文件，Windows / Linux / macOS 共用；
//! iOS 侧通过 UniFFI 调同一套 fxqe-core。

mod gui_win;

use fxqe_core::easytier::{default_peers, EtConfig, PUBLIC_NODES};
use fxqe_core::identity::Identity;
use fxqe_core::link;
use fxqe_core::proto::{frame, SignedMessage};
use fxqe_core::state::MsgState;
use fxqe_core::store::Store;
use fxqe_core::sync;
use std::io::Write;
use std::net::TcpListener;
use std::path::PathBuf;

fn home() -> PathBuf {
    fxqe_core::default_home()
}

fn db_path() -> PathBuf {
    home().join("fxqe.db")
}

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1).cloned())
}


/// CLI 友好退出：参数/IO/数据库错误直接打印原因并以非 0 退出，不 panic、不打印回溯
trait OrDie<T> { fn or_die(self, msg: &str) -> T; }
impl<T, E: std::fmt::Display> OrDie<T> for Result<T, E> {
    fn or_die(self, msg: &str) -> T {
        match self {
            Ok(v) => v,
            Err(e) => { eprintln!("错误：{msg}：{e}"); std::process::exit(1); }
        }
    }
}
impl<T> OrDie<T> for Option<T> {
    fn or_die(self, msg: &str) -> T {
        match self {
            Some(v) => v,
            None => { eprintln!("错误：缺少或无效参数：{msg}"); std::process::exit(1); }
        }
    }
}

fn password(args: &[String]) -> String {
    if let Some(p) = arg_value(args, "--password") {
        return p;
    }
    if let Ok(p) = std::env::var("FXQE_PASSWORD") {
        return p;
    }
    eprintln!("缺少 --password 或环境变量 FXQE_PASSWORD");
    std::process::exit(2);
}

fn load_identity(args: &[String]) -> Identity {
    match Identity::load_encrypted(&home(), &password(args)) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("读取身份失败：{e}（先执行 fxqe init）");
            std::process::exit(1);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // 一机多实例：--home <目录> 指定独立数据目录（等价于设置 FXQE_HOME）
    if let Some(h) = arg_value(&args, "--home") {
        if !h.trim().is_empty() {
            std::env::set_var("FXQE_HOME", h.trim());
        }
    }
    // Windows 双击 FXQE.exe（无参数）或只带 --xxx 选项时，直接进入界面启动流程，不再显示命令行帮助；
    // 其他平台无参数仍显示帮助，避免脚本里误启动常驻进程。
    let first = args.get(1).map(|s| s.as_str());
    let cmd = match first {
        None => if cfg!(windows) { "run" } else { "help" },
        Some(s) if cfg!(windows) && s.starts_with('-') => "run",
        Some(s) => s,
    };
    match cmd {
        "init" => cmd_init(&args),
        "id" => cmd_id(&args),
        "et" => cmd_et(&args),
        "update" => cmd_update(&args),
        "autostart" => cmd_autostart(&args),
        "rendezvous" => {
            let port = arg_value(&args, "--port").unwrap_or_else(|| "12490".into());
            let host = arg_value(&args, "--bind").unwrap_or_else(|| format!("0.0.0.0:{port}"));
            if let Err(e) = fxqe_core::punch::serve_rendezvous(&host) {
                eprintln!("启动汇聚服务失败：{e}");
            }
        }
        "punch" => {
            let server = arg_value(&args, "--server").unwrap_or_else(|| "127.0.0.1:12490".into());
            let target = arg_value(&args, "--to").unwrap_or_default();
            let me = arg_value(&args, "--me").unwrap_or_else(|| "peer".into());
            if target.is_empty() {
                println!("用法：fxqe punch --server <host:port> --to <对方peer_id> [--me 我的peer_id]");
                return;
            }
            let sock = match fxqe_core::punch::register(&server, &me, 1500) {
                Ok(s) => s,
                Err(e) => { println!("{e}"); return; }
            };
            println!("已注册到 {server}，向 {target} 打洞…");
            let nonce = format!("{}", fxqe_core::now());
            match fxqe_core::punch::punch(&sock, &server, &target, &me, &nonce, 4000) {
                Some(a) => println!("打洞结果：对方地址 {a} 已互相可达（可继续用 FXQE 加好友/同步）"),
                None => println!("打洞失败：对方不在线或网络是对称 NAT"),
            }
        }
        "listen-punch" => {
            let server = arg_value(&args, "--server").unwrap_or_else(|| "127.0.0.1:12490".into());
            let me = arg_value(&args, "--me").unwrap_or_else(|| "peer".into());
            match fxqe_core::punch::register(&server, &me, 1500) {
                Ok(sock) => {
                    println!("等待对方打洞（{me}）…");
                    match fxqe_core::punch::wait_incoming(&sock, 15000) {
                        Some(a) => println!("收到打洞，对方地址 {a}"),
                        None => println!("超时：没人来打洞"),
                    }
                }
                Err(e) => println!("{e}"),
            }
        }
        "serve" => cmd_serve(&args),
        "send" => cmd_send(&args),
        "sync" => cmd_sync(&args),
        "ui" => cmd_ui(&args),
        "web" => cmd_run(&args),
        "run" | "start" => cmd_run(&args),
        "lan" => cmd_lan(&args),
        "game" => cmd_game(&args),
        "status" => cmd_status(&args),
        "revoke" => cmd_revoke(&args),
        "group" => cmd_group(&args),
        "revoke-msg" => cmd_revoke_msg(&args),
        "send-file" => cmd_send_file(&args),
        "remote" | "rc" => cmd_remote(&args),
        "rustdesk" | "rdsk" => cmd_rustdesk(&args),
        "screenshot" | "ss" | "shot" => {
            let out = arg_value(&args, "--out").unwrap_or_else(|| "fxqe-screenshot.bmp".into());
            match fxqe_core::rd::capture::capture_screen() {
                Ok(f) => {
                    let bmp = fxqe_core::rd::capture::encode_bmp(&f);
                    match std::fs::write(&out, &bmp) {
                        Ok(()) => println!("已截屏 {}x{}（内置抓屏，{} 字节 BMP）-> {}", f.width, f.height, bmp.len(), out),
                        Err(e) => println!("写文件失败：{e}"),
                    }
                }
                Err(e) => println!("截屏失败：{e}"),
            }
        }
        "contacts" => cmd_contacts(&args),
        "unread" => cmd_unread(&args),
        "search" => cmd_search(&args),
        "delete-one" => cmd_delete_one(&args),
        "export" => cmd_export(&args),
        "emoji" => cmd_emoji(&args),
        "backup" => cmd_backup(&args),
        "restore" => cmd_restore(&args),
        "retry" => cmd_retry(&args),
        "rank" => cmd_rank(&args),
        "clean" => cmd_clean(&args),
        "logs" => cmd_logs(&args),
        "edit" => cmd_edit(&args),
        "stats" => cmd_stats(&args),
        "pin" => cmd_flag(&args, "pin"),
        "mute" => cmd_flag(&args, "mute"),
        "block" => cmd_flag(&args, "block"),
        "draft" => cmd_draft(&args),
        "clear" => cmd_clear(&args),
        "ttl" => cmd_ttl(&args),
        "forward" => cmd_forward(&args),
        "html" => cmd_html(&args),
        "nodes" => cmd_nodes(&args),
        "heal" => cmd_heal(&args),
        "conflicts" => cmd_conflicts(&args),
        "key" => cmd_key(&args),
        "order" => cmd_order(&args),
        "doc" | "docs" | "manual" => {
            // 内嵌在二进制里的完整 HTML 使用说明：随时导出，不依赖外部文件
            let out = arg_value(&args, "--out");
            match out {
                Some(p) => {
                    let p = p.trim().to_string();
                    match std::fs::write(&p, fxqe_core::HELP_HTML) {
                        Ok(_) => {
                            println!("已导出完整使用说明：{p}（{} 字节）", fxqe_core::HELP_HTML.len());
                            #[cfg(windows)]
                            {
                                let _ = std::process::Command::new("cmd")
                                    .args(["/C", "start", "", &p])
                                    .spawn();
                            }
                            #[cfg(target_os = "macos")]
                            {
                                let _ = std::process::Command::new("open").arg(&p).spawn();
                            }
                            #[cfg(all(unix, not(target_os = "macos")))]
                            {
                                let _ = std::process::Command::new("xdg-open").arg(&p).spawn();
                            }
                        }
                        Err(e) => println!("写入失败：{e}"),
                    }
                }
                None => {
                    // 没有 --out 就写到数据目录，并告诉用户两个入口
                    let p = home().join("使用说明.html");
                    let _ = std::fs::create_dir_all(home());
                    let _ = std::fs::write(&p, fxqe_core::HELP_HTML);
                    println!("完整使用说明已内嵌在程序里（{} 字节），也已导出到：\n  {}", fxqe_core::HELP_HTML.len(), p.display());
                    println!("界面里也可以直接看：启动后访问 http://127.0.0.1:8737/help （Windows 应用窗口点顶部「帮助」按钮）");
                }
            }
        }
        "wipe" => {
            // 紧急销毁：删除本地身份密钥库、数据库、EasyTier 配置与缓存（必须加 --yes 确认）
            if !args.iter().any(|a| a == "--yes") {
                println!("这会永久删除 {} 里的身份密钥、聊天记录和配置，且不可恢复。确认请加 --yes：fxqe wipe --yes", home().display());
            } else {
                let h = home();
                let mut n = 0;
                for name in ["identity.keystore.json", "fxqe.db", "fxqe.db-wal", "fxqe.db-shm", "easytier.toml", "online_peers.txt", "peers.txt", "easytier.log", "easytier.version"] {
                    let p = h.join(name);
                    if p.exists() && std::fs::remove_file(&p).is_ok() { n += 1; }
                }
                println!("已销毁本地数据 {n} 个文件（{}）", h.display());
            }
        }
        "call" => {
            // 语音/视频通话：外部 ffmpeg 采集 → 本程序已加密的 link 会话 → 对方外部播放器
            let to = arg_value(&args, "--to").unwrap_or_default();
            let media = arg_value(&args, "--media").unwrap_or_else(|| "audio".into());
            if to.is_empty() { println!("用法：fxqe call --to <对方ip:端口> [--media audio|video] [--input-cmd \"...\"] [--password 口令]"); return; }
            let id = load_identity(&args);
            let input_cmd = arg_value(&args, "--input-cmd").unwrap_or_else(|| fxqe_core::call::default_capture(&media));
            let mut sess = match fxqe_core::link::dial(&to, &id) {
                Ok(s) => s,
                Err(e) => { println!("连不上 {to}：{e}"); return; }
            };
            let _ = sess.send_value(&fxqe_core::proto::frame("call_open", serde_json::json!({"media": media})));
            match sess.recv_value(8) {
                Ok(r) if r.get("p").and_then(|p| p.get("ok")).and_then(|x| x.as_bool()).unwrap_or(false) => {}
                Ok(r) => { println!("对方拒绝/无法接听：{}", r.get("p").cloned().unwrap_or_default()); return; }
                Err(e) => { println!("对方没有应答：{e}"); return; }
            }
            println!("通话已接通（{media}），采集命令：{input_cmd}（Ctrl+C 结束通话）");
            let mut child = match fxqe_core::call::spawn_shell(&input_cmd, false, true) {
                Some(c) => c,
                None => { println!("采集程序启动失败：{input_cmd}（用 --input-cmd 指定你自己的 ffmpeg 命令）"); return; }
            };
            use std::io::Read;
            if let Some(mut out) = child.stdout.take() {
                let mut buf = [0u8; 1200];
                loop {
                    match out.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if sess.send_value(&fxqe_core::proto::frame("call_chunk", serde_json::json!({"d": hex::encode(&buf[..n])}))).is_err() {
                                println!("连接断开，通话结束"); break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
            let _ = sess.send_value(&fxqe_core::proto::frame("call_end", serde_json::json!({})));
            let _ = sess.recv_value(3);
            let _ = child.wait();
            println!("通话结束");
        }
        "open" => {
            let arg = args.get(2).cloned().unwrap_or_default();
            if arg.is_empty() { println!("用法：fxqe open <文件名或绝对路径>（用系统默认外部播放器/程序打开收到的文件）"); }
            else {
                let p = std::path::Path::new(&arg);
                let path = if p.is_absolute() { p.to_path_buf() } else { fxqe_core::file::files_dir(&home()).join(&arg) };
                if !path.exists() { println!("文件不存在：{}", path.display()); }
                else {
                    #[cfg(windows)]
                    let r = std::process::Command::new("cmd").args(["/C", "start", "", &path.to_string_lossy()]).spawn();
                    #[cfg(target_os = "macos")]
                    let r = std::process::Command::new("open").arg(&path).spawn();
                    #[cfg(all(unix, not(target_os = "macos")))]
                    let r = std::process::Command::new("xdg-open").arg(&path).spawn();
                    match r { Ok(_) => println!("已交给系统默认程序打开：{}", path.display()), Err(e) => println!("打开失败：{e}") }
                }
            }
        }
        "invite" => {
            // 生成一次性邀请码（直接调本机界面服务的 /api/invite/create，或用 --create 打印）
            let port = pick_port(arg_value(&args, "--port").and_then(|v| v.parse().ok()).unwrap_or(8737), 20);
            let body = r#"{}"#;
            match std::process::Command::new("curl").args(["-s", "-m", "3", "-X", "POST", "-H", "Content-Type: application/json", "-d", body, &format!("http://127.0.0.1:{port}/api/invite/create")]).output() {
                Ok(o) if o.status.success() => println!("{}", String::from_utf8_lossy(&o.stdout)),
                _ => println!("请先启动 fxqe run；一次性邀请码也可在网页/界面里生成"),
            }
        }
        "version" | "--version" | "-V" => println!("FXQE b{} (Beta 测试版)", env!("CARGO_PKG_VERSION")),
        _ => help(),
    }
}

fn help() {
    println!(
        r#"FXQE —— 去中心 P2P 通讯（内置 EasyTier 组网）

用法:
  fxqe init --password <密码> [--name 昵称]    生成 ML-DSA-87 身份密钥并建库
  fxqe id --password <密码>                    显示本机节点 ID / 公钥
  fxqe rendezvous [--port 12490]               启动 UDP 汇聚服务器（地址发现 + 按 peer_id 拨号）
  fxqe punch --server h:p --to <peer_id>       向对方 UDP 打洞
  fxqe listen-punch --server h:p --me <我的id>  等待对方打洞
  fxqe run --rendezvous <h:p>                  启动时发布自己地址，支持只凭网络 ID 加好友
  fxqe et probe                                实测全部公共节点连通性
  fxqe et setup                                交互式配置 EasyTier 参数并保存 easytier.toml
  fxqe et config [--network 名] [--ip 10.x]    生成 easytier.toml（含全部公共节点）
  fxqe run --et [--et-setup]                   启动前配置（首次自动向导）并启动 EasyTier
  fxqe et up [--bin easytier-core路径]         拉起 EasyTier（需系统 TUN 权限）
  fxqe serve --password <密码> [--port 12000]  监听并处理连接（含上线同步）
  fxqe sync --password <密码> [--addr ip:port] 主动上线同步：测连通→心跳→双向同步
  fxqe send --password <密码> --to ip:port --text "内容"
  fxqe contacts [--set --peer <id> --name 备注]
  fxqe unread | fxqe search --q 关键字 [--conv c1]
  fxqe delete-one --uuid <ID>      # 只删本地，不通知对方
  fxqe export --conv c1 [--json]
  fxqe emoji import --path <file> [--group 名称] | emoji list | emoji gc
  fxqe backup --password <密码>    # 导出加密备份（含身份）
  fxqe restore --file <备份> --password <密码>
  fxqe retry | fxqe rank --addr a --addr b | fxqe clean --days 30
  fxqe logs export | fxqe stats
  fxqe pin/mute/block --conv c1|--peer id [--off]
  fxqe draft --conv c1 [--text 草稿内容]   存/读草稿
  fxqe ttl --conv c1 --days 7              定时销毁（0 关闭）
  fxqe clear --conv c1 [--before-days 30]  清空/清理会话
  fxqe forward --to ip:port --uuid <ID> [--text 附言]
  fxqe html --conv c1                       导出 HTML
  fxqe nodes list|add|rm|relay|enable|probe|validate|export|import|reset  节点清单（可编辑）
  fxqe nodes template [--list | --id vps --host 1.2.3.4 --name 名称]    按模板一键加节点
  fxqe nodes paste --file <文本文件>               批量粘贴导入（一行一个地址）
  fxqe heal [--timeout 1200] [--dry]               节点体检：并发探测+自动剔除失效中继
  fxqe heal restore --url <地址>                   恢复被自动停用的节点
  fxqe heal prune                                  删除已确认死亡的节点
  fxqe key export --file me.qkey --password <密码> [--note 说明]   导出私钥加密备份
  fxqe key inspect --file me.qkey                  看备份指纹（不解密）
  fxqe key import --file me.qkey --password <密码> --new-password <密码>   恢复身份
  fxqe conflicts [--limit 20]                      查看消息冲突合并记录
  fxqe order --conv c1                             按逻辑时钟排序显示会话消息
  fxqe edit --to ip:port --uuid <ID> --text 新内容
  fxqe status --password <密码>
  fxqe revoke --password <密码> [--reason 原因] 生成密钥撤销声明
  fxqe group create --id g1 --name 群名 [--mode A|B]   创建并签名群元数据
  fxqe group list                                      列出本地群
  fxqe ui --password <密码> [--port 8737]     打开图形界面（浏览器访问本地页面）
  fxqe run [--name 昵称] [--home 数据目录] [--port 8737] [--listen 12000]
           [--browser|--web 只用网页版] [--no-open 不开界面] [--public 内置公网直连] [--et] [--bin easytier-core路径]
        Windows 默认打开 Win32 原生 QQ 风格窗口；--browser 才只用浏览器
        一机多实例：每个实例用不同 --home（或 FXQE_HOME）+ 不同 --port/--listen，端口被占会自动顺延
        一键启动：没有身份就自动建，建好直接起服务并打开网页（不需要管理员权限）
  fxqe call --to <ip:端口> [--media audio|video|screen|camera] [--input-cmd "采集命令"]  语音/视频/看屏/摄像头（流走已验证的加密会话）
  fxqe lan status|on|off|rename <名>|params [--p2p on|off] [--udp on|off] [--ipv6 on|off] [--protocol tcp|udp] [--mtu 1380] [--upnp on|off]
  fxqe game status|scan|start <好友ID>|stop|add --game 名称 --port 25565 --proto tcp|udp [--name 备注]|rm --port 25565
  fxqe web [--port 8737]                    Linux/桌面端用网页界面启动（与 Windows 网页版同一套 UI）
  fxqe open <文件名或路径>                  用系统默认外部播放器/程序打开收到的文件
  fxqe invite [--port 8801]                生成一次性加好友邀请码（调用已启动的本机服务）
  fxqe doc [--out 文件]                     导出内嵌的完整 HTML 使用说明（不传 --out 时写到数据目录 使用说明.html）
  fxqe wipe --yes                          紧急销毁本地数据（身份密钥库、数据库、EasyTier 配置等）
  fxqe et online | fxqe et update [--force]   立即探测在线公共节点 / 立即更新内置 EasyTier
  fxqe update [--check] [--force] [--file 包.zip]  检查并替换新版本（--file 用下载好的本地包离线更新）
  fxqe autostart on|off|status                开启/关闭/查看开机自启
  fxqe revoke-msg --password <密码> --to ip:port --uuid <消息ID>   撤回一条已发消息
  fxqe send-file --password <密码> --to ip:port --path <文件> [--expire-days 7]  发文件（签名+分片）
  fxqe ss [--out 图.bmp]（同 screenshot）    内置抓屏保存 BMP；fxqe rc = remote 短别名
  fxqe remote invite --perm view|control|temp [--ttl 600]                生成远控邀请（签名）
  fxqe remote request --to ip:port --invite-file <邀请.json>             发起远控
  fxqe remote list                                                       查看远控会话
  fxqe remote end --to ip:port --session <会话ID>                        断开远控
  fxqe remote input --to ip:port --session <ID> --action click --x 0.5 --y 0.5  发送远控输入（move/click/scroll/key/text/down/up/move_rel/key_down/key_up）
  fxqe rustdesk [--no-fullscreen]          打开随包内置的 RustDesk（固定默认远程，默认全屏）
"#
    );
}

fn cmd_rustdesk(args: &[String]) {
    let fullscreen = !args.iter().any(|a| a == "--no-fullscreen");
    match fxqe_core::rdengine::start_with_options(&home(), fullscreen) {
        Ok(pid) => {
            println!(
                "RustDesk 已启动{}（pid={}）；引擎：{}",
                if fullscreen { "（默认全屏）" } else { "" },
                pid,
                fxqe_core::rdengine::find_engine(&home())
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| "未找到".into())
            );
            if fullscreen {
                // 命令行进程马上退出，必须等主窗口真正切到全屏再返回。
                fxqe_core::rdengine::wait_fullscreen(pid, 45_000);
            }
        }
        Err(e) => {
            eprintln!("启动 RustDesk 失败：{e}");
            std::process::exit(1);
        }
    }
}

fn cmd_remote(args: &[String]) {
    use fxqe_core::remote::{Invite, Permission};
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("list");
    match sub {
        "invite" => {
            let id = load_identity(args);
            let perm = match arg_value(args, "--perm").as_deref() {
                Some("view") => Permission::ViewOnly,
                Some("temp") => Permission::TempControl,
                _ => Permission::Control,
            };
            let ttl: i64 = arg_value(args, "--ttl").and_then(|v| v.parse().ok()).unwrap_or(600);
            let inv = Invite::create(&id, perm, ttl);
            let path = home().join(format!("{}.json", inv.invite_id));
            std::fs::write(&path, serde_json::to_string_pretty(&inv).unwrap_or_default()).ok();
            println!("邀请已生成（{}，{} 秒后失效）", inv.permission.as_str(), ttl);
            println!("  invite_id : {}", inv.invite_id);
            println!("  file      : {}", path.display());
            println!("  校验      : {}", inv.verify());
        }
        "request" => {
            let id = load_identity(args);
            let to = arg_value(args, "--to").or_die("--to ip:port");
            let inv_path = arg_value(args, "--invite-file").or_die("--invite-file 邀请文件");
            let raw = std::fs::read(&inv_path).or_die("读邀请文件失败");
            let inv: Invite = serde_json::from_slice(&raw).or_die("邀请格式不对");
            if !inv.verify() {
                eprintln!("邀请签名校验失败，拒绝使用");
                std::process::exit(1);
            }
            let store = Store::open(&db_path()).or_die("db");
            let mut s = match link::dial(&to, &id) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("连接失败：{e}");
                    std::process::exit(1);
                }
            };
            s.send_value(&serde_json::json!({
                "t": "remote_request",
                "p": { "invite": inv },
                "ts": fxqe_core::now()
            })
            .clone())
            .ok();
            match s.recv_value(20) {
                Ok(v) if v.get("t").and_then(|x| x.as_str()) == Some("remote_accept") => {
                    let p = v.get("p").cloned().unwrap_or_default();
                    let sid = p.get("session_id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let perm = p.get("permission").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    println!("远控已建立  session={sid}  permission={perm}");
                    store.log("info", "remote_accept", &sid);
                }
                Ok(v) => println!("对方拒绝：{v}"),
                Err(e) => eprintln!("等待失败：{e}"),
            }
        }
        "input" => {
            let id = load_identity(args);
            let to = arg_value(args, "--to").or_die("--to ip:port");
            let sid = arg_value(args, "--session").or_die("--session 会话ID");
            let action = arg_value(args, "--action").unwrap_or_else(|| "click".into());
            let mut p = serde_json::json!({
                "session_id": sid, "action": action,
                "x": arg_value(args, "--x").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.5),
                "y": arg_value(args, "--y").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.5),
                "button": arg_value(args, "--button").unwrap_or_else(|| "left".into()),
                "delta": arg_value(args, "--delta").and_then(|v| v.parse::<i64>().ok()).unwrap_or(1),
                "key": arg_value(args, "--key").unwrap_or_default(),
                "text": arg_value(args, "--text").unwrap_or_default(),
            });
            let mut s = match link::dial(&to, &id) {
                Ok(s) => s,
                Err(e) => { eprintln!("连接失败：{e}"); std::process::exit(1); }
            };
            let _ = s.send_value(&serde_json::json!({"t": "remote_input", "p": p.clone(), "ts": fxqe_core::now()}));
            match s.recv_value(10) {
                Ok(v) => {
                    let ok = v.get("p").and_then(|x| x.get("ok")).and_then(|x| x.as_bool()).unwrap_or(false);
                    if ok { println!("输入已注入：{action}"); }
                    else { eprintln!("被拒绝/失败：{}", v.get("p").cloned().unwrap_or_default()); std::process::exit(1); }
                }
                Err(e) => { eprintln!("等待失败：{e}"); std::process::exit(1); }
            }
            let _ = p;
        }
        "list" => {
            let id = load_identity(args);
            let store = Store::open(&db_path()).or_die("db");
            println!("本机 {} 的远控会话：", id.peer_id());
            let rows = store.remote_sessions();
            if rows.is_empty() {
                println!("  （无）");
            }
            for r in rows {
                println!("  {}  host={} guest={} perm={} state={} 到期={}", r.0, r.1, r.2, r.3, r.4, r.5);
            }
        }
        "end" => {
            let id = load_identity(args);
            let to = arg_value(args, "--to").or_die("--to ip:port");
            let sid = arg_value(args, "--session").or_die("--session 会话ID");
            let mut s = match link::dial(&to, &id) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("连接失败：{e}");
                    std::process::exit(1);
                }
            };
            s.send_value(&serde_json::json!({
                "t": "remote_bye",
                "p": { "session_id": sid },
                "ts": fxqe_core::now()
            })
            .clone())
            .ok();
            match s.recv_value(10) {
                Ok(_) => println!("已断开 {sid}"),
                Err(e) => eprintln!("对方无响应：{e}（本地已视为断开）"),
            }
        }
        _ => println!("用法：remote invite|request|input|list|end"),
    }
}

fn cmd_send_file(args: &[String]) {
    let id = load_identity(args);
    let store = Store::open(&db_path()).or_die("打开库失败");
    let to = arg_value(args, "--to").unwrap_or_else(|| {
        eprintln!("缺少 --to ip:port");
        std::process::exit(1)
    });
    let path = arg_value(args, "--path").unwrap_or_else(|| {
        eprintln!("缺少 --path 文件路径");
        std::process::exit(1)
    });
    let days: i64 = arg_value(args, "--expire-days")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    match fxqe_core::file::send_file(&to, &id, &store, "", &path, days) {
        Ok((uuid, state)) => {
            println!("文件已发出  uuid={uuid}  状态={state}");
        }
        Err(e) => {
            eprintln!("发送失败: {e}");
            std::process::exit(1);
        }
    }
}

fn cmd_init(args: &[String]) {
    let pw = password(args);
    let dir = home();
    std::fs::create_dir_all(&dir).or_die("创建目录失败");
    if dir.join("identity.keystore.json").exists() {
        eprintln!("已存在身份密钥：{}", dir.display());
        std::process::exit(1);
    }
    let id = Identity::generate();
    id.save_encrypted(&dir, &pw).or_die("保存密钥失败");
    let store = Store::open(&db_path()).or_die("建库失败");
    let name = arg_value(args, "--name").unwrap_or_else(|| "本机".into());
    store.upsert_public_key(&id.public_hex(), &id.peer_id(), Some(&name)).ok();
    store.config_set("nickname", &name).ok();
    store.config_set("network_name", "fxqe-default").ok();
    store.config_set("network_secret", &format!("qk-{}", &id.peer_id()[..12])).ok();
    store.log("info", "identity_init", &id.peer_id());
    println!("初始化完成");
    println!("  节点 ID : {}", id.peer_id());
    println!("  公钥    : {}…", &id.public_hex()[..32]);
    println!("  目录    : {}", dir.display());
}

fn cmd_id(args: &[String]) {
    let id = load_identity(args);
    println!("peer_id = {}", id.peer_id());
    println!("public_key = {}", id.public_hex());
    println!("public_key_bytes = {}", id.public_bytes().len());
    println!("签名算法 = ML-DSA-87 (FIPS 204, Level 5)");
}

fn cmd_et(args: &[String]) {
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("probe");
    match sub {
        "probe" => {
            println!("公共节点实测（tcp 直连，1200ms 超时）：");
            let results = fxqe_core::easytier::probe_all(1200);
            let mut alive = 0;
            for r in &results {
                let state = if r.reachable {
                    alive += 1;
                    format!("可达 {}ms", r.rtt_ms.unwrap_or(0))
                } else if r.url.starts_with("tcp://") {
                    "不可达".to_string()
                } else {
                    "未判定（udp）".to_string()
                };
                println!("  {:<20} {:<38} [{}] {}", r.name, r.url, r.source, state);
            }
            println!("合计 {} 个节点，tcp 可达 {} 个", results.len(), alive);
        }
        "config" => {
            let store = Store::open(&db_path()).or_die("建库失败");
            let network = arg_value(args, "--network")
                .or_else(|| store.config_get("network_name"))
                .unwrap_or_else(|| "fxqe-default".into());
            let secret = store
                .config_get("network_secret")
                .unwrap_or_else(|| "fxqe-secret".into());
            let ip = arg_value(args, "--ip");
            let cfg = EtConfig {
                inst_name: "fxqe".into(),
                network,
                network_secret: secret,
                ipv4: ip.clone(),
                dhcp: ip.is_none(),
                listeners: vec!["tcp://0.0.0.0:11010".into(), "udp://0.0.0.0:11010".into()],
                peers: fxqe_core::easytier::peers_for_config(&home()),
                hostname: Some("fxqe".into()),
                flags: fxqe_core::easytier::EtFlags::default(),
            };
            let path = home().join("easytier.toml");
            cfg.write(&path).or_die("写配置失败");
            println!("已生成 {}", path.display());
            println!("包含 {} 个公共节点：", PUBLIC_NODES.len());
            for n in PUBLIC_NODES {
                println!("  {}  {}", n.url, n.source);
            }
        }
        "up" => {
            let bin = easytier_bin(args);
            let cfg = home().join("easytier.toml");
            if !cfg.exists() {
                eprintln!("请先执行 fxqe et config");
                std::process::exit(1);
            }
            match fxqe_core::easytier::EtProcess::spawn(&bin, &cfg, &home().join("easytier.log")) {
                Ok(mut p) => {
                    println!("EasyTier 已启动 pid={}", p.pid());
                    std::thread::sleep(std::time::Duration::from_secs(3));
                    println!("存活检查：{}", if p.is_running() { "运行中" } else { "已退出（检查 TUN/权限）" });
                    println!("日志：{}", home().join("easytier.log").display());
                }
                Err(e) => eprintln!(
                    "启动 EasyTier 失败：{e}（可先 `fxqe et config` 后手动运行 easytier-core -c easytier.toml）"
                ),
            }
        }
        "setup" => {
            et_setup_wizard(&home(), true);
        }
        "update" => {
            let bin = easytier_bin(args);
            let dir = easytier_dir(&bin, &home());
            match fxqe_core::easytier::update_easytier(&dir, args.iter().any(|a| a == "--force")) {
                Ok(msg) => println!("{msg}（目录：{}）", dir.display()),
                Err(e) => println!("更新失败：{e}"),
            }
        }
        "online" => {
            println!("正在实测公共节点（tcp 1500ms 超时）…");
            let n = fxqe_core::easytier::refresh_online(&home(), 1500);
            println!("确认在线 {} 个节点，已写入 {}", n, home().join("online_peers.txt").display());
            for u in fxqe_core::easytier::cached_online_peers(&home(), 3600) {
                println!("  {u}");
            }
        }
        _ => println!("未知子命令 et {sub}"),
    }
}


/// 后台重试线程：每 60 秒扫一次待发队列，最多 6 次，不阻塞界面
fn spawn_retrier(id: Identity) {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
        if let Ok(store) = Store::open(&db_path()) {
            if store.pending_count() > 0 {
                let (ok, fail) = fxqe_core::features::retry_once(&id, &store);
                if ok + fail > 0 {
                    store.log("info", "retry_batch", &format!("ok={ok} fail={fail}"));
                }
            }
        }
    });
}

fn cmd_serve(args: &[String]) {
    let id = load_identity(args);
    let _store = Store::open(&db_path()).or_die("建库失败");
    let port: u16 = arg_value(args, "--port")
        .and_then(|p| p.parse().ok())
        .unwrap_or(12000);
    let bind = format!("0.0.0.0:{port}");
    let listener = TcpListener::bind(&bind).or_die("端口占用");
    println!("fxqe 监听中 {bind}  peer={}", id.peer_id());

    // 上线同步：后台线程，不阻塞首屏
    {
        let id2 = id.clone();
        std::thread::spawn(move || {
            let store2 = Store::open(&db_path()).or_die("sync db");
            let addrs = sync::addresses_from_config(&store2);
            if addrs.is_empty() {
                return;
            }
            for o in sync::startup_sync(&id2, &store2, &addrs) {
                println!(
                    "[sync] {} ok={} rtt={}ms 群+{} 消息+{} 推送{} {}",
                    o.addr,
                    o.ok,
                    o.rtt_ms,
                    o.groups_pulled,
                    o.msgs_pulled,
                    o.msgs_pushed,
                    o.error.unwrap_or_default()
                );
            }
        });
    }

    if let Ok(st) = Store::open(&db_path()) {
        fxqe_core::relay::spawn_worker(id.clone(), st);
    }
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let addr = stream.peer_addr().map(|a| a.to_string()).unwrap_or_default();
        let id3 = id.clone();
        std::thread::spawn(move || match link::accept(stream, &id3, addr) {
            Ok(session) => {
                let store3 = Store::open(&db_path()).or_die("worker db");
                sync::serve_session(session, &id3, &store3);
            }
            Err(e) => eprintln!("握手失败：{e}"),
        });
    }
}

fn cmd_send(args: &[String]) {
    let id = load_identity(args);
    let to = arg_value(args, "--to").or_die("--to ip:port");
    let text = arg_value(args, "--text").unwrap_or_default();
    // 会话 ID 必须在握手之后确定：默认用对方的 peer_id，而不是自己的。
    // 早期版本这里回退成自己的 peer_id，会导致「自己发的消息落在自己的会话里」，
    // 同步时按 peer_id 找会话就永远找不到东西可推——这是必须修掉的一处。
    let explicit_conv = arg_value(args, "--conv");
    let mut session = match link::dial(&to, &id) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("连接失败：{e}");
            std::process::exit(1);
        }
    };
    let conv = explicit_conv.unwrap_or_else(|| session.peer.peer_id.clone());
    // 敏感词拦截：群聊用群主签名的词表，私聊用本地词表；全部本地运算，不外发
    {
        let store = Store::open(&db_path()).or_die("db");
        let mut words: Vec<String> = store
            .config_get("sensitive_words")
            .map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
            .unwrap_or_default();
        if let Some(g) = store.groups().into_iter().find(|g| g.id == conv) {
            if let Ok(meta) = serde_json::from_str::<fxqe_core::group::GroupMeta>(&g.meta_json) {
                words.extend(meta.sensitive_words.clone());
            }
        }
        if let Some(hit) = fxqe_core::features::hit_sensitive(&text, &words) {
            eprintln!("已拦截：命中群规则敏感词「{hit}」，消息未发送");
            std::process::exit(3);
        }
    }
    let store = Store::open(&db_path()).or_die("db");
    let peer_hex = hex::encode(&session.peer.public_key);
    store
        .upsert_contact(&session.peer.peer_id, &peer_hex, &to, None)
        .ok();
    store.upsert_public_key(&peer_hex, &session.peer.peer_id, None).ok();
    let seq = store.conv_cursor(&conv) + 1;
    let text = match fxqe_core::doubleratchet::encrypt_message(&store, &id, &conv, &text) {
        Some(t) => t,
        None => { eprintln!("加密失败：缺少对方的密钥协商信息，消息未发送"); return; }
    };
    let msg = SignedMessage::create(&id, &conv, &text, "text", seq);
    let payload = serde_json::to_value(&msg).unwrap_or(serde_json::Value::Null);
    store
        .insert_message_at(
            &msg.uuid,
            &conv,
            &msg.sender,
            &msg.sender_public,
            msg.seq,
            &msg.body.kind,
            &serde_json::to_string(&msg.body).unwrap_or_default(),
            &msg.signature,
            MsgState::Pending.as_str(),
            Some(msg.ts),
            msg.hlc.as_deref(),
        )
        .ok();
    if let Some(p) = &msg.pow { store.set_message_pow(&msg.uuid, &p.to_db()); }
    if let Err(e) = session.send_value(&frame("msg", payload.clone())) {
        let _ = payload;
        eprintln!("发送失败：{e}");
        store.set_state(&msg.uuid, MsgState::Failed.as_str()).ok();
        store.enqueue_outbox(&msg.uuid, &conv, &session.peer.peer_id, &text);
        std::process::exit(1);
    }
    store.set_state(&msg.uuid, MsgState::Sent.as_str()).ok();
    match session.recv_value(15) {
        Ok(v) => {
            let t = v.get("t").and_then(|x| x.as_str()).unwrap_or("");
            if t == "ack" {
                store.set_state(&msg.uuid, MsgState::Delivered.as_str()).ok();
                println!("已送达  uuid={} seq={}", msg.uuid, msg.seq);
            } else if t == "sig_fail" {
                store.set_state(&msg.uuid, MsgState::Failed.as_str()).ok();
                store.log("error", "send_sig_fail", &msg.uuid);
                println!("对方验签失败：{}", v.get("p").cloned().unwrap_or_default());
            } else {
                store.set_state(&msg.uuid, MsgState::RemoteAck.as_str()).ok();
                println!("其他响应：{v}");
            }
        }
        Err(e) => {
            store.set_state(&msg.uuid, MsgState::Failed.as_str()).ok();
            store.enqueue_outbox(&msg.uuid, &conv, &session.peer.peer_id, &text);
            eprintln!("未收到回执：{e}（已进 pending_outbox）");
            std::process::exit(1);
        }
    }
}

fn cmd_ui(args: &[String]) {
    let id = load_identity(args);
    let port: u16 = arg_value(args, "--port")
        .and_then(|p| p.parse().ok())
        .unwrap_or(8737);
    let home = home();

    // 1) 本机监听线程，接收对方连接（含上线同步请求）
    {
        let id1 = id.clone();
        let home1 = home.clone();
        std::thread::spawn(move || {
            if let Ok(listener) = TcpListener::bind(("0.0.0.0", 12000)) {
                for st in listener.incoming() {
                    let Ok(st) = st else { continue };
                    let addr = st.peer_addr().map(|a| a.to_string()).unwrap_or_default();
                    let id3 = id1.clone();
                    let home3 = home1.clone();
                    std::thread::spawn(move || {
                        if let Ok(session) = link::accept(st, &id3, addr) {
                            if let Ok(s3) = Store::open(&home3.join("fxqe.db")) {
                                sync::serve_session(session, &id3, &s3);
                            }
                        }
                    });
                }
            }
        });
    }

    // 2) 上线同步线程：连通性测试 → 原格式心跳 → 双向增量同步（含群）
    {
        let id4 = id.clone();
        let home4 = home.clone();
        std::thread::spawn(move || {
            let store = match Store::open(&home4.join("fxqe.db")) {
                Ok(s) => s,
                Err(_) => return,
            };
            let addrs = sync::addresses_from_config(&store);
            if addrs.is_empty() {
                return;
            }
            for o in sync::startup_sync(&id4, &store, &addrs) {
                println!(
                    "[上线同步] {} ok={} rtt={}ms 群+{} 消息+{} 推送{}",
                    o.addr, o.ok, o.rtt_ms, o.groups_pulled, o.msgs_pulled, o.msgs_pushed
                );
            }
        });
    }

    println!("本机同时在 12000 端口监听，可直接接收对方连接。");
    if let Err(e) = fxqe_core::ui_server::serve(port, id, home) {
        eprintln!("界面启动失败：{e}");
    }
}


/// 一键启动：缺身份就建，建好就起服务，起完就开浏览器。
/// 全程只监听本地高位端口，不需要管理员权限；
/// 只有指定 --et（拉起 EasyTier 建 TUN）且系统没给权限时才尝试提权。
fn cmd_run(args: &[String]) {
    let home = home();
    std::fs::create_dir_all(&home).ok();

    // ---- 1) 身份 ----
    let gui_mode = cfg!(windows)
        && !args.iter().any(|a| a == "--no-open")
        && !args.iter().any(|a| a == "--browser" || a == "--web");
    // 启动时不再显示开发者信息卡；同一张卡只在「更多 → 帮助」里显示
    let has_keystore = home.join("identity.keystore.json").exists();
    let pw = match arg_value(args, "--password").or_else(|| std::env::var("FXQE_PASSWORD").ok()) {
        Some(p) => p,
        None => {
            #[cfg(windows)]
            {
                if gui_mode {
                    // 双击 exe 直接启动：隐藏黑框控制台，口令用原生 Win32 窗口询问/设置
                    //gui_win::hide_console_if_own();
                    gui_password_flow(&home, has_keystore)
                } else if has_keystore {
                    interactive_password()
                } else {
                    let generated = random_password();
                    println!("首次启动，已自动生成身份与口令。");
                    println!("  口令：{generated}");
                    println!("  ↑ 记下来，卸载重装或换机恢复私钥时要用。");
                    generated
                }
            }
            #[cfg(not(windows))]
            if has_keystore {
                interactive_password()
            } else {
                let generated = random_password();
                println!("首次启动，已自动生成身份与口令。");
                println!("  口令：{generated}");
                println!("  ↑ 记下来，卸载重装或换机恢复私钥时要用。");
                generated
            }
        }
    };

    let id = if home.join("identity.keystore.json").exists() {
        match Identity::load_encrypted(&home, &pw) {
            Ok(id) => id,
            Err(e) => {
                #[cfg(windows)]
                if gui_mode { gui_win::alert(&format!("读取身份失败：{e}\n请确认启动口令正确，或数据目录没有被改动。")); }
                eprintln!("读取身份失败：{e}");
                std::process::exit(1);
            }
        }
    } else {
        let id = Identity::generate();
        if let Err(e) = id.save_encrypted(&home, &pw) {
            #[cfg(windows)]
            if gui_mode { gui_win::alert(&format!("保存身份失败：{e}")); }
            eprintln!("保存身份失败：{e}");
            std::process::exit(1);
        }
        let store = Store::open(&db_path()).or_die("建库失败");
        let name = arg_value(args, "--name").unwrap_or_else(|| "我".into());
        store.upsert_public_key(&id.public_hex(), &id.peer_id(), Some(&name)).ok();
        store.config_set("nickname", &name).ok();
        store.config_set("network_name", "fxqe-default").ok();
        store.log("info", "identity_init", &id.peer_id());
        println!("身份已创建。");
        id
    };

    // 已存在身份时也能在启动时改昵称（相当于启动时设置自己的对外名字）
    if let Some(n) = arg_value(args, "--name") {
        if !n.trim().is_empty() {
            if let Ok(st) = Store::open(&db_path()) {
                st.config_set("nickname", n.trim()).ok();
                st.upsert_public_key(&id.public_hex(), &id.peer_id(), Some(n.trim())).ok();
            }
        }
    }

    // ---- 1.6) 自身更新：启动时自动检查并替换旧版文件（PCL2 式，下次启动生效）----
    // 默认开启，设置里可关；--no-update 用于临时跳过（排障/离线）
    if !args.iter().any(|a| a == "--no-update") {
        if let Ok(st) = Store::open(&db_path()) {
            fxqe_core::appupdate::spawn_startup_check(st);
        }
    }

    // ---- 1.7) 首次启动向导：设置本机虚拟局域网（EasyTier）----
    #[cfg(windows)]
    if gui_mode {
        gui_win::lan_onboarding(&home, &id);
    }

    // ---- 1.8) 虚拟局域网开关（内置 EasyTier；每台机器自己的网络，加好友自动交换配置）----
    let public_flag = args.iter().any(|a| a == "--public");
    let no_public = args.iter().any(|a| a == "--no-public");
    if let Ok(st) = Store::open(&db_path()) {
        fxqe_core::lan::ensure_own(&st, &id);
        if public_flag { fxqe_core::lan::set_enabled(&st, true).ok(); }
        if no_public { fxqe_core::lan::set_enabled(&st, false).ok(); }
    }
    let public_on = if no_public {
        false
    } else if public_flag {
        true
    } else {
        Store::open(&db_path()).ok().map(|s| fxqe_core::lan::enabled(&s)).unwrap_or(false)
    };

    // ---- 2) 端口 ----
    let default_listen = if public_on && !args.iter().any(|a| a.contains("--listen")) {
        fxqe_core::lan::lan_port(&id.peer_id())
    } else {
        12000
    };
    let listen_port = pick_port(
        arg_value(args, "--listen").and_then(|v| v.parse().ok()).unwrap_or(default_listen),
        20,
    );
    let ui_port = pick_port(
        arg_value(args, "--port").and_then(|v| v.parse().ok()).unwrap_or(8737),
        20,
    );

    // 记下监听地址，别人加好友时能直接拿到
    let host_hint = arg_value(args, "--addr-hint")
        .or_else(|| if public_on {
            // 虚拟局域网开启时对外公布确定性虚拟地址（若显式 --listen 改过端口，用实际监听端口）
            let base_port = fxqe_core::lan::lan_port(&id.peer_id());
            if listen_port == base_port {
                Some(fxqe_core::lan::lan_addr(&id.peer_id()))
            } else {
                Some(format!("{}:{}", fxqe_core::lan::lan_ip(&id.peer_id()), listen_port))
            }
        } else { None })
        .or_else(|| local_ip().map(|ip| format!("{ip}:{listen_port}")))
        .unwrap_or_else(|| format!("127.0.0.1:{listen_port}"));
    if let Ok(store) = Store::open(&db_path()) {
        store.config_set("listen_addr", &host_hint).ok();
        if let Some(rdv) = arg_value(args, "--rendezvous") {
            if !rdv.trim().is_empty() {
                store.config_set("rendezvous_server", rdv.trim()).ok();
            }
        }
    }
    // 汇聚服务器：定期发布「peer_id → 我的地址」，别人只凭网络 ID 就能拨号
    if let Ok(store) = Store::open(&db_path()) {
        let rdv = store.config_get("rendezvous_server").unwrap_or_default();
        if !rdv.is_empty() {
            let me = id.peer_id();
            let pub_addr = arg_value(args, "--public-addr").unwrap_or_else(|| host_hint.clone());
            std::thread::spawn(move || loop {
                match fxqe_core::punch::publish(&rdv, &me, &pub_addr, 1500) {
                    Ok(a) => println!("[rendezvous] 已发布地址 {me} -> {a}（{rdv}）"),
                    Err(e) => println!("[rendezvous] {e}"),
                }
                std::thread::sleep(std::time::Duration::from_secs(45));
            });
        }
    }

    // ---- 3) 发现广播 ----
    let nick = arg_value(args, "--name")
        .or_else(|| Store::open(&db_path()).ok().and_then(|s| s.config_get("nickname")))
        .unwrap_or_else(|| "我".into());
    match fxqe_core::discovery::spawn_announcer(id.peer_id(), nick.clone(), listen_port, home.clone()) {
        Ok(_) => println!("已开启局域网发现（UDP {}），同网段的 fxqe 能互相看见。", fxqe_core::discovery::DISCOVERY_PORT),
        Err(e) => println!("局域网发现没起来（可能端口被占）：{e}"),
    }
    // 开服播报器：好友在「一起玩游戏」里扫描时，本机回复当前监听/登记的游戏端口
    fxqe_core::gamelan::spawn_responder(home.clone(), id.clone());
    // 共享文件夹挂载：启动时重新映射 Windows 盘符，并开启后台自动同步
    fxqe_core::mount::ensure_drives(&home);
    fxqe_core::mount::spawn_syncer(home.clone(), id.clone());

    // ---- 4) 收消息 ----
    {
        let id1 = id.clone();
        let home1 = home.clone();
        std::thread::spawn(move || {
            if let Ok(listener) = TcpListener::bind(("0.0.0.0", listen_port)) {
                for st in listener.incoming() {
                    let Ok(st) = st else { continue };
                    let addr = st.peer_addr().map(|a| a.to_string()).unwrap_or_default();
                    let id3 = id1.clone();
                    let home3 = home1.clone();
                    std::thread::spawn(move || {
                        if let Ok(session) = link::accept(st, &id3, addr) {
                            if let Ok(s3) = Store::open(&home3.join("fxqe.db")) {
                                sync::serve_session(session, &id3, &s3);
                            }
                        }
                    });
                }
            }
        });
    }

    // ---- 4.5) 中继批量转发线程 ----
    if let Ok(st) = Store::open(&home.join("fxqe.db")) {
        fxqe_core::relay::spawn_worker(id.clone(), st);
    }

    // ---- 5) 上线同步 ----
    {
        let id4 = id.clone();
        let home4 = home.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(600));
            let Ok(store) = Store::open(&home4.join("fxqe.db")) else { return };
            let addrs = sync::addresses_from_config(&store);
            if addrs.is_empty() {
                return;
            }
            for o in sync::startup_sync(&id4, &store, &addrs) {
                if o.ok {
                    println!("[同步] {} 收 {} 发 {}", o.addr, o.msgs_pulled, o.msgs_pushed);
                }
            }
        });
    }

    // ---- 6) 打开浏览器 ----
    let url = format!("http://127.0.0.1:{ui_port}");
    println!();
    println!("  fxqe 已启动");
    println!("  ────────────────────────────────────────");
    println!("  网络 ID   {}", id.peer_id());
    println!("  指纹      {}", id.fingerprint());
    println!("  本机监听  0.0.0.0:{listen_port}");
    println!("  界面      {url}");
    println!("  数据目录  {}", home.display());
    if let Some(ip) = local_ip() {
        println!("  局域网    {ip}:{listen_port}");
    }
    println!("  ────────────────────────────────────────");
    println!("  按 Ctrl+C 退出。加好友/建群/禁言都在网页里点。");
    println!();

    // 打开浏览器：非 Windows 默认打开网页版；Windows 默认走 QQ 风格独立应用窗口，
    // 加 --browser / --web 则只用默认浏览器打开同一套网页 GUI。
    let want_browser = cfg!(not(windows)) || args.iter().any(|a| a == "--browser" || a == "--web");
    if want_browser && !args.iter().any(|a| a == "--no-open") {
        open_browser(&url);
    }

    // ---- 7) EasyTier（可选）----
    if args.iter().any(|a| a == "--et") {
        // 启动前先配置 EasyTier 参数并保存本地（已存在 easytier.toml 则跳过；--et-setup 可重新配置）
        et_setup_wizard(&home, args.iter().any(|a| a == "--et-setup"));
        start_easytier(&home, args);
    } else if public_on {
        // 本机自己的虚拟局域网：用加密保存的网络名/密钥生成 easytier-lan.toml 并拉起 EasyTier
        println!("[虚拟局域网] 已启用，本机虚拟地址 {}", host_hint);
        start_easytier_lan(&home, args, &id);
    }

    // ---- 8) Windows：Win32 原生 QQ 风格窗口（纯 Win32 API，不依赖 Edge/Chrome/WebView2）----
    #[cfg(windows)]
    if !args.iter().any(|a| a == "--no-open")
        && !args.iter().any(|a| a == "--browser" || a == "--web")
    {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", ui_port)) {
            // 先初始化本机访问令牌（同一进程内的原生壳 http 客户端需要它给请求加头）
            let _ = fxqe_core::ui_server::ensure_api_token(&home);
            let id2 = id.clone();
            let home2 = home.clone();
            std::thread::spawn(move || {
                let _ = fxqe_core::ui_server::serve_listener(listener, id2, home2);
            });
            // 等界面服务把第一个请求接起来（最多 5 秒）
            for _ in 0..50 {
                let sa: std::net::SocketAddr = format!("127.0.0.1:{ui_port}").parse().unwrap_or_else(|_| std::net::SocketAddr::from(([127, 0, 0, 1], ui_port)));
                if std::net::TcpStream::connect_timeout(&sa, std::time::Duration::from_millis(150)).is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            gui_win::run_gui(ui_port, id.peer_id());
            return;
        }
        // 端口绑不上就走下面的普通服务（会打印错误）
    }

    if let Err(e) = fxqe_core::ui_server::serve(ui_port, id, home) {
        #[cfg(windows)]
        if gui_mode { gui_win::alert(&format!("界面启动失败：{e}\n请检查端口 {ui_port} 是否被占用，或换 --port 启动。")); }
        eprintln!("界面启动失败：{e}");
        std::process::exit(1);
    }
}

/// Windows 原生窗口的口令流程：已有身份 → 询问口令并校验；首次启动 → 设置两次口令并确认。
#[cfg(windows)]
fn gui_password_flow(home: &PathBuf, has_keystore: bool) -> String {
    let mut attempts = 0u32;
    loop {
        if has_keystore {
            let Some(p) = gui_win::ask_password("FXQE 启动验证", "请输入启动口令（加密本机私钥的密码）") else {
                std::process::exit(0);
            };
            if p.is_empty() {
                gui_win::alert("口令不能为空，请重新输入。");
                continue;
            }
            if Identity::load_encrypted(home, &p).is_ok() {
                return p;
            }
            attempts += 1;
            if attempts >= 5 {
                gui_win::alert("口令连续错误 5 次，已退出。忘记口令无法恢复私钥。");
                std::process::exit(1);
            }
            gui_win::alert("口令错误，请重试。");
        } else {
            let Some(p) = gui_win::ask_password("FXQE 首次启动", "请设置启动口令（至少 4 位，用于加密本机私钥，请务必牢记）") else {
                std::process::exit(0);
            };
            if p.len() < 4 {
                gui_win::alert("口令至少 4 位，请重新设置。");
                continue;
            }
            let Some(p2) = gui_win::ask_password("确认启动口令", "请再输入一次启动口令") else {
                std::process::exit(0);
            };
            if p != p2 {
                gui_win::alert("两次输入的口令不一致，请重新设置。");
                continue;
            }
            return p;
        }
    }
}

/// EasyTier 可执行文件定位：优先 --bin；其次找安装目录里内置的 easytier（easytier/、easytier-windows/、easytier-linux/）；最后才是 PATH
fn easytier_bin(args: &[String]) -> String {
    if let Some(b) = arg_value(args, "--bin") {
        return b;
    }
    let exe_name = if cfg!(windows) { "easytier-core.exe" } else { "easytier-core" };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [
                dir.join("easytier").join(exe_name),
                dir.join("easytier-windows").join(exe_name),
                dir.join("easytier-linux").join(exe_name),
                dir.join("bin").join("easytier-windows").join(exe_name),
                dir.join("bin").join("easytier-linux").join(exe_name),
                dir.join(exe_name),
            ] {
                if cand.exists() {
                    return cand.to_string_lossy().to_string();
                }
            }
        }
    }
    "easytier-core".into()
}

fn easytier_dir(bin: &str, home: &std::path::Path) -> std::path::PathBuf {
    std::path::Path::new(bin)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| home.to_path_buf())
}

fn pick_port(start: u16, span: u16) -> u16 {
    for p in start..start.saturating_add(span) {
        if TcpListener::bind(("127.0.0.1", p)).is_ok() {
            return p;
        }
    }
    start
}

fn random_password() -> String {
    const CHARS: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut out = String::new();
    for _ in 0..18 {
        let i = (rand::random::<u32>() as usize) % CHARS.len();
        out.push(CHARS[i] as char);
    }
    out
}

fn interactive_password() -> String {
    use std::io::Write as _;
    eprint!("请输入口令：");
    std::io::stderr().flush().ok();
    let mut buf = String::new();
    if std::io::stdin().read_line(&mut buf).is_ok() {
        let p = buf.trim().to_string();
        if !p.is_empty() {
            return p;
        }
    }
    eprintln!("没读到口令。用 FXQE_PASSWORD 环境变量或 --password 指定。");
    std::process::exit(2);
}

fn local_ip() -> Option<String> {
    // 不真的发包：连接到公网地址只为让系统挑一张出口网卡
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("223.5.5.5:53").ok()?;
    let addr = sock.local_addr().ok()?;
    match addr.ip() {
        std::net::IpAddr::V4(v4) if !v4.is_loopback() => Some(v4.to_string()),
        _ => None,
    }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let cmd = ("cmd", vec!["/C", "start", "", url]);
    #[cfg(target_os = "macos")]
    let cmd = ("open", vec![url]);
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = ("xdg-open", vec![url]);

    #[cfg(any(target_os = "windows", target_os = "macos", unix))]
    {
        let (bin, args) = cmd;
        let _ = std::process::Command::new(bin)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

/// 拉起 EasyTier。TUN 设备需要 root/管理员，没权限时先尝试提权而不是直接报错退出。
/// 启动前配置 EasyTier 参数并保存到本地 easytier.toml（交互式，回车用默认值）
fn et_setup_wizard(home: &std::path::Path, force: bool) {
    let cfg_path = home.join("easytier.toml");
    if cfg_path.exists() && !force {
        return;
    }
    use std::io::{IsTerminal, Write};
    let store = Store::open(&db_path()).ok();
    let def_net = store.as_ref().and_then(|s| s.config_get("network_name")).unwrap_or_else(|| "fxqe-default".into());
    let def_sec = store.as_ref().and_then(|s| s.config_get("network_secret")).unwrap_or_else(|| "fxqe-secret".into());
    let mut inst = "fxqe".to_string();
    let mut network = def_net;
    let mut secret = def_sec;
    let mut ipv4: Option<String> = None;
    let mut listeners = "tcp://0.0.0.0:11010,udp://0.0.0.0:11010".to_string();
    let mut peers_mode = "online".to_string(); // online=实测在线公共节点优先；all=全部内置+自填；none=不配公共节点
    let mut extra_peers = String::new();
    let mut hostname = Some("fxqe".to_string());

    if std::io::stdin().is_terminal() && std::env::var("FXQE_ET_SETUP_NONINTERACTIVE").is_err() {
        println!("\n=== FXQE · 启动前配置 EasyTier（直接回车用默认值） ===");
        let mut ask = |label: &str, def: &str| -> String {
            print!("{label} [默认 {def}]: ");
            let _ = std::io::stdout().flush();
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
            let t = line.trim().to_string();
            if t.is_empty() { def.to_string() } else { t }
        };
        inst = ask("实例名 inst_name", &inst);
        network = ask("网络名 network_name（双方需一致）", &network);
        secret = ask("网络密钥 network_secret（双方需一致）", &secret);
        let ip = ask("虚拟 IPv4，例如 10.126.126.1（留空 = DHCP 自动分配）", "");
        ipv4 = if ip.is_empty() { None } else { Some(ip) };
        listeners = ask("监听地址，逗号分隔", &listeners);
        peers_mode = ask("公共节点模式 online(只写实测在线) / all(全部内置) / none(不用)", &peers_mode);
        extra_peers = ask("自建/额外节点（逗号分隔，可留空）", "");
        let hn = ask("主机名 hostname", "fxqe");
        hostname = if hn.is_empty() { None } else { Some(hn) };
    } else {
        if let Some(ip) = arg_value_home_hint("--ip") {
            ipv4 = Some(ip);
        }
    }

    let mut peers: Vec<String> = Vec::new();
    match peers_mode.trim() {
        "all" => {
            peers.extend(PUBLIC_NODES.iter().map(|n| n.url.to_string()));
        }
        "none" => {}
        _ => {
            // 先尝试短暂探测在线节点；一个都测不到时退回内置清单，避免配置为空
            let _ = fxqe_core::easytier::refresh_online(home, 900);
            let cached = fxqe_core::easytier::cached_online_peers(home, 24 * 3600);
            if !cached.is_empty() { peers.extend(cached); }
            else { peers.extend(PUBLIC_NODES.iter().map(|n| n.url.to_string())); }
        }
    }
    for p in extra_peers.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()) {
        peers.push(p);
    }
    // 用户自己维护的节点清单（peers.txt）
    peers.extend(fxqe_core::easytier::merged_peers(home, &[]));
    let mut seen = std::collections::HashSet::new();
    peers.retain(|p| seen.insert(p.clone()));

    let cfg = EtConfig {
        inst_name: inst.clone(),
        network: network.clone(),
        network_secret: secret.clone(),
        ipv4: ipv4.clone(),
        dhcp: ipv4.is_none(),
        listeners: listeners.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
        peers,
        hostname,
        flags: fxqe_core::easytier::EtFlags::default(),
    };
    match cfg.write(&cfg_path) {
        Ok(_) => {
            if let Ok(st) = Store::open(&db_path()) {
                st.config_set("network_name", &network).ok();
                st.config_set("network_secret", &secret).ok();
                st.config_set("et_configured", &format!("{}", fxqe_core::now())).ok();
            }
            println!("已保存 EasyTier 配置到 {}", cfg_path.display());
            println!("  实例={inst} 网络={network} 密钥={} IP={} 监听={} 节点={} 个",
                if secret.is_empty() { "(空)" } else { "******" },
                ipv4.clone().unwrap_or_else(|| "DHCP".into()),
                listeners,
                cfg.peers.len());
        }
        Err(e) => println!("保存 EasyTier 配置失败：{e}"),
    }
}

/// fxqe update [--check] [--force]：检查并替换新版本（--check 只看不装，--force 同版本也重装修复）
fn cmd_update(args: &[String]) {
    let home = home();
    std::fs::create_dir_all(&home).ok();
    let Ok(store) = Store::open(&db_path()) else {
        eprintln!("错误：打不开数据库 {}（先运行一次 fxqe run 初始化）", db_path().display());
        std::process::exit(1);
    };
    let check_only = args.iter().any(|a| a == "--check");
    let force = args.iter().any(|a| a == "--force" || a == "--now");
    println!("当前版本：{}", fxqe_core::appupdate::current_tag());
    // 离线导入：fxqe update --file 下载好的 pc.zip（国内直连不通时最稳）
    if let Some(f) = arg_value(args, "--file") {
        let p = std::path::PathBuf::from(f.trim());
        println!("从本地安装包更新：{}", p.display());
        let unsafe_ok = args.iter().any(|a| a == "--force-unsafe");
        if unsafe_ok { println!("注意：--force-unsafe 表示不做哈希校验强制安装，仅在你确认包来源可信时使用。"); }
        match fxqe_core::appupdate::update_from_file(&store, &p, unsafe_ok) {
            Ok(msg) => {
                println!("{msg}");
                println!("提示：重启 FXQE 即可用上新版本。");
            }
            Err(e) => {
                eprintln!("本地包更新失败：{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    match fxqe_core::appupdate::fetch_release() {
        Ok(r) => {
            let newer = fxqe_core::appupdate::is_newer_than_current(&r.tag);
            println!("最新版本：{}（{}）", r.tag, if newer { "可更新" } else { "已是最新" });
            if !r.page.is_empty() { println!("发布页：{}", r.page); }
            if check_only {
                return;
            }
            if !newer && !force {
                println!("无需更新。想强制重装当前版本可加 --force。");
                return;
            }
        }
        Err(e) => {
            println!("检查更新失败：{e}");
            if check_only { return; }
            if !force {
                println!("网络不可用时也可以继续用当前版本。");
                return;
            }
        }
    }
    println!("开始下载并校验…");
    match fxqe_core::appupdate::update_now(&store, force) {
        Ok(msg) => {
            println!("{msg}");
            println!("提示：关掉 FXQE 再双击打开即可用上新版本（也可点界面上的“立即重启”）。");
        }
        Err(e) => {
            eprintln!("更新失败：{e}");
            std::process::exit(1);
        }
    }
}

/// fxqe autostart [status|on|off]：开机自启开关（Windows 注册表 Run / Linux autostart / macOS LaunchAgents）
fn cmd_autostart(args: &[String]) {
    let act = args.get(2).map(|s| s.as_str()).unwrap_or("status");
    match act {
        "on" | "enable" | "1" => match fxqe_core::appupdate::set_autostart(true) {
            Ok(m) => println!("{m}"),
            Err(e) => { eprintln!("设置失败：{e}"); std::process::exit(1); }
        },
        "off" | "disable" | "0" => match fxqe_core::appupdate::set_autostart(false) {
            Ok(m) => println!("{m}"),
            Err(e) => { eprintln!("设置失败：{e}"); std::process::exit(1); }
        },
        "status" | "" => {
            println!(
                "开机自启：{}（{}）",
                if fxqe_core::appupdate::autostart_enabled() { "已开启" } else { "未开启" },
                fxqe_core::appupdate::autostart_where()
            );
        }
        other => {
            eprintln!("未知参数：{other}");
            println!("用法：fxqe autostart on|off|status");
            std::process::exit(2);
        }
    }
}

fn arg_value_home_hint(k: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    arg_value(&args, k)
}

fn start_easytier(home: &std::path::Path, args: &[String]) {
    let bin = easytier_bin(args);
    let cfg = home.join("easytier.toml");
    let home2 = home.to_path_buf();
    let bin2 = bin.clone();
    let force_upd = args.iter().any(|a| a == "--et-update");
    // 后台线程：不阻塞主程序/界面
    std::thread::spawn(move || {
        // 1) 自动更新内置 EasyTier（失败不影响使用，继续用现有版本）
        let dir = easytier_dir(&bin2, &home2);
        match fxqe_core::easytier::update_easytier(&dir, force_upd) {
            Ok(msg) => println!("[EasyTier] {msg}"),
            Err(e) => println!("[EasyTier] 自动更新跳过：{e}"),
        }
        // 2) 实测公共节点，只把确认在线的写进配置
        let alive = fxqe_core::easytier::refresh_online(&home2, 1200);
        println!("[EasyTier] 公共节点在线探测：{alive} 个可达");
        if !cfg.exists() && alive > 0 {
            let (network, secret) = Store::open(&db_path())
                .ok()
                .map(|st| (st.config_get("network_name").unwrap_or_else(|| "fxqe-default".into()), st.config_get("network_secret").unwrap_or_else(|| "fxqe-secret".into())))
                .unwrap_or(("fxqe-default".into(), "fxqe-secret".into()));
            let c = fxqe_core::easytier::EtConfig {
                inst_name: "fxqe".into(),
                network,
                network_secret: secret,
                ipv4: None,
                dhcp: true,
                listeners: vec!["tcp://0.0.0.0:11010".into(), "udp://0.0.0.0:11010".into()],
                peers: fxqe_core::easytier::peers_for_config(&home2),
                hostname: Some("fxqe".into()),
                flags: fxqe_core::easytier::EtFlags::default(),
            };
            let _ = c.write(&home2.join("easytier.toml"));
        }
        // 3) 启动
        if !cfg.exists() {
            println!("还没生成 EasyTier 配置，先跑：fxqe et config");
            return;
        }
        let need_root = cfg_needs_tun();
        if need_root && !has_privilege() {
            println!("EasyTier 要建虚拟网卡，需要管理员权限，正在尝试提权…");
            if elevate(&bin2, &["-c", &cfg.to_string_lossy()]) {
                return;
            }
            println!("提权没成功。可以手动用管理员终端运行：");
            println!("  {bin2} -c {}", cfg.display());
            return;
        }
        match std::process::Command::new(&bin2)
            .arg("-c")
            .arg(&cfg)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(_) => println!("EasyTier 已启动（{bin2}）"),
            Err(e) => println!("EasyTier 启动失败：{e}（没装的话先装一份）"),
        }
    });
}

/// 本机虚拟局域网：一次性生成「自己的 + 已加密保存的好友网络」多份 EasyTier 配置，
/// 用同一个 EasyTier 进程（多个 -c）同时组网；监听端口/网段各自独立，互不冲突。
fn start_easytier_lan(home: &std::path::Path, args: &[String], id: &Identity) {
    let bin = easytier_bin(args);
    let home2 = home.to_path_buf();
    let bin2 = bin.clone();
    let id2 = id.clone();
    let force_upd = args.iter().any(|a| a == "--et-update");
    std::thread::spawn(move || {
        let dir = easytier_dir(&bin2, &home2);
        match fxqe_core::easytier::update_easytier(&dir, force_upd) {
            Ok(msg) => println!("[EasyTier] {msg}"),
            Err(e) => println!("[EasyTier] 自动更新跳过：{e}"),
        }
        let Ok(db) = Store::open(&home2.join("fxqe.db")) else { return };
        let hostname = db.config_get("nickname").unwrap_or_else(|| "fxqe".into());
        // 重新实测在线公共节点后刷新节点列表（失败则保留离线缓存/内置清单），再一次性写全部网络配置
        let _ = fxqe_core::easytier::refresh_online(&home2, 1200);
        let Some(cfgs) = fxqe_core::lan::write_runtime_configs(&home2, &db, &id2, &hostname) else {
            println!("[虚拟局域网] 写配置失败（未设置或无法解封本机网络密钥）");
            return;
        };
        let net = fxqe_core::lan::own(&db, &id2).map(|o| o.name).unwrap_or_default();
        let net_count = cfgs.len();
        let mut cfg_args: Vec<String> = Vec::new();
        for c in &cfgs {
            cfg_args.push("-c".to_string());
            cfg_args.push(c.to_string_lossy().to_string());
        }
        let arg_refs: Vec<&str> = cfg_args.iter().map(|s| s.as_str()).collect();
        if cfg_needs_tun() && !has_privilege() {
            println!("[虚拟局域网] EasyTier 要建虚拟网卡，需要管理员权限，正在尝试提权…");
            if elevate(&bin2, &arg_refs) {
                // 提权进程读配置需要一点时间；读完自动清理含密钥的临时配置
                let home3 = home2.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(30));
                    fxqe_core::lan::cleanup_runtime_configs(&home3);
                });
                return;
            }
            println!("[虚拟局域网] 提权未成功，请用管理员终端运行：{bin2} -c {}", cfgs[0].display());
            fxqe_core::lan::cleanup_runtime_configs(&home2);
            return;
        }
        let mut cmd = std::process::Command::new(&bin2);
        for a in &arg_refs { cmd.arg(a); }
        match cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
            Ok(_) => {
                println!("[虚拟局域网] EasyTier 已启动（{}，同时组网 {} 个网络）", net, net_count);
                // EasyTier 启动时已读完配置：运行配置里的网络密钥不留明文，读完即删
                std::thread::sleep(std::time::Duration::from_secs(3));
                fxqe_core::lan::cleanup_runtime_configs(&home2);
            }
            Err(e) => {
                println!("[虚拟局域网] EasyTier 启动失败：{e}（未内置 easytier-core？）");
                fxqe_core::lan::cleanup_runtime_configs(&home2);
            }
        }
    });
}

fn cfg_needs_tun() -> bool {
    // 默认 EasyTier 建 TUN；除非显式关了
    true
}

fn has_privilege() -> bool {
    #[cfg(unix)]
    {
        // 能打开 TUN 就说明有权限
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/net/tun")
            .is_ok()
            || unsafe { libc_geteuid() } == 0
    }
    #[cfg(windows)]
    {
        // 简化判断：能以管理员身份写系统目录
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .open(r"C:\Windows\fxqe_priv_test.tmp")
            .map(|_| {
                let _ = std::fs::remove_file(r"C:\Windows\fxqe_priv_test.tmp");
                true
            })
            .unwrap_or(false)
    }
}

#[cfg(unix)]
extern "C" {
    #[link_name = "geteuid"]
    fn libc_geteuid() -> u32;
}

fn elevate(bin: &str, args: &[&str]) -> bool {
    #[cfg(target_os = "linux")]
    {
        // pkexec 会弹系统授权框；没有就退回 sudo -n（有免密才成功）
        let try_cmd = |prog: &str, extra: &[&str]| {
            let mut c = std::process::Command::new(prog);
            c.args(extra).arg(bin).args(args);
            c.status().map(|s| s.success()).unwrap_or(false)
        };
        if try_cmd("pkexec", &[]) {
            return true;
        }
        println!("（没装 pkexec，试试 sudo）");
        return try_cmd("sudo", &["-n"]);
    }
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "do shell script \"{} {}\" with administrator privileges",
            bin,
            args.join(" ")
        );
        return std::process::Command::new("osascript")
            .arg("-e")
            .arg(script)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    }
    #[cfg(target_os = "windows")]
    {
        // Start-Process -Verb RunAs 会弹 UAC
        let ps = format!(
            "Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs",
            bin,
            args.join("' , '")
        );
        return std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &ps])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    }
    #[allow(unreachable_code)]
    false
}

fn cmd_sync(args: &[String]) {
    let id = load_identity(args);
    let store = Store::open(&db_path()).or_die("db");
    let mut addrs = Vec::new();
    if let Some(a) = arg_value(args, "--addr") {
        addrs.push(a);
    }
    if addrs.is_empty() {
        addrs = sync::addresses_from_config(&store);
    }
    if addrs.is_empty() {
        println!("没有已知地址。先 `fxqe send --to ip:port` 或手动 `--addr`");
        return;
    }
    for o in sync::startup_sync(&id, &store, &addrs) {
        if o.skipped {
            println!("{} 跳过（预探不可达）", o.addr);
            continue;
        }
        println!(
            "{} ok={} peer={} rtt={}ms 群+{} 消息+{} 推送{} 页{} 冲突{} {}",
            o.addr,
            o.ok,
            o.peer_id,
            o.rtt_ms,
            o.groups_pulled,
            o.msgs_pulled,
            o.msgs_pushed,
            o.pages,
            o.conflicts,
            o.error.unwrap_or_default()
        );
    }
    println!(
        "EasyTier 本地端口 11010：{}",
        if sync::easytier_local_alive() { "在跑" } else { "未检测到" }
    );
}

fn cmd_status(args: &[String]) {
    let id = load_identity(args);
    let store = Store::open(&db_path()).or_die("db");
    println!("节点 ID : {}", id.peer_id());
    println!("数据目录 : {}", home().display());
    println!("消息总数 : {}", store.message_count());
    println!("待发送   : {}", store.pending_count());
    println!("联系人   :");
    for c in store.contacts().unwrap_or_default() {
        println!(
            "  {}  addr={}  最后在线={}",
            c.peer_id,
            c.addr.unwrap_or_default(),
            c.last_seen.unwrap_or(0)
        );
    }
    println!("群 :");
    for g in store.groups() {
        println!("  {} {} v{} mode={}", g.id, g.name.unwrap_or_default(), g.version, g.mode);
    }
    println!("EasyTier 公共节点清单：{} 个", PUBLIC_NODES.len());
}

fn cmd_revoke_msg(args: &[String]) {
    let id = load_identity(args);
    let to = arg_value(args, "--to").or_die("--to ip:port");
    let uuid = arg_value(args, "--uuid").or_die("--uuid 消息ID");
    let store = Store::open(&db_path()).or_die("db");
    let sender_public = id.public_hex();
    let _payload = format!("{uuid}|{sender_public}");
    let mut session = match link::dial(&to, &id) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("连接失败：{e}");
            std::process::exit(1);
        }
    };
    let frame_value = serde_json::json!({
        "t": "revoke",
        "p": {
            "uuid": uuid,
            "sender_public": id.public_hex(),
            "signature": hex::encode(id.sign(fxqe_core::crypto::sha256(format!("{}|{}", uuid, id.public_hex()).as_bytes()).as_slice()))
        },
        "ts": fxqe_core::now()
    });
    if let Err(e) = session.send_value(&frame_value) {
        eprintln!("发送撤回失败：{e}");
        std::process::exit(1);
    }
    match session.recv_value(10) {
        Ok(v) if v.get("t").and_then(|x| x.as_str()) == Some("revoke_ack") => {
            store.mark_revoked(&uuid).ok();
            store.log("info", "revoke_sent", &uuid);
            println!("撤回已确认：{uuid}");
        }
        Ok(v) => println!("对方响应：{v}"),
        Err(e) => eprintln!("未收到撤回回执：{e}"),
    }
}

fn cmd_group(args: &[String]) {
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("list");
    match sub {
        "create" => {
            let id = load_identity(args);
            let store = Store::open(&db_path()).or_die("db");
            let gid = arg_value(args, "--id").unwrap_or_else(|| "g1".into());
            let name = arg_value(args, "--name").unwrap_or_else(|| "新群".into());
            let mode = arg_value(args, "--mode").unwrap_or_else(|| "A".into());
            let version = store
                .groups()
                .into_iter()
                .find(|g| g.id == gid)
                .map(|g| g.version + 1)
                .unwrap_or(1);
            let existing: Vec<String> = store
                .groups()
                .into_iter()
                .filter(|g| g.id != gid)
                .filter_map(|g| serde_json::from_str::<fxqe_core::group::GroupMeta>(&g.meta_json).ok())
                .map(|m| m.number)
                .filter(|n| !n.is_empty())
                .collect();
            let number = arg_value(args, "--number").unwrap_or_else(|| {
                loop {
                    let n = (100_000_000u64 + (rand::random::<u32>() as u64 % 900_000_000u64)).to_string();
                    if !existing.contains(&n) {
                        break n;
                    }
                }
            });
            let meta = fxqe_core::group::GroupMeta {
                id: gid.clone(),
                name: name.clone(),
                owner: id.public_hex(),
                version,
                ts: fxqe_core::now(),
                mode: mode.clone(),
                admins: vec![],
                sensitive_words: vec![],
                revoke_clock: "member_delivery".into(),
                admin_editable: vec!["name".into(), "notice".into(), "rules".into()],
                notice: String::new(), rules: Default::default(), number: number.clone(),
            };
            let signature = id.sign_canonical(&meta);
            let meta_json = serde_json::to_string(&meta).unwrap_or_default();
            let signed = fxqe_core::group::SignedGroupMeta { meta: meta.clone(), signature: signature.clone() };
            println!("签名校验：{}", signed.verify());
            store
                .upsert_group(&fxqe_core::store::GroupRow {
                    id: gid.clone(),
                    name: Some(name.clone()),
                    owner_pub: meta.owner.clone(),
                    version,
                    ts: meta.ts,
                    mode: mode.clone(),
                    meta_json,
                    signature,
                })
                .ok();
            store.log("info", "group_create", &format!("{gid} v{version} mode{mode}"));
            println!("群已创建：{gid} {name} v{version} mode={mode} 群号={number}");
        }
        "list" => {
            let id = load_identity(args);
            let store = Store::open(&db_path()).or_die("db");
            println!("本机 {} 的群：", id.peer_id());
            for g in store.groups() {
                println!("  {} {} v{} mode={} 成员{}人", g.id, g.name.unwrap_or_default(), g.version, g.mode, store.members(&g.id).len());
            }
            if store.groups().is_empty() {
                println!("  （空）");
            }
        }
        _ => println!("用法：fxqe group create --id g1 --name 群名 [--mode A|B] / fxqe group list"),
    }
}


fn cmd_contacts(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    let me = load_identity(args).peer_id();
    if let Some(peer) = arg_value(args, "--peer") {
        if let Some(name) = arg_value(args, "--name") {
            store.set_contact_name(&peer, &name);
            println!("已改备注：{peer} → {name}");
        }
    }
    println!("本机 {me} 的联系人：");
    for c in store.contacts().unwrap_or_default() {
        let unread = store.unread_count(&c.peer_id, &me);
        println!(
            "  {} {}  {}  未读 {}",
            &c.peer_id[..12.min(c.peer_id.len())],
            c.name.unwrap_or_else(|| "-".into()),
            c.addr.unwrap_or_else(|| "-".into()),
            unread
        );
    }
}

fn cmd_unread(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    let me = load_identity(args).peer_id();
    let mut total = 0;
    for c in store.contacts().unwrap_or_default() {
        let u = store.unread_count(&c.peer_id, &me);
        if u > 0 {
            println!("{} 未读 {}", &c.peer_id[..12.min(c.peer_id.len())], u);
            total += u;
        }
    }
    println!("合计未读：{total}");
}

fn cmd_search(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    let q = arg_value(args, "--q").unwrap_or_default();
    let conv = arg_value(args, "--conv");
    let hits = store.search(&q, conv.as_deref(), 30);
    println!("命中 {} 条：", hits.len());
    for h in hits {
        let text = serde_json::from_str::<fxqe_core::proto::MessageBody>(&h.body).map(|b| b.text).unwrap_or(h.body.clone());
        println!("  [{}] {} {}  {}", h.ts, &h.sender[..8.min(h.sender.len())], h.uuid, text);
    }
}

fn cmd_delete_one(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    let uuid = arg_value(args, "--uuid").or_die("--uuid");
    if store.delete_local(&uuid) {
        println!("已本地删除 {uuid}（不影响对方）");
    } else {
        println!("没有这条，或被撤回后不可删除");
    }
}

fn cmd_export(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    let conv = arg_value(args, "--conv").or_die("--conv");
    let json = args.iter().any(|a| a == "--json");
    let msgs = store.conv_messages(&conv, 100000);
    let path = home().join(format!("export-{}-{}.{}", conv, fxqe_core::now(), if json { "json" } else { "md" }));
    let mut out = String::new();
    if json {
        out.push_str(&serde_json::to_string_pretty(&msgs.iter().map(|m| {
            serde_json::json!({"ts": m.ts, "sender": m.sender, "uuid": m.uuid, "body": m.body})
        }).collect::<Vec<_>>()).unwrap_or_default());
    } else {
        out.push_str(&format!("# 会话 {conv}\n\n"));
        for m in &msgs {
            let text = serde_json::from_str::<fxqe_core::proto::MessageBody>(&m.body).map(|b| b.text).unwrap_or(m.body.clone());
            out.push_str(&format!("- **{}** `{}`\n  {}\n\n", m.sender, m.ts, text));
        }
    }
    std::fs::write(&path, out).ok();
    println!("已导出 {} 条 → {}", msgs.len(), path.display());
}

fn cmd_emoji(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    match args.get(2).map(|s| s.as_str()).unwrap_or("list") {
        "import" => {
            let path = arg_value(args, "--path").or_die("--path");
            let group = arg_value(args, "--group").unwrap_or_else(|| "默认".into());
            match fxqe_core::features::import_emoji(&home(), &store, std::path::Path::new(&path), &group) {
                Ok(h) => println!("已导入表情 {h}"),
                Err(e) => println!("导入失败：{e}"),
            }
        }
        "gc" => println!("清理失效记录 {} 条", store.emoji_gc()),
        _ => {
            for (h, p, g) in store.emojis() {
                println!("  {h}  [{g}]  {p}");
            }
        }
    }
}

fn cmd_backup(args: &[String]) {
    let id = load_identity(args);
    match fxqe_core::features::backup(&home(), &id, &password(args)) {
        Ok((p, size)) => println!("备份完成：{}（{} 字节）", p.display(), size),
        Err(e) => println!("备份失败：{e}"),
    }
}

fn cmd_restore(args: &[String]) {
    let file = arg_value(args, "--file").or_die("--file");
    match fxqe_core::features::restore(&home(), std::path::Path::new(&file), &password(args)) {
        Ok(peer) => println!("恢复完成，身份 {peer}。请重启 serve/ui"),
        Err(e) => println!("恢复失败：{e}"),
    }
}

fn cmd_retry(args: &[String]) {
    let id = load_identity(args);
    let store = Store::open(&db_path()).or_die("库");
    let (ok, fail) = fxqe_core::features::retry_once(&id, &store);
    println!("重试完成：成功 {ok} 条，失败 {fail} 条");
}

fn cmd_rank(args: &[String]) {
    let mut addrs = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--addr" {
            if let Some(a) = args.get(i + 1) {
                addrs.push(a.clone());
            }
        }
        i += 1;
    }
    if addrs.is_empty() {
        println!("用法：fxqe rank --addr a:1 --addr b:2");
        return;
    }
    for (addr, ms) in fxqe_core::features::rank_addrs(&addrs) {
        match ms {
            Some(v) => println!("  {:>6} ms  {addr}", v),
            None => println!("       不通  {addr}"),
        }
    }
}

fn cmd_clean(args: &[String]) {
    let days: i64 = arg_value(args, "--days").and_then(|v| v.parse().ok()).unwrap_or(30);
    let n = fxqe_core::features::clean_old_files(&home(), days);
    println!("清理 {n} 个超过 {days} 天的文件");
}

fn cmd_logs(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    match args.get(2).map(|s| s.as_str()).unwrap_or("export") {
        _ => match fxqe_core::features::export_logs(&store, &home()) {
            Ok((p, n)) => println!("已导出 {n} 条日志 → {}", p.display()),
            Err(e) => println!("导出失败：{e}"),
        },
    }
}

fn cmd_edit(args: &[String]) {
    let id = load_identity(args);
    let store = Store::open(&db_path()).or_die("库");
    let to = arg_value(args, "--to").or_die("--to ip:port");
    let uuid = arg_value(args, "--uuid").or_die("--uuid");
    let text = arg_value(args, "--text").or_die("--text");
    let base_seq = store.conv_cursor("edit") + 1;
    let mut s = match link::dial(&to, &id) {
        Ok(s) => s,
        Err(e) => {
            println!("连接失败：{e}");
            return;
        }
    };
    let conv = s.peer.peer_id.clone();
    let text = match fxqe_core::doubleratchet::encrypt_message(&store, &id, &conv, &text) {
        Some(t) => t,
        None => { println!("加密失败：缺少对方的密钥协商信息"); return; }
    };
    let msg = SignedMessage::create_with_uuid(&id, &uuid, "edit", &text, "text", base_seq);
    let v = serde_json::json!({"t": "edit", "p": msg, "ts": fxqe_core::now()});
    if s.send_value(&v).is_ok() {
        store.replace_body(&uuid, &text, &msg.signature);
        println!("已编辑 {uuid}");
    } else {
        println!("编辑发送失败");
    }
}

fn cmd_stats(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    let id = load_identity(args);
    let (m, f, g, c) = store.stats();
    println!("身份 {}", id.peer_id());
    println!("消息 {m} 条（文件 {f}）、群 {g} 个、联系人 {c} 个、待发 {}", store.pending_count());
}


fn cmd_flag(args: &[String], kind: &str) {
    let store = Store::open(&db_path()).or_die("库");
    let id = arg_value(args, "--conv").or_else(|| arg_value(args, "--peer")).or_die("--conv 或 --peer");
    if args.iter().any(|a| a == "--off") {
        fxqe_core::features::set_flag(&store, kind, &id, false);
        println!("已关闭 {kind}：{id}");
    } else {
        fxqe_core::features::set_flag(&store, kind, &id, true);
        println!("已开启 {kind}：{id}");
    }
}

fn cmd_draft(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    let conv = arg_value(args, "--conv").or_die("--conv");
    match arg_value(args, "--text") {
        Some(t) => {
            fxqe_core::features::save_draft(&store, &conv, &t);
            println!("草稿已保存（{} 字）", t.chars().count());
        }
        None => match fxqe_core::features::load_draft(&store, &conv) {
            Some(t) => println!("草稿：{t}"),
            None => println!("（无草稿）"),
        },
    }
}

fn cmd_clear(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    let conv = arg_value(args, "--conv").or_die("--conv");
    let n = match arg_value(args, "--before-days").and_then(|v| v.parse::<i64>().ok()) {
        Some(d) => store.purge_before(&conv, fxqe_core::now() - d * 86400),
        None => store.purge_conv(&conv),
    };
    store.log("warn", "conv_clear", &format!("{conv} 删除 {n} 条"));
    println!("已删除 {n} 条");
}

fn cmd_ttl(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    let conv = arg_value(args, "--conv").or_die("--conv");
    let days: i64 = arg_value(args, "--days").and_then(|v| v.parse().ok()).unwrap_or(0);
    fxqe_core::features::set_flag(&store, "ttl", &conv, days > 0);
    store.config_set(&format!("ttl:{conv}"), &days.to_string()).ok();
    let n = fxqe_core::features::sweep_ttl(&store, &conv);
    println!("定时销毁已设为 {days} 天，本次清理 {n} 条");
}

fn cmd_forward(args: &[String]) {
    let id = load_identity(args);
    let store = Store::open(&db_path()).or_die("库");
    let to = arg_value(args, "--to").or_die("--to ip:port");
    let uuid = arg_value(args, "--uuid").or_die("--uuid");
    let note = arg_value(args, "--text").unwrap_or_default();
    let text = store
        .search(&uuid, None, 1)
        .into_iter()
        .next()
        .map(|h| serde_json::from_str::<fxqe_core::proto::MessageBody>(&h.body).map(|b| b.text).unwrap_or(h.body))
        .unwrap_or_default();
    let body = if note.is_empty() { format!("[转发] {text}") } else { format!("[转发] {text}\n{note}") };
    let mut s = match link::dial(&to, &id) {
        Ok(s) => s,
        Err(e) => {
            println!("连接失败：{e}");
            return;
        }
    };
    let conv = s.peer.peer_id.clone();
    let seq = store.conv_cursor(&conv) + 1;
    let body = match fxqe_core::doubleratchet::encrypt_message(&store, &id, &conv, &body) {
        Some(t) => t,
        None => { println!("加密失败：缺少对方的密钥协商信息"); return; }
    };
    let msg = SignedMessage::create(&id, &conv, &body, "text", seq);
    if s.send_value(&frame("msg", serde_json::to_value(&msg).unwrap_or(serde_json::Value::Null))).is_ok() {
        store.insert_message(&msg.uuid, &conv, &msg.sender, &msg.sender_public, seq, "text",
            &serde_json::to_string(&msg.body).unwrap_or_default(), &msg.signature, MsgState::Sent.as_str()).ok();
        println!("已转发 {}", msg.uuid);
    } else {
        println!("转发失败");
    }
}

fn cmd_html(args: &[String]) {
    let store = Store::open(&db_path()).or_die("库");
    let conv = arg_value(args, "--conv").or_die("--conv");
    match fxqe_core::features::export_html(&store, &home(), &conv) {
        Ok((p, n)) => println!("已导出 {n} 条 → {}", p.display()),
        Err(e) => println!("导出失败：{e}"),
    }
}


fn parse_relay(v: &str) -> Option<bool> {
    match v {
        "yes" | "1" | "true" | "可" => Some(true),
        "no" | "0" | "false" | "不可" => Some(false),
        _ => None,
    }
}


fn cmd_heal(args: &[String]) {
    let home = home();
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("");
    match sub {
        "restore" => {
            let key = arg_value(args, "--url").or_else(|| arg_value(args, "--name")).or_die("--url 或 --name");
            let list = fxqe_core::health::restore(&home, &key);
            let n = list.iter().find(|n| n.url == key || n.name == key);
            match n {
                Some(n) => println!("已恢复：{} {} 启用={}", n.name, n.url, n.enabled),
                None => println!("清单里没有这条"),
            }
        }
        "prune" => {
            let (removed, left) = fxqe_core::nodes::prune_dead(&home);
            println!("已删除 {removed} 条确认死亡的节点，剩 {left} 条");
        }
        _ => {
            let timeout = arg_value(args, "--timeout").and_then(|v| v.parse().ok()).unwrap_or(1200u64);
            let dry = args.iter().any(|a| a == "--dry");
            println!("开始体检（{} 条，超时 {}ms{}）…\n", fxqe_core::nodes::load(&home).len(), timeout,
                if dry { "，只看不改" } else { "" });
            let rows = fxqe_core::health::sweep(&home, timeout, !dry);
            let mut up = 0;
            let mut dns = 0;
            let mut closed = 0;
            let mut unknown = 0;
            for r in &rows {
                let mark = match r.level.as_str() {
                    "up" => { up += 1; "✓ 通" }
                    "dns_dead" => { dns += 1; "✗ 域名死" }
                    "port_closed" => { closed += 1; "✗ 端口关" }
                    _ => { unknown += 1; "? 测不出" }
                };
                let rtt = r.rtt_ms.map(|x| format!("{x}ms")).unwrap_or_else(|| "-".into());
                println!("{:<12} {:<14} {:<46} {}", mark, rtt, r.url, r.hint);
            }
            println!("\n合计：可用 {up}，域名失效 {dns}，端口不通 {closed}，测不出 {unknown}，共 {}", rows.len());
            if !dry {
                let disabled: Vec<&fxqe_core::health::Row> = rows.iter().filter(|r| r.auto_disabled).collect();
                if disabled.is_empty() {
                    println!("没有节点被自动停用。");
                } else {
                    println!("\n已自动停用 {} 条（连续不可达）：", disabled.len());
                    for d in disabled {
                        println!("  {}  ← 恢复用：fxqe heal restore --url {}", d.url, d.url);
                    }
                }
            }
        }
    }
}

fn cmd_conflicts(args: &[String]) {
    let store = Store::open(&db_path()).or_die("db");
    let limit: i64 = arg_value(args, "--limit").and_then(|v| v.parse().ok()).unwrap_or(20);
    let rows = store.recent_conflicts(limit);
    if rows.is_empty() {
        println!("没有冲突记录：本机没遇到「同一条消息两端内容不同」的情况。");
        return;
    }
    println!("{:<3} {:<22} {:<10} {:<8} {}", "#", "会话", "胜负", "时间", "消息 ID");
    for (i, (uuid, conv, winner, _win_hlc, ts)) in rows.iter().enumerate() {
        let t = fxqe_core::time_stamp_of(*ts);
        println!("{:<3} {:<22} {:<10} {:<8} {}", i + 1, conv, if winner == "local" { "本地保留" } else { "对方的赢" }, t, uuid);
    }
    println!("\n说明：同一条消息（同 uuid）如果在两端被改成不同内容，按逻辑时钟新的覆盖旧的，覆盖动作记在这里，方便事后核对。");
}

fn cmd_key(args: &[String]) {
    let home = home();
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("inspect");
    match sub {
        "export" => {
            let id = load_identity(args);
            let file = arg_value(args, "--file").unwrap_or_else(|| home.join("fxqe-identity.qkey").display().to_string());
            let note = arg_value(args, "--note").unwrap_or_default();
            let pw = password(args);
            match id.export_backup(std::path::Path::new(&file), &pw, &note) {
                Ok(info) => {
                    println!("已导出加密备份：{file}");
                    println!("  节点 ID  : {}", info.peer_id);
                    println!("  指纹     : {}", info.fingerprint);
                    println!("  创建时间 : {}", fxqe_core::time_stamp_of(info.created_at));
                    println!("\n把「指纹」和文件一起存好；换设备用 fxqe key import 恢复，指纹必须一致。");
                    println!("文件里是加密私钥，没有密码解不开；但密码丢了就等于身份丢了，请另存。");
                }
                Err(e) => println!("导出失败：{e}"),
            }
        }
        "inspect" => {
            let file = arg_value(args, "--file").or_die("--file");
            match Identity::inspect_backup(std::path::Path::new(&file)) {
                Ok(info) => {
                    println!("这是一个 fxqe 身份备份（不含密码，未解密）");
                    println!("  节点 ID  : {}", info.peer_id);
                    println!("  指纹     : {}", info.fingerprint);
                    println!("  创建时间 : {}", fxqe_core::time_stamp_of(info.created_at));
                    if !info.note.is_empty() {
                        println!("  备注     : {}", info.note);
                    }
                }
                Err(e) => println!("读取失败：{e}"),
            }
        }
        "import" => {
            let file = arg_value(args, "--file").or_die("--file");
            let pw = arg_value(args, "--password").or_else(|| std::env::var("FXQE_PASSWORD").ok()).or_die("--password 是备份文件的密码");
            let new_pw = arg_value(args, "--new-password").unwrap_or_else(|| pw.clone());
            match Identity::import_backup(std::path::Path::new(&file), &pw) {
                Ok((id, info)) => match id.restore_to_home(&home, &new_pw) {
                    Ok(_) => {
                        println!("身份已恢复：{}", info.peer_id);
                        println!("  指纹 : {}", info.fingerprint);
                        println!("  旧 keystore 已改名为 identity.keystore.bak-*.json，没删。");
                        println!("  历史消息库 fxqe.db 没动，直接接着用。");
                    }
                    Err(e) => println!("写回失败：{e}"),
                },
                Err(e) => println!("恢复失败：{e}"),
            }
        }
        _ => println!("用法：fxqe key export|inspect|import …"),
    }
}

fn cmd_order(args: &[String]) {
    let store = Store::open(&db_path()).or_die("db");
    let conv = arg_value(args, "--conv").or_die("--conv");
    let rows = store.conv_messages_ordered(&conv, 200);
    if rows.is_empty() {
        println!("会话 {conv} 没有消息");
        return;
    }
    println!("按逻辑时钟排序（同一秒内的消息也不会乱）：");
    for (uuid, sender, body, _ts, hlc) in rows {
        let text: String = serde_json::from_str::<fxqe_core::proto::MessageBody>(&body)
            .map(|b| b.text)
            .unwrap_or(body);
        println!("{hlc}  {}  {:<12} {}", &sender[..8.min(sender.len())], "", truncate(&text, 60));
    }
}

fn truncate(s: &str, n: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= n { s.to_string() } else { format!("{}…", chars[..n].iter().collect::<String>()) }
}

fn cmd_nodes(args: &[String]) {
    let home = home();
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("list");
    match sub {
        "list" | "ls" => {
            let list = fxqe_core::nodes::load(&home);
            println!("{:<3} {:<14} {:<46} {:<14} {:<6} {:<4}", "#", "名称", "地址", "出处", "可中转", "启用");
            for (i, n) in list.iter().enumerate() {
                let relay = match n.relay {
                    Some(true) => "可",
                    Some(false) => "不可",
                    None => "待确认",
                };
                println!("{:<3} {:<14} {:<46} {:<14} {:<6} {:<4}",
                    i + 1, n.name, n.url, n.source, relay, if n.enabled { "是" } else { "否" });
            }
            println!("共 {} 条；可中转 {}，待确认 {}，不可 {}",
                list.len(),
                list.iter().filter(|n| n.relay == Some(true)).count(),
                list.iter().filter(|n| n.relay.is_none()).count(),
                list.iter().filter(|n| n.relay == Some(false)).count());
        }
        "add" => {
            let url = arg_value(args, "--url").or_die("--url");
            let name = arg_value(args, "--name").unwrap_or_default();
            let relay = arg_value(args, "--relay").map(|v| parse_relay(&v)).unwrap_or(None);
            match fxqe_core::nodes::add(&home, &url, &name, relay) {
                Ok(list) => println!("已加入，共 {} 条", list.len()),
                Err(e) => println!("加入失败：{e}"),
            }
        }
        "rm" | "remove" => {
            let key = arg_value(args, "--url").or_else(|| arg_value(args, "--name")).or_die("--url 或 --name");
            let list = fxqe_core::nodes::remove(&home, &key);
            println!("已删除，剩 {} 条", list.len());
        }
        "relay" => {
            let key = arg_value(args, "--url").or_else(|| arg_value(args, "--name")).or_die("--url");
            let v = arg_value(args, "--value").unwrap_or_else(|| "unknown".into());
            let list = fxqe_core::nodes::set_relay(&home, &key, parse_relay(&v));
            println!("已更新标记，剩 {} 条", list.len());
        }
        "enable" | "disable" => {
            let key = arg_value(args, "--url").or_else(|| arg_value(args, "--name")).or_die("--url");
            fxqe_core::nodes::set_enabled(&home, &key, sub == "enable");
            println!("已{}", if sub == "enable" { "启用" } else { "停用" });
        }
        "template" | "tpl" => {
            if args.iter().any(|a| a == "--list") {
                println!("{:<10} {:<20} {:<8} {:<6} {}", "模板", "名称", "协议", "可中转", "说明");
                for t in fxqe_core::nodes::templates() {
                    println!("{:<10} {:<20} {:<8} {:<6} {}",
                        t.id, t.title, t.scheme,
                        if t.relay { "是" } else { "否" }, t.hint);
                }
                println!("
用法：fxqe nodes template --id vps --host 203.0.113.10 --name 公司中转");
                return;
            }
            let tid = arg_value(args, "--id").unwrap_or_else(|| "vps".into());
            let host = arg_value(args, "--host").or_die("--host");
            let name = arg_value(args, "--name").unwrap_or_default();
            let port = arg_value(args, "--port").and_then(|v| v.parse().ok());
            match fxqe_core::nodes::apply_template(&home, &tid, &host, port, &name) {
                Ok(list) => {
                    println!("已按模板「{tid}」加入，共 {} 条", list.len());
                    if let Some(n) = list.last() {
                        println!("  {}  {}", n.url, if n.relay == Some(true) { "（可中转）" } else { "（仅直连）" });
                    }
                }
                Err(e) => println!("失败：{e}"),
            }
        }
        "paste" => {
            let text = match arg_value(args, "--file") {
                Some(f) => std::fs::read_to_string(&f).unwrap_or_default(),
                None => {
                    use std::io::Read;
                    let mut buf = String::new();
                    std::io::stdin().read_to_string(&mut buf).ok();
                    buf
                }
            };
            if text.trim().is_empty() {
                println!("没有内容。用 --file <文件>，或直接把文本管道进来");
                return;
            }
            let r = fxqe_core::nodes::import_lines(&home, &text);
            println!("导入完成：新增 {} 条，跳过重复 {} 条", r.added.len(), r.skipped.len());
            for a in &r.added { println!("  + {a}"); }
            for i in &r.issues { println!("  ! {i}"); }
            println!("共 {} 条；建议跑一次 `fxqe heal` 实测哪些真能用", fxqe_core::nodes::load(&home).len());
        }
        "probe" => {
            let timeout = arg_value(args, "--timeout").and_then(|v| v.parse().ok()).unwrap_or(1200);
            let rows = fxqe_core::nodes::probe_all(&home, timeout);
            let mut ok = 0;
            for r in &rows {
                let shown = match (r.scheme_tcp, r.rtt) {
                    (false, _) => "未判定（非 tcp）".to_string(),
                    (true, Some(ms)) => { ok += 1; format!("{ms} ms") }
                    (true, None) => "不可达".to_string(),
                };
                println!("{:<12} {:<46} {}", if r.scheme_tcp { "" } else { "" }, r.url, shown);
            }
            println!("tcp 可达 {ok} 个 / 共 {} 个", rows.len());
        }
        "validate" => {
            let issues = fxqe_core::nodes::validate(&home);
            if issues.is_empty() {
                println!("校验通过：格式、端口、去重都正常");
            } else {
                for i in issues {
                    println!("问题：{i}");
                }
            }
        }
        "export" => {
            let path = arg_value(args, "--file").unwrap_or_else(|| home.join("nodes-export.json").display().to_string());
            let list = fxqe_core::nodes::load(&home);
            std::fs::write(&path, serde_json::to_string_pretty(&list).unwrap_or_default()).ok();
            println!("已导出 {} 条 → {path}", list.len());
        }
        "import" => {
            let path = arg_value(args, "--file").or_die("--file");
            match std::fs::read_to_string(&path).ok().and_then(|raw| serde_json::from_str::<Vec<fxqe_core::nodes::NodeEntry>>(&raw).ok()) {
                Some(list) => {
                    let n = list.len();
                    fxqe_core::nodes::save(&home, &list).ok();
                    println!("已导入 {n} 条");
                }
                None => println!("导入失败：文件不是节点清单 JSON"),
            }
        }
        "reset" => {
            let list = fxqe_core::nodes::reset(&home);
            println!("已恢复内置种子，共 {} 条", list.len());
        }
        _ => println!("用法：fxqe nodes list|add|rm|relay|enable|disable|probe|validate|export|import|reset"),
    }
}

fn yesno(s: &str) -> bool {
    matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes" | "开" | "开启")
}

fn cmd_lan(args: &[String]) {
    let home = home();
    let id = load_identity(args);
    let st = Store::open(&db_path()).or_die("打开数据库失败");
    fxqe_core::lan::ensure_own(&st, &id);
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("status");
    match sub {
        "status" | "show" => {
            let v = fxqe_core::lan::public_view(&st, &id);
            println!("虚拟局域网：{}", v.get("name").and_then(|x| x.as_str()).unwrap_or("（未命名）"));
            println!("  开关：{}  网络：{}  本机虚拟 IP：{}:{}", if v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false) { "开" } else { "关" },
                v.get("network").and_then(|x| x.as_str()).unwrap_or(""), v.get("ip").and_then(|x| x.as_str()).unwrap_or(""), v.get("port").and_then(|x| x.as_u64()).unwrap_or(0));
            println!("  参数：{}", serde_json::to_string(v.get("params").unwrap_or(&serde_json::json!({}))).unwrap_or_default());
            if let Some(arr) = v.get("joined").and_then(|x| x.as_array()) {
                println!("  已加入的好友虚拟网（{} 个）：", arr.len());
                for j in arr {
                    println!("    {}  {}  {}", j.get("name").and_then(|x| x.as_str()).unwrap_or(""), j.get("ip").and_then(|x| x.as_str()).unwrap_or(""), j.get("network").and_then(|x| x.as_str()).unwrap_or(""));
                }
            }
        }
        "on" | "off" | "enable" | "disable" => {
            let on = sub == "on" || sub == "enable";
            match fxqe_core::lan::set_enabled(&st, on) {
                Ok(_) => println!("虚拟局域网已{}（重启 FXQE 后生效；默认不启用 UPnP/端口转发）", if on { "开启" } else { "关闭" }),
                Err(e) => println!("失败：{e}"),
            }
        }
        "rename" => {
            let name = args.get(3).cloned().unwrap_or_default();
            if name.trim().is_empty() { println!("用法：fxqe lan rename 新名称"); return; }
            match fxqe_core::lan::rename(&st, &name) {
                Ok(n) => println!("已改名为：{n}"),
                Err(e) => println!("失败：{e}"),
            }
        }
        "params" | "param" => {
            let mut obj = serde_json::Map::new();
            let mut i = 3;
            while i < args.len() {
                let k = args[i].trim_start_matches('-').to_string();
                let val = args.get(i + 1).cloned().unwrap_or_else(|| "on".into());
                match k.as_str() {
                    "p2p" | "p2p-only" | "udp" | "tcp" | "ipv6" | "upnp" | "latency" | "udp-broadcast" | "multi-thread" | "dns" | "private-mode" => {
                        let key = match k.as_str() { "latency" => "latency_first", "p2p-only" => "p2p_only", "udp-broadcast" => "udp_broadcast", "multi-thread" => "multi_thread", "private-mode" => "private_mode", _ => k.as_str() };
                        obj.insert(key.to_string(), serde_json::Value::Bool(yesno(&val)));
                        i += 2;
                    }
                    "protocol" | "mtu" => {
                        if k == "mtu" { obj.insert("mtu".into(), serde_json::Value::Number(val.parse::<u64>().unwrap_or(1380).into())); }
                        else { obj.insert("protocol".into(), serde_json::Value::String(val)); }
                        i += 2;
                    }
                    _ => { println!("未知参数 {k}"); return; }
                }
            }
            if obj.is_empty() { println!("当前参数：{}", serde_json::to_string(&fxqe_core::lan::params_view(&fxqe_core::lan::et_flags(&st))).unwrap_or_default()); return; }
            let v = serde_json::Value::Object(obj);
            match fxqe_core::lan::update_params_from_json(&st, &v) {
                Ok(f) => println!("参数已保存（重启 FXQE 后生效）：{}", serde_json::to_string(&fxqe_core::lan::params_view(&f)).unwrap_or_default()),
                Err(e) => println!("失败：{e}"),
            }
        }
        "setup" => {
            let name = arg_value(args, "--name").unwrap_or_else(|| "我的虚拟局域网".into());
            let secret = arg_value(args, "--secret").unwrap_or_else(fxqe_core::lan::generate_secret);
            match fxqe_core::lan::setup_own(&st, &id, &name, &secret) {
                Ok(o) => println!("已保存虚拟局域网：{}  虚拟 IP {}  监听端口 {}", o.name, o.ip, o.port),
                Err(e) => println!("失败：{e}"),
            }
        }
        _ => println!("用法：fxqe lan status|on|off|rename <名称>|setup --name 名称 [--secret 密钥]|params ..."),
    }
}

fn cmd_game(args: &[String]) {
    let home = home();
    let id = load_identity(args);
    let st = Store::open(&db_path()).or_die("打开数据库失败");
    fxqe_core::lan::ensure_own(&st, &id);
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("status");
    match sub {
        "status" | "show" => {
            let v = fxqe_core::gamelan::public_view(&st, &id, false);
            println!("联机状态：{}", if v.get("active").and_then(|x| x.as_bool()).unwrap_or(false) { "一起玩游戏（已开启）" } else { "未开启" });
            println!("本机播报服务（UDP {}）：{}", fxqe_core::gamelan::GAME_UDP_PORT, serde_json::to_string(v.get("my_servers").unwrap_or(&serde_json::json!([]))).unwrap_or_default());
            println!("上次扫描到的好友开服：{}", serde_json::to_string(v.get("servers").unwrap_or(&serde_json::json!([]))).unwrap_or_default());
        }
        "scan" => {
            let started = std::time::Instant::now();
            let v = fxqe_core::gamelan::public_view(&st, &id, true);
            let list = v.get("servers").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            println!("扫描了 {} 个虚拟网候选地址，耗时 {} ms，发现 {} 个开服：", v.get("candidates").and_then(|x| x.as_u64()).unwrap_or(0), started.elapsed().as_millis(), list.len());
            for s in list {
                println!("  {}  {}  {}:{}  [{}]", s.get("peer_name").and_then(|x| x.as_str()).unwrap_or("好友"), s.get("game").and_then(|x| x.as_str()).unwrap_or(""), s.get("ip").and_then(|x| x.as_str()).unwrap_or(""), s.get("port").and_then(|x| x.as_u64()).unwrap_or(0), s.get("proto").and_then(|x| x.as_str()).unwrap_or(""));
            }
            if v.get("candidates").and_then(|x| x.as_u64()).unwrap_or(0) == 0 {
                println!("提示：先加好友并确认双方虚拟网已启用（第 1 次开虚拟网需重启 FXQE），再点 `fxqe game start <好友ID>`。");
            }
        }
        "start" => {
            let key = args.get(3).cloned().unwrap_or_default();
            let contacts = st.contacts().unwrap_or_default();
            let c = contacts.iter().find(|c| c.peer_id == key || c.peer_id.starts_with(&key) || c.name.as_deref() == Some(key.as_str()));
            let Some(c) = c else { println!("找不到好友 {key}（先加好友，或填 32 位网络 ID / 前缀）"); return; };
            if !fxqe_core::lan::enabled(&st) {
                let _ = fxqe_core::lan::set_enabled(&st, true);
                println!("虚拟局域网此前关闭，已重新开启；请重启 FXQE 让 EasyTier 组网生效。");
            }
            fxqe_core::gamelan::set_active(&st, true, &c.peer_id).or_die("保存联机状态失败");
            if let Some(addr) = &c.addr {
                let me = id.clone();
                let a2 = addr.clone();
                let pid = c.peer_id.clone();
                if let Ok(mut sess) = fxqe_core::link::dial(&a2, &me) {
                    let _ = sess.send_value(&fxqe_core::proto::frame("game_invite", serde_json::json!({"peer": pid})));
                    match sess.recv_value(3) {
                        Ok(r) if r.get("p").and_then(|p| p.get("ok")).and_then(|x| x.as_bool()).unwrap_or(false) => println!("已通知好友 {} 进入联机模式", pid),
                        _ => println!("已进入联机模式，但没能收到好友确认（对方可能离线，稍后可再点一次）"),
                    }
                } else {
                    println!("已进入联机模式，但暂时连不上好友地址 {addr}（对方可能离线）");
                }
            } else {
                println!("已进入联机模式；该好友还没记录地址，等上线同步后自动可用");
            }
            println!("提示：默认不启用 UPnP/端口转发；对方开服后运行 `fxqe game scan` 查看。");
        }
        "stop" => {
            fxqe_core::gamelan::set_active(&st, false, "").ok();
            println!("已退出联机模式");
        }
        "add" | "register" => {
            let game = arg_value(args, "--game").unwrap_or_else(|| "自定义服务".into());
            let port = arg_value(args, "--port").and_then(|v| v.parse::<u16>().ok()).unwrap_or(0);
            let proto = arg_value(args, "--proto").unwrap_or_else(|| "tcp".into());
            let name = arg_value(args, "--name").unwrap_or_default();
            match fxqe_core::gamelan::register_server(&st, &game, port, &proto, &name) {
                Ok(list) => println!("已登记我开服（好友扫描可见）：{}", serde_json::to_string(&list).unwrap_or_default()),
                Err(e) => println!("失败：{e}"),
            }
        }
        "rm" | "remove" => {
            let port = arg_value(args, "--port").and_then(|v| v.parse::<u16>().ok()).unwrap_or(0);
            let proto = arg_value(args, "--proto").unwrap_or_else(|| "tcp".into());
            match fxqe_core::gamelan::remove_server(&st, port, &proto) {
                Ok(list) => println!("已移除，剩余：{}", serde_json::to_string(&list).unwrap_or_default()),
                Err(e) => println!("失败：{e}"),
            }
        }
        "list" => {
            let list = fxqe_core::gamelan::local_servers(&st);
            println!("本机当前可播报服务：");
            for s in list { println!("  {}  :{} [{}]{}", s.game, s.port, s.proto, if s.name.is_empty() { String::new() } else { format!(" {}", s.name) }); }
        }
        _ => println!("用法：fxqe game status|scan|start <好友ID>|stop|add --game 名称 --port 端口 --proto tcp|udp [--name 备注]|rm --port 端口|list"),
    }
    let _ = home;
}

fn cmd_revoke(args: &[String]) {
    let id = load_identity(args);
    let reason = arg_value(args, "--reason").unwrap_or_else(|| "用户主动作废".into());
    let stmt = id.revoke(&reason);
    let path = home().join("revocation.json");
    let mut f = std::fs::File::create(&path).or_die("写撤销声明失败");
    f.write_all(serde_json::to_string_pretty(&stmt).unwrap_or_default().as_bytes()).ok();
    println!("撤销声明已生成：{}", path.display());
    println!("校验：{}", fxqe_core::identity::verify_revocation(&stmt));
    println!("注意：分发后请立即销毁私钥文件。");
}
