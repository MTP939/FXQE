# FXQE · 开源去中心化聊天与联机工具

> [!TIP]
> **在线下载 / 安装 / 帮助**
> 🌐 下载安装页：**<https://mtp939.github.io/FXQE/>** ｜ 📥 已构建版本：**<https://github.com/MTP939/FXQE/releases/latest>** ｜ 📖 在线帮助：**<https://mtp939.github.io/FXQE/help.html>**
> 想直接下： [Windows/Linux 便携包](https://github.com/MTP939/FXQE/releases/download/b3.4.0/FXQE-b3.4.0-pc.zip) · [Android APK](https://github.com/MTP939/FXQE/releases/download/b3.4.0/FXQE-b3.4.0-arm64.apk) · [全套包](https://github.com/MTP939/FXQE/releases/download/b3.4.0/FXQE-b3.4.0-all.zip) · [源码包](https://github.com/MTP939/FXQE/releases/download/b3.4.0/FXQE-b3.4.0-src.zip)

[![Release](https://img.shields.io/badge/release-b3.4.0%20Beta-4ea1ff)](https://github.com/MTP939/FXQE/releases/tag/b3.4.0)
[![License](https://img.shields.io/badge/license-AGPL--3.0-33d69f)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20Android-9aa7b4)](#下载与安装)
[![下载页](https://img.shields.io/badge/%E4%B8%8B%E8%BD%BD%E5%AE%89%E8%A3%85%E9%A1%B5-mtp939.github.io%2FFXQE-ffb454)](https://mtp939.github.io/FXQE/)

> 纯 Rust 核心 · 端到端加密 · 内置 EasyTier 虚拟局域网 · QQ 风格界面 · Windows / Linux / Android 三端
>
> 版本 **b3.4.0（Beta 测试版）** · 许可证 **AGPL-3.0**（见 `LICENSE`）· 第三方组件见 `NOTICE.md`

> **b3.4.0（Beta）更新摘要**：这是一次**以安全整改为主**的 Beta 版本，版本展示由 `v` 改为 `b`（b = Beta 测试版）。① 去掉加密失败静默降级明文，单聊/群聊入站强制校验密文头与 AEAD；② 本机界面接口加一次性访问令牌 + 同源 Origin 校验 + 敏感操作二次确认；③ 会话棘轮状态与明文缓存改为用本机私钥加密入库，旧版简易棘轮下线；④ 远控被控端默认关闭、邀请码一次性、默认仅观看；⑤ 数据库/私钥/令牌文件权限 0600，安全告警单独写入 `security.log`；⑥ 补安全专项测试；⑦ 如实写明前向保密边界、自研与集成边界和未完成项（详见第七节）。3.3.1 的聊天壁纸同步、字体自动拉取、大文件阈值/只预览、朋友圈等功能全部保留；启动开发者信息卡也保留。

FXQE 是一个去中心化的点对点聊天软件：不依赖中心账号服务器，身份是本机生成的密钥对（32 位网络 ID），好友之间直接加密通信；跨公网加好友依靠汇聚服务器或虚拟局域网地址自动推导，双方同时在线即可互发消息、传文件、语音/视频/看屏/摄像头、远控和一起玩游戏联机。

> 安全设计、威胁模型与漏洞报告方式详见 `SECURITY.md`。

---

## 下载与安装

> 图形化下载页：**https://mtp939.github.io/FXQE/** · 在线帮助手册：**https://mtp939.github.io/FXQE/help.html**

| 平台 | 文件 | 说明 |
| --- | --- | --- |
| Windows 11/10 x64 + Linux x64 | [FXQE-b3.4.0-pc.zip](https://github.com/MTP939/FXQE/releases/download/b3.4.0/FXQE-b3.4.0-pc.zip) | 便携版，解压后双击 `FXQE.exe` 即用（无安装器、无控制台）；含 Linux 版 `FXQE-linux-x64` 与内置 EasyTier |
| Android 8+ (arm64) | [FXQE-b3.4.0-arm64.apk](https://github.com/MTP939/FXQE/releases/download/b3.4.0/FXQE-b3.4.0-arm64.apk) | 纯原生界面，内置 EasyTier 无 TUN 模式 |
| 全套 | [FXQE-b3.4.0-all.zip](https://github.com/MTP939/FXQE/releases/download/b3.4.0/FXQE-b3.4.0-all.zip) | 使用说明 + APK + PC 包 + 源码包 |
| 源码 | [FXQE-b3.4.0-src.zip](https://github.com/MTP939/FXQE/releases/download/b3.4.0/FXQE-b3.4.0-src.zip) | 纯净源码快照（等同于本仓库 `main` 分支） |
| 手册 | [help.html](https://mtp939.github.io/FXQE/help.html) · [manual.md](https://github.com/MTP939/FXQE/releases/download/b3.4.0/FXQE-b3.4.0-manual.md) | 完整使用说明 |

**安装要点（Windows）**：完整解压 → 保持 `FXQE.exe`、`easytier\`、`easytier-linux\`、`Start-FXQE.cmd` 同目录 → 双击 `FXQE.exe` → 5 秒开发者信息卡 → 设置启动口令 → 按向导配置 EasyTier（可跳过）。首次开虚拟局域网时 UAC 选“是”。便携包不含 FFmpeg（仅语音/视频/看屏/摄像头需要）。

---

## 一、功能总览

### 聊天与账号
- 本机身份：X448 + ML-DSA-87；启动口令（Argon2 派生）加密私钥，可用 Windows 图形弹窗 / 命令行 / 环境变量输入。
- 好友、群聊（群主/管理员/禁言/踢人/转让/拉好友进群）、群文件与文件夹共享、SOS 位置播报。
- 单聊完整版 Double Ratchet（前向保密）；群聊群密钥。
- **离线消息**：对方下线时消息先存本机，双方同时在线后自动同步。
- 话题线程、日历（本地日程）、富文本 Markdown、阅后即焚（按会话设置 TTL）、Matrix 联邦互联入口。
- 全局搜索（会话/消息关键词）、个人昵称与头像（头像同步为软件图标）、二维码加好友/加群。
- 一次性邀请码、无账号跨公网加好友（汇聚服务器 + 地址推导；也可双方各开虚拟局域网互相交换配置）。

### 虚拟局域网与一起玩游戏
- 每台电脑拥有**自己的** EasyTier 虚拟局域网；加好友后自动交换配置（用本机私钥加密保存，不存明文），启动时同时拉起「自己的网络 + 好友的网络」。
- 首次启动可选配置 EasyTier 参数；虚拟网面板可查看/改名/开关，并调节 **P2P、UDP/TCP 打洞、IPv6、协议（tcp/udp/ws/wss/quic）、MTU、UPnP、延迟优先、仅 P2P、UDP 广播中继** 等。
- **默认不启用 UPnP、不转发任何公网端口**，靠 EasyTier P2P/UDP 打洞或中继通信。
- **一起玩游戏**：点「一起玩」选好友即邀请双方进入同一虚拟局域网；对方开服后扫描发现其游戏地址（Minecraft、Terraria、CS、Palworld、Stardew Valley、Valheim、Rust 等常见端口自动识别，支持手动登记任意端口）。入口：网页顶栏「🎮 一起玩」/ Windows 原生虚拟网页面按钮 / Android「更多 → 联机与虚拟网」/ CLI `fxqe lan`、`fxqe game`。

### 音视频通话与远控
- 语音 / 视频 / 观看对方屏幕 / 查看对方摄像头：媒体流走 FXQE 已加密会话；本机 `ffmpeg` 采集，对方 `ffplay` **全屏播放**；可在设置里自定义采集/播放命令。
- 缺 FFmpeg 时立刻提示真实原因；`/api/call/status` 可查通话状态与最近错误。
- **内置远控（默认，应用内）**：联机前在应用内生成 6 位连接码 / 输入对方地址 + 6 位码；联机后整屏观看（Windows 无边框置顶全屏窗口，右上角「× 关闭 (Esc)」一次即退出并结束会话）；纯 Rust 抓屏 + 32×32 块 RGB565 增量帧（`rc_dfr` / `POST /api/remote/tiles`），支持鼠标/键盘/文字/剪贴板注入。不启动外部 RustDesk 窗口。
- **共享文件夹挂载到本地**：好友共享的文件夹可一键挂载为本地目录（Windows 自动 `subst` 盘符，如 `Z:\`），每 15 秒巡检、30 秒未同步自动同步；只读共享同步远端删除，可读写共享回传本地新增/改动，下载原子写入并校验大小。
- **官方 RustDesk 兼容（可选）**：内置远控已是默认且完整可用（6 位码、分块增量帧、键鼠注入、剪贴板、整屏观看、一次关闭）；如需与外部环境互通，可在 `remote_engine_mode=external` 下调用随包的 `rustdesk/rustdesk.exe`。

### 小程序（对标微信小程序能力）
- 微信小程序式能力：中心、添加/管理、沙箱权限、事件总线、本地存储、页面渲染。
- **WASM 高性能小程序**：支持 Rust / C / C++ 编译的 WASM 模块运行；内置可执行小程序执行前会给出谨慎运行提示与权限防护。
- 非 WASM 原生小程序需要显式确认风险后才可运行。

### 三端形态（3.3.1 起）
| 端 | 形态 | 说明 |
| --- | --- | --- |
| **Windows** | 原生 QQ 风格 GUI 窗口（便携版 `FXQE.exe`） | 双击即用、无控制台；设置/添加/修改/虚拟网/联机/通话/远控/群管理全部 GUI；网页版作为补齐搜索/小程序/日历/话题/Matrix 的同功能面板 |
| **Linux** | 网页版（`fxqe run` / `fxqe web`，默认自动打开浏览器）+ **全能 CLI** | 网页与 Windows 网页版同一套 UI；CLI 覆盖聊天/群/文件/通话/远控/节点/修复/虚拟网/联机/备份/导出等 |
| **Android** | **纯原生应用界面（已去掉 WebView/网页）** | 好友/群聊/节点三标签、加好友/扫码/群管理、文件、通话、远控、联机与虚拟网参数、安卓被控端（MediaProjection 录屏 + 无障碍输入）等 |
| Windows 网页版 | `http://127.0.0.1:8737/` | 与原生窗口同源，搜索/小程序/日历/话题/Matrix 等网页面板可直接使用 |

> 三端启动都会先显示 5 秒「软件开发者 / xhy / QQ3623149967@qq.com / QQ3623149967」信息卡；点「帮助」再显示一次并多一行「有问题请联系我 QQ」。

---

## 二、快速开始

### Windows（便携版）
1. 解压合并便携包，保持 `FXQE.exe`、`easytier\`、`easytier-linux\`、`Start-FXQE.cmd` 在同一目录。
2. 双击 `FXQE.exe`：首次用图形窗口设置启动口令（至少 6 位），以后每次输入口令进入。
3. 首次启动会引导设置 EasyTier 虚拟网参数（也可直接跳过，用默认值）。
4. 加好友：把「我的二维码 / 32 位网络 ID」给好友；可配合汇聚服务器或双方虚拟局域网。
5. 虚拟网/联机：左侧「虚拟网」→「一起玩游戏」/「扫描开服」/「虚拟网参数」。
6. 首次开启虚拟网/好友组网需**管理员权限创建虚拟网卡**，保存后重启 FXQE 生效。

> 便携包内不包含 FFmpeg；语音/视频/看屏/摄像头需要自行安装 FFmpeg（含 `ffmpeg.exe`、`ffplay.exe`）并加入 PATH，或在设置里填写自定义命令。

### Linux（网页版 + CLI）
```bash
# 网页版（与 Windows 网页同款界面）
./FXQE-linux-x64 run --port 8737
# 或 fxqe web

# 常用 CLI（全部子命令见 fxqe help）
fxqe init                         # 初始化身份
fxqe id                           # 查看我的网络 ID / 二维码
fxqe add <ID> [地址]               # 加好友
fxqe send <好友> "你好"            # 发消息
fxqe contacts / groups / status   # 联系人 / 群 / 状态
fxqe lan status|on|off|rename 新名|params --p2p on --udp on --ipv6 on --protocol tcp --mtu 1380
fxqe game status|scan|start <好友>|stop|add --game Minecraft --port 25565 --proto tcp|rm --port 25565
fxqe call --to <ip:端口> --media audio|video|screen|camera
fxqe remote <好友> | rustdesk status | nodes / heal
fxqe doc --out 使用说明.html
```
> CLI 与网页版共用同一核心库；`fxqe web` 等价于 `fxqe run`，网页端功能与 Windows 网页版一致。

### Android
- 安装 `FXQE-b3.4.0-arm64.apk`（arm64-v8a，Android 8+；内置 `libfxqe.so` 与 EasyTier arm64 可执行文件）。
- 启动：开发者信息卡 5 秒 → 首次设置启动密码/之后输入密码 → 原生主界面。
- 内置 EasyTier 启动时自动拉起（无 TUN 模式），首次启动同时配置启动密码与 EasyTier 参数。
- 「更多」菜单包含：联机与虚拟网、扫码/加好友/加群、群管理/成员/拉好友、节点、文件库、语音/视频/看屏/摄像头、通话设置、远控邀请/连接、文件夹共享、一次性邀请码、**安卓被控：开始/停止共享本机屏幕**、昵称、汇聚、同步、帮助。
- 安卓没有 WebView 网页界面，所有功能走原生控件。

---

## 三、从源码构建

环境：Rust stable（`cargo`）、C 编译器（Linux `gcc` / Windows `x86_64-w64-mingw32-gcc` 或 MSVC）。

```bash
# Linux 本机
cargo build --release -p fxqe
# 产物：target/release/fxqe

# Windows（Linux 下交叉编译 GNU 目标）
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
cargo build --release -p fxqe --target x86_64-pc-windows-gnu
# 产物：target/x86_64-pc-windows-gnu/release/fxqe.exe

# 核心测试（ML-DSA 密钥加载需要大栈）
RUST_MIN_STACK=33554432 cargo test -p fxqe-core

# Android（需 Android SDK、NDK、JDK 17；脚本会按需下载 ZXing 与 EasyTier arm64）
bash packaging/android/build-apk.sh
# 产物：dist/android/FXQE-b3.4.0-arm64.apk
```

> 源码包/仓库不含 `target/`、`dist/`、APK、exe、EasyTier 二进制、数据库与身份私钥；运行 `cargo test` 或构建脚本时按需下载依赖。

---

## 四、目录结构

```
p2p-im/
├─ Cargo.toml / Cargo.lock           工作区（crates/core、apps/cli、apps/android/rust）
├─ crates/core/                      核心库（所有平台共用）
│  ├─ src/main.rs                    启动入口/CLI 主流程（run/web/ui 等）
│  ├─ src/easytier.rs                EasyTier v2.6 配置生成与 EtFlags（默认不转发）
│  ├─ src/lan.rs                     虚拟局域网（自有网络 + 加密保存的好友网络 + 参数）
│  ├─ src/gamelan.rs                 一起玩游戏/开服发现（UDP 25788 播报 + 端口扫描）
│  ├─ src/call.rs                    语音/视频/看屏/摄像头（ffmpeg/ffplay 全屏）
│  ├─ src/sync.rs / link.rs / proto.rs / ratchet.rs / simplex.rs   加密会话与同步帧
│  ├─ src/group_rules.rs             多语言自然语言群规则解析与拦截
│  ├─ src/miniapp* / wasm*           小程序与 WASM 沙箱
│  ├─ src/rd/                        RustDesk 协议/抓屏/输入/连续帧移植子集
│  ├─ src/rdengine.rs / remote.rs    远控引擎切换与权限
│  ├─ src/ui_server.rs               本机界面 HTTP API（127.0.0.1:8737）
│  └─ src/ui.html                    QQ 风格网页界面（单文件，内嵌帮助手册）
├─ apps/cli/                         命令行 + Windows 原生 GUI
│  ├─ src/main.rs                    全部 CLI 命令
│  ├─ src/gui_win.rs                 Windows 原生 QQ 风格窗口（Win32 自绘）
│  └─ src/splash.rs / ...
├─ apps/android/                     安卓原生壳（Java + JNI）
│  ├─ java/top/fxqe/app/MainActivity.java
│  ├─ AndroidManifest.xml / res/
│  └─ rust/                          Android JNI 与 nativeStart
├─ packaging/                        各平台打包脚本（android/windows/macos/ios/harmony）
├─ docs/                             使用说明.md / 使用说明.html
├─ site/                             文档站源码（下载安装页 index.html + 帮助 help.html），发布到 gh-pages 分支
├─ examples/                         小程序示例（WASM/C/C++/Rust）
├─ third_party/rustdesk-1.5.5/       RustDesk 1.5.5 原样源码（AGPL-3.0）
└─ .github/workflows/build-all.yml   桌面端 CI 构建
```

---

## 五、数据与隐私

- 默认数据目录：`~/.fxqe`（Windows `%USERPROFILE%\.fxqe`；便携版可用启动脚本指定到程序目录 `data`）。
- 身份私钥用启动口令加密保存；密码不落盘。
- 界面服务只监听 `127.0.0.1:8737`（可用 `--port` 修改）；不要把该端口映射到公网。
- 虚拟网配置中好友网络密钥用本机私钥加密保存，界面不显示明文。
- 聊天记录存本机 SQLite（`fxqe.db`）；卸载/删除数据目录即不可恢复。

---

## 六、能力说明（b3.4.0 已实现）

- **三端能力同一水平线**：网页版、Windows 原生 QQ 风格窗口、Android 原生界面共用同一核心库与同一套 HTTP API。搜索、日历、话题线程、小程序（WASM 沙箱）、Matrix 联邦互通、语音/视频/看屏/摄像头、内置远控、共享文件夹挂载、虚拟局域网与一起玩游戏，三端都内置了原生入口。
  - Windows 原生窗口：左侧/「更多」菜单新增「🔍 全局搜索（原生）」「📅 日历日程（原生）」「🧩 小程序中心（原生）」「🧵 话题线程回复（原生）」「🌐 Matrix 联邦互通（原生）」，与完整功能面板（网页版）同源。
  - Android 原生界面：「更多」新增「🔍 全局搜索聊天记录」「📅 日历日程」「🧩 小程序（WASM 沙箱）」「🌐 Matrix 联邦互通」「🧵 话题线程（查看/回复话题）」「⬇ 通话工具：检查/一键安装 FFmpeg」。
  - 网页版：对应面板保持完整可视化操作（搜索结果点击跳转、日历月历、话题视图、小程序运行、Matrix 历史等）。
- **内置远控（默认）**：应用内 6 位码联机，纯 Rust 抓屏 + 32×32 块 RGB565 增量帧，鼠标/键盘/文字/剪贴板注入，联机后整屏观看，右上角「× 关闭 (Esc)」或 Esc 一次即退出并结束会话；不启动外部窗口。
- **通话工具无需手动装 FFmpeg**：优先复用系统 FFmpeg，其次自动查找程序同目录 `ffmpeg\`、数据目录 `ffmpeg\`；都没有时在「设置 → 一键安装 FFmpeg」或安卓「更多 → 通话工具」一键下载安装（BtbN 官方构建，Windows/Linux，自动解压到数据目录并优先使用）。摄像头/麦克风自动探测，可用 `FXQE_CAMERA` 或设置里的 `camera_capture` 指定。
- **虚拟局域网**：EasyTier 配置按 v2.6 schema（`[network_identity]` / `[[peer]]` / `[flags]`），核心单测与 Linux 本机实例验证通过；好友网络配置用本机私钥加密保存，默认关闭 UPnP、不转发公网端口。
- **安全设计**：X448 + ML-DSA-87 身份签名、单聊完整版 Double Ratchet、群聊按名册包裹群密钥、Argon2id 口令保护私钥；本机界面只监听 `127.0.0.1`。详见 `SECURITY.md`。
- **平台与构建**：Windows 11/10 x64 便携版（`FXQE.exe`）、Linux x64（网页版 + 全套 CLI）、Android 8+ arm64 原生应用；`.github/workflows/build-all.yml` 会在 Windows / Linux / macOS 三个平台自动构建桌面端产物。

---

## 七、安全整改与如实边界（b3.4.0 Beta）

> **版本号说明**：从本版本起版本展示前缀由 `v` 改为 `b`，含义是 **Beta 测试版**（如 `b3.4.0`，GitHub 标签为 `b3.4.0`；Cargo 包内语义化版本仍为 `3.4.0`）。

**本次已落地的安全整改**

- **去掉明文降级**：单聊只发送完整版 Double Ratchet 密文（`qdr1:`），群聊只发送群密钥 AEAD 密文（`qe1:`）；缺少对方密钥协商信息或群密钥时直接报错终止发送，不再静默发明文。入站消息强制校验版本头与 AEAD/MAC，失败、明文、旧版 `qr1:` 一律丢弃并写入安全日志；伪造的 `qdr1:` 前缀不再能绕过加密。
- **下线旧简易棘轮**：`ratchet.rs`（69 行简单哈希棘轮）已删除，不再接受其密文；历史 `qr1:` 消息只显示「旧版加密消息已下线」占位。
- **棘轮状态与明文缓存加密落库**：root/发送链/接收链/skipped keys 用本机私钥派生密钥 + ChaCha20-Poly1305 封装为 `sealed1:` 后写入 SQLite（旧明文状态首次读取时自动迁移）；已解密明文缓存同样封装为 `ps1:`；棘轮读-改-写加进程级互斥锁。
- **本机界面接口鉴权**：每次启动生成一次性 128 位随机 `api_token`（写入 `<数据目录>/api_token`，Unix 权限 0600，并注入页面 meta）；所有非 GET 的 `/api/*` 必须带 `X-FXQE-Token`；带 `Origin` 的请求必须同源（`127.0.0.1/localhost/[::1]:<端口>`），`Sec-Fetch-Site: cross-site` 直接 403；远控、删好友、踢人、删文件、改设置等敏感操作额外要求 `X-FXQE-Confirm: 1`（网页端点击前弹出二次确认框）。Windows 原生壳与 Android 原生界面已同步携带令牌与确认头。
- **远控权限收紧**：被控端默认关闭（「设置 → 允许别人用远控邀请码控制本机」默认不勾选，关闭时拒绝一切远控请求并记录告警）；6 位邀请码与邀请凭证均为一次性（取码即作废，同一邀请只能建立一次会话）；新邀请默认只给「仅观看」，键鼠注入必须显式选择「可控制 / 一次性临时控制」，被控端按会话权限校验 `remote_input`。
- **文件权限与安全日志**：Unix 上 `fxqe.db`、`identity.keystore.json`、`api_token`、`security.log` 自动设为 0600；`warn/error` 及以上级别日志除写入事件表外，同时追加到 `<数据目录>/security.log`，与普通运行日志物理分离；`/api/status` 返回 `db_file_mode` 供界面提示。
- **安全专项测试**：新增篡改密文拒绝、明文/旧版密文拒绝、棘轮状态非明文、群密文篡改与 AAD 绑定、本机接口无令牌 401 / 跨站 Origin 403 / 敏感操作缺二次确认 428 / 带齐才 200、首页令牌注入、令牌文件权限等测试。

**前向保密边界（如实说明）**

- Double Ratchet 的消息密钥随用随弃，拿到某一时刻的链密钥推不出更早消息，满足会话内的前向保密。
- 但会话状态必须落盘才能支撑离线与乱序消息，目前用本机私钥加密保存在 `fxqe.db`。若攻击者同时拿到 `fxqe.db` 与你的启动口令（或已解锁进程的内存），仍可解开棘轮状态并解密之后的会话消息——这是「持久化会话」模型的固有权衡，不等同于 Signal 的「重启即丢链密钥」模型。

**自研与集成边界（如实说明）**

- **自研**：FXQE 核心（身份/签名封装、Double Ratchet、群密钥分发、P2P 连接与同步协议、文件/共享文件夹、朋友圈、界面与三端原生壳等）。
- **集成/复用（不是自研）**：虚拟局域网使用外部 **EasyTier** 可执行文件（按需拉起，不是 FXQE 自己实现的组网）；远控的抓屏/键鼠注入参考并移植了 **RustDesk 1.5.5**（AGPL-3.0，原样源码在 `third_party/rustdesk-1.5.5/`，边界见 `third_party/README.md`），并支持调用官方 RustDesk 内核；音视频采集/播放使用外部 **FFmpeg**；TLS 使用 **rustls**，签名使用 **ml-dsa**，AEAD 使用 **chacha20poly1305**，数据库使用 **rusqlite**。
- 第三方组件许可证与来源见 `NOTICE.md`。

**仍未完成 / 已知风险**

- `ml-dsa` 依赖仍为 `0.0.4`：本次构建环境离线且本地缓存没有更新版本，无法在本次发布中升级或替换。它用于身份与消息签名，属于早期版本、未经第三方安全审计；后续版本优先替换。
- 存量 `unwrap/expect` 数量仍多（主要在启动配置、界面辅助与旧 CLI 路径）；本次清理并收紧了加密/网络/入站路径的静默失败与明文降级，全量清理尚未完成。
- 架构层面：密码学逻辑集中在 `crypto` / `identity` / `doubleratchet` / `simplex` 模块，日志分级与安全告警单独落盘已完成；但「核心库与 UI/远控彻底解耦」「虚拟局域网改为可选插件」尚未实施，仅为后续路线。
- **未经第三方安全审计**。请把它当开源实验/Beta 项目使用，高敏感场景请先自行审计。
- 开发者启动信息卡（启动时显示 5 秒）按用户要求保留，不属于本次安全整改的删除范围。

---

## 八、文档

- 在线文档站（GitHub Pages）：https://mtp939.github.io/FXQE/ （下载安装页）· https://mtp939.github.io/FXQE/help.html （使用帮助）
- `site/`：文档站源码（`index.html` 下载安装页、`help.html` 使用帮助、`favicon.svg`），发布在 `gh-pages` 分支。
- `docs/使用说明.md`：完整文字版使用说明（29 节）。
- `docs/使用说明.html`：图文版手册（同时编译进程序，网页 `/help` 可看）。
- `third_party/README.md`：RustDesk 源码引入记录与边界说明。
- `SECURITY.md` / `NOTICE.md` / `CONTRIBUTING.md`。

---

软件开发者 **xhy** · QQ3623149967@qq.com · QQ3623149967 · 有问题请联系我 QQ
