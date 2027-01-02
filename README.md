# FXQE · 开源去中心化聊天与联机工具

> [!TIP]
> **在线下载 / 安装 / 帮助**
> 🌐 下载安装页：**<https://mtp939.github.io/FXQE/>** ｜ 📥 已构建版本：**<https://github.com/MTP939/FXQE/releases/latest>** ｜ 📖 在线帮助：**<https://mtp939.github.io/FXQE/help.html>**
> 想直接下： [Windows/Linux 便携包](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-pc.zip) · [Android APK](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-arm64.apk) · [仅 Windows 精简包 2.7 MB](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-win-x64.zip) · [仅 Linux 精简包 2.7 MB](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-linux-x64.zip) · [全套包](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-all.zip) · [源码包](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-src.zip)

[![Release](https://img.shields.io/badge/release-b3.7.2%20Beta-4ea1ff)](https://github.com/MTP939/FXQE/releases/tag/b3.7.2)
[![License](https://img.shields.io/badge/license-AGPL--3.0-33d69f)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20Android-9aa7b4)](#下载与安装)
[![下载页](https://img.shields.io/badge/%E4%B8%8B%E8%BD%BD%E5%AE%89%E8%A3%85%E9%A1%B5-mtp939.github.io%2FFXQE-ffb454)](https://mtp939.github.io/FXQE/)

> 纯 Rust 核心 · 端到端加密 · 内置 EasyTier 虚拟局域网 · QQ 风格界面 · Windows / Linux / Android 三端
>
> 版本 **b3.7.2（Beta 测试版）** · 许可证 **AGPL-3.0**（见 `LICENSE`）· 第三方组件见 `NOTICE.md`

> **b3.7.2（Beta）依赖全内置（2026-01-02）**：Windows 便携包不再需要联网装任何组件——`ffmpeg\ffmpeg.exe` + `ffmpeg\ffplay.exe`（语音/视频/摄像头通话）、`easytier\`（easytier-core.exe + wintun.dll + Packet.dll + WinDivert64.sys）、`rustdesk\rustdesk.exe`（内置 RustDesk 远控）全部随包，程序优先使用同目录组件；EasyTier 与 FFmpeg 的一键安装/更新改为「直连 + 国内镜像自动回退 + 无 curl 时 wget/PowerShell/certutil 兜底」，解包全部走内置纯 Rust 实现（不依赖 tar/unzip/powershell），因此在 Windows PE、精简系统、Wine 里也能装。`PE兼容\bcryptprimitives.dll` 仅供极老 Win7/精简 PE 手动启用。

> **b3.7.2（Beta）安全加固与三端实测（2026-01-02）**：
> ① **更新清单防替换**：发布目录里 `SHA256SUMS.txt` 现在带 **Ed25519 签名**（`SHA256SUMS.txt.sig`），程序内置发布公钥（`crates/core/assets/update_pubkey.hex`）并逐个源验签——**镜像站把整份清单连同哈希一起换掉也验不过**，验不过就换下一个源，全部不过则**拒绝更新**（`FXQE_UPDATE_INSECURE=1` 仅供自行编译调试）。
> ② **不再「取包里最大的可执行文件」**：本地包导入只认精确条目名 `FXQE.exe` / `FXQE-linux-x64`（允许一层子目录），名字对不上直接报「安装包里没有找到 …」并中止——**把恶意 exe 改名塞进包、重启后被自动拉起这条路已经堵死**。
> ③ **本地包没有可信清单就拒绝安装**：提示把官方 `SHA256SUMS.txt` 放到同目录（用内置公钥验签）或联网执行 `fxqe update`；确知风险才用 `fxqe update --file 包.zip --force-unsafe`。
> ④ **修掉一个真实缺陷**：CLI `fxqe send-file` 曾把会话写成 `"file"`，导致对方收到的文件只落盘、不进聊天（实测复现）；现在发送端按握手里的对方节点 ID 归档，接收端也把「对方视角的会话」归到发送者名下。
> ⑤ **三端实测**：Wine 6 下 Windows 版**原生窗口**完整渲染（中文正常）、Linux 网页版、以及 **Linux ↔ Wine(Windows 版) 跨端互测**：消息往返 RTT 76/111/198 ms，5 MB 文件 305 ms 送达（≈16.4 MB/s，SHA-256 校验一致）。
> ⑥ 版本号规则：**`b3.7` 前缀不动、末位每次发版递增**；本版 **b3.7.2**，核心测试 **133 项通过**。
>\n> **b3.7.2（Beta）Wine 实测与更新兜底（2026-01-02）**：① 在 Wine 6 + 中文字体下实际跑通了 Windows 端首次启动、口令/组网向导、主界面、`autostart on|off|status`（写 `HKCU\...\Run`）、`update --check` 与 `update --force`（下 2.6 MB 精简包 → 校验 → 替换 `fxqe.exe` → 旧版留 `fxqe.exe.old-<时间>`）；② 由此修掉两个真实缺陷：**没有 `curl` 时更新直接失败**（老 Win10 / Wine 会遇到）→ 现在自动回退 `wget` / `PowerShell Invoke-WebRequest` / `certutil`；**解包依赖系统 `tar`/`powershell`** → 现在改用**内置纯 Rust ZIP 解包**（支持 store/deflate，不调用任何外部工具）；③ 顺手修 `fxqe autostart status` 打印状态后又输出「用法」的问题；④ Wine 6 缺 `bcryptprimitives.dll`（Wine 8 起才有），在 Wine 里测试需自备兼容层，真实 Windows 11 无此问题。

> **b3.7.2（Beta）更新摘要（本轮补齐）**：① **国内可用的自动更新**：启动时后台检查版本（清单依次尝试 **jsDelivr → gh-proxy → ghproxy → raw.githubusercontent → Pages → Releases API**，安装包再去「直连 + 3 个镜像」里**测速选最快**，单源探测 8 秒、低速 60 秒自动换源）；② **只下精简更新包**：`FXQE-<版本>-win-x64.zip` / `-linux-x64.zip` 约 **2.6 MB**（不再是 49 MB 整包），按 `SHA256SUMS.txt` 校验后**直接替换旧的可执行文件**（旧版改名 `*.old-<时间>` 留备份）；③ **本地包兜底**：设置里「用本地安装包更新」或 `fxqe update --file 包.zip`，离线也能装；④ **开机自启**：设置里勾选或 `fxqe autostart on|off|status`（Windows `HKCU\...\Run` / Linux `~/.config/autostart` / macOS LaunchAgents）；⑤ 清单与校验和**按多源交叉回退**（某个 CDN 缓存了旧清单导致哈希对不上，会自动换下一个源再试，不会把旧包擦到新包上）；⑥ 核心测试 **133 项通过**，`FXQE_UPDATE_FEED` 可自定义更新源。
>
> **b3.7.2（Beta）前序摘要**：① **链路层认证**：握手 `Hello` 增加 ML-DSA-87 签名与 transcript 绑定（服务端绑定客户端 Hello 哈希），会话密钥盐包含双方 nonce 与 Hello 原文哈希；发消息/加好友/发文件/SOS 等路径拨号时校验期望 `peer_id`；② **帧计数器严格单调**：拒绝同会话重放/乱序；③ **命名如实**：单聊会话统一称「自研棘轮会话（FXQE DR v1）」，不再自称 Signal/Double Ratchet 兼容实现；④ **下载固定版本 + SHA-256**：EasyTier 固定 v2.6.4 并校验资产哈希，ZXing 3.5.3 校验 SHA-256，FFmpeg 下载同 release `checksums.sha256` 校验；⑤ 按用户要求 **EasyTier 启动默认开启保持不变**（该轮测试 125 项，现为 130 项）。

FXQE 是一个去中心化的点对点聊天软件：不依赖中心账号服务器，身份是本机生成的密钥对（32 位网络 ID），好友之间直接加密通信；跨公网加好友依靠汇聚服务器或虚拟局域网地址自动推导，双方同时在线即可互发消息、传文件、语音/视频/看屏/摄像头、远控和一起玩游戏联机。

> 安全设计、威胁模型与漏洞报告方式详见 `SECURITY.md`。

---

## b3.7.3（Beta）内置 HTTPS 更新 + 零外部依赖（2027-01-02）

- **不再依赖 curl / wget / PowerShell / certutil**：更新检查、清单下载、安装包下载全部走进程内 HTTPS（rustls + 编译进程序的根证书），Windows PE、精简系统、Wine、以及被卸载了 curl 的机器都能正常更新。
- **来源仍走国内镜像**：gh-proxy 反代 raw 优先 → ghproxy → jsDelivr 兜底 → raw → Pages → GitHub API，多源取最高版本，避免镜像缓存陈旧导致误判「已是最新」。
- **Linux/macOS 额外信任系统证书库**：企业代理、校园网关、杀毒软件做 TLS 检查时也能更新（Windows 侧只信 Mozilla 根，见下方限制）。
- **签名清单仍是硬门槛**：`SHA256SUMS.txt` + `SHA256SUMS.txt.sig`（Ed25519），任一源验签不过就换源，全部不过拒绝更新。
- 新增 `crates/core/src/net/https.rs`：自写的最小 HTTP/1.1 客户端（GET、跟随 3xx、chunked/Content-Length、流式写文件），附 4 项单测（普通下载、302、chunked、相对 Location）。
- 测试：`fxqe-core` **138 项通过**（新增 4 项网络层单测）。

## 下载与安装

> 图形化下载页：**https://mtp939.github.io/FXQE/** · 在线帮助手册：**https://mtp939.github.io/FXQE/help.html**

| 平台 | 文件 | 说明 |
| --- | --- | --- |
| Windows 11/10 x64 + Linux x64 | [FXQE-b3.7.2-pc.zip](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-pc.zip) | 便携版，解压后双击 `FXQE.exe` 即用（无安装器、无控制台）；含 Linux 版 `FXQE-linux-x64` 与内置 EasyTier |
| Android 8+ (arm64) | [FXQE-b3.7.2-arm64.apk](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-arm64.apk) | 纯原生界面，内置 EasyTier 无 TUN 模式 |
| 全套 | [FXQE-b3.7.2-all.zip](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-all.zip) | 使用说明 + APK + PC 包 + 源码包 |
| 自动更新精简包 | [FXQE-b3.7.2-win-x64.zip](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-win-x64.zip) · [FXQE-b3.7.2-linux-x64.zip](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-linux-x64.zip) | 只含一个可执行文件，约 2.6 MB；自动更新默认下它，也可手动解压覆盖或「用本地安装包更新」 |
| 源码 | [FXQE-b3.7.2-src.zip](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-src.zip) | 纯净源码快照（等同于本仓库 `main` 分支） |
| 手册 | [help.html](https://mtp939.github.io/FXQE/help.html) · [manual.md](https://github.com/MTP939/FXQE/releases/download/b3.7.2/FXQE-b3.7.2-manual.md) | 完整使用说明 |

**安装要点（Windows）**：完整解压 → 保持 `FXQE.exe`、`easytier\`、`easytier-linux\`、`Start-FXQE.cmd` 同目录 → 双击 `FXQE.exe` → 设置启动口令 → 按向导配置 EasyTier（首次配置后启动默认自动开启）。首次开虚拟局域网时 UAC 选“是”。便携包不含 FFmpeg（仅语音/视频/看屏/摄像头需要）。

---

## 一、功能总览

### 聊天与账号
- 本机身份：X448 + ML-DSA-87；启动口令（Argon2 派生）加密私钥，可用 Windows 图形弹窗 / 命令行 / 环境变量输入。
- 好友、群聊（群主/管理员/禁言/踢人/转让/拉好友进群）、群文件与文件夹共享、SOS 位置播报。
- 单聊自研棘轮会话（FXQE DR v1）（DH 棘轮 + 收发对称链 + 跳过密钥，设计借鉴 Double Ratchet 思路，**不是 Signal 协议兼容实现**：无 X3DH/预密钥，KDF 为 SHA-256 标签拼接）；群聊群密钥。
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
- **内置 RustDesk（FXQE 自己的 GUI，默认）**：联机前在应用内生成 6 位连接码 / 输入对方地址 + 6 位码；联机后整屏观看（Windows 无边框置顶全屏窗口，右上角「× 关闭 (Esc)」一次即退出并结束会话）；纯 Rust 抓屏 + 32×32 块 RGB565 增量帧（`rc_dfr` / `POST /api/remote/tiles`），支持鼠标/键盘/文字/剪贴板注入。不启动外部 RustDesk 窗口。
- **共享文件夹挂载到本地**：好友共享的文件夹可一键挂载为本地目录（Windows 自动 `subst` 盘符，如 `Z:\`），每 15 秒巡检、30 秒未同步自动同步；只读共享同步远端删除，可读写共享回传本地新增/改动，下载原子写入并校验大小。
- **官方 RustDesk 兼容（可选）**：内置 RustDesk（FXQE 自己的 GUI）已是默认且完整可用（6 位码、分块增量帧、键鼠注入、剪贴板、整屏观看、一次关闭）；如需与外部环境互通，可在 `remote_engine_mode=external` 下调用随包的 `rustdesk/rustdesk.exe`。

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

> 便携包**已内置 FFmpeg**（7.1 essentials 静态构建，含 `ffmpeg.exe`、`ffplay.exe`，GPL 授权），语音/视频/摄像头无需另装；程序优先用同目录 `ffmpeg\`，也可在设置里填自定义命令覆盖。Linux 包不含（依赖发行版库），`sudo apt install ffmpeg` 即可。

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
- 安装 `FXQE-b3.7.2-arm64.apk`（arm64-v8a，Android 8+；内置 `libfxqe.so` 与 EasyTier arm64 可执行文件）。
- 启动：首次设置启动密码/之后输入密码 → 原生主界面（启动不再显示开发者信息卡；「更多 → 帮助」里可打开）。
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
# 产物：dist/android/FXQE-b3.7.2-arm64.apk
```

> 源码包/仓库不含 `target/`、`dist/`、APK、exe、EasyTier 二进制、数据库与身份私钥；运行 `cargo test` 或构建脚本时按需下载依赖。

---

## 四、目录结构

```
p2p-im/
├─ Cargo.toml / Cargo.lock           工作区（crates/core、apps/cli、apps/android/rust）
├─ crates/core/                      核心库（所有平台共用）
│  ├─ src/crypto/                    密码学独立模块（便于审计）：mod.rs(AEAD/KDF/X448) + identity + doubleratchet + simplex
│  ├─ src/net/                       网络组件：link / proto / proxy / punch / relay / discovery / easytier
│  ├─ src/remote/                    远控模块：mod.rs(权限) + rd/(内置 RustDesk 抓屏/输入/协议/分块帧) + rdengine.rs
│  ├─ src/ui/                        界面模块：mod.rs(本机 HTTP API 127.0.0.1:8737) + ui.html(QQ 风格网页 GUI) + miniapp.rs
│  ├─ src/lan.rs                     虚拟局域网（自有网络 + 加密保存的好友网络 + 参数；设置可启停）
│  ├─ src/gamelan.rs                 一起玩游戏/开服发现（UDP 25788 播报 + 端口扫描）
│  ├─ src/call.rs                    语音/视频/看屏/摄像头（ffmpeg/ffplay 全屏）
│  ├─ src/sync.rs                    加密会话与同步帧（使用 crypto/ 模块）
│  ├─ src/group_rules.rs             多语言自然语言群规则解析与拦截
│  ├─ src/store.rs / state.rs        加密 SQLite 存储与状态
│  └─ src/lib.rs                     模块分组与旧路径兼容 re-export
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

## 六、能力说明（b3.7.2 已实现）

- **三端能力同一水平线**：网页版、Windows 原生 QQ 风格窗口、Android 原生界面共用同一核心库与同一套 HTTP API。搜索、日历、话题线程、小程序（WASM 沙箱）、Matrix 联邦互通、语音/视频/看屏/摄像头、内置 RustDesk、共享文件夹挂载、虚拟局域网与一起玩游戏，三端都内置了原生入口。
  - Windows 原生窗口：左侧/「更多」菜单新增「🔍 全局搜索（原生）」「📅 日历日程（原生）」「🧩 小程序中心（原生）」「🧵 话题线程回复（原生）」「🌐 Matrix 联邦互通（原生）」，与完整功能面板（网页版）同源。
  - Android 原生界面：「更多」新增「🔍 全局搜索聊天记录」「📅 日历日程」「🧩 小程序（WASM 沙箱）」「🌐 Matrix 联邦互通」「🧵 话题线程（查看/回复话题）」「⬇ 通话工具：检查/一键安装 FFmpeg」。
  - 网页版：对应面板保持完整可视化操作（搜索结果点击跳转、日历月历、话题视图、小程序运行、Matrix 历史等）。
- **内置 RustDesk（FXQE 自己的 GUI，默认）**：应用内 6 位码联机，纯 Rust 抓屏 + 32×32 块 RGB565 增量帧，鼠标/键盘/文字/剪贴板注入，联机后整屏观看，右上角「× 关闭 (Esc)」或 Esc 一次即退出并结束会话；不启动外部窗口。
- **通话工具无需手动装 FFmpeg**：优先复用系统 FFmpeg，其次自动查找程序同目录 `ffmpeg\`、数据目录 `ffmpeg\`；都没有时在「设置 → 一键安装 FFmpeg」或安卓「更多 → 通话工具」一键下载安装（Windows/Linux 自动选对应构建，走**直连 + 国内镜像回退**，无 curl 时用 wget/PowerShell/certutil 兜底，解压在进程内完成；解到数据目录后优先使用）。摄像头/麦克风自动探测，可用 `FXQE_CAMERA` 或设置里的 `camera_capture` 指定。
- **虚拟局域网（启动默认开启）**：EasyTier 配置按 v2.6 schema（`[network_identity]` / `[[peer]]` / `[flags]`），核心单测与 Linux 本机实例验证通过；好友网络配置用本机私钥加密保存，默认关闭 UPnP、不转发公网端口。
- **安全设计**：X448 + ML-DSA-87 身份签名、单聊自研棘轮会话（FXQE DR v1）、群聊按名册包裹群密钥、Argon2id 口令保护私钥；本机界面只监听 `127.0.0.1`。详见 `SECURITY.md`。
- **平台与构建**：Windows 11/10 x64 便携版（`FXQE.exe`）、Linux x64（网页版 + 全套 CLI）、Android 8+ arm64 原生应用；`.github/workflows/build-all.yml` 会在 Windows / Linux / macOS 三个平台自动构建桌面端产物。

---

## 七、安全整改与如实边界（b3.7.2 Beta）

> 威胁模型见 [`THREAT_MODEL.md`](THREAT_MODEL.md)，逐条整改对照见 [`AUDIT.md`](AUDIT.md)，fuzz 目标见 [`fuzz/README.md`](fuzz/README.md)。**未经第三方独立安全审计**；EasyTier 按用户要求默认开启（见威胁模型残余风险与关闭方式）。

> **版本号说明**：版本展示前缀为 `b`，含义是 **Beta 测试版**（如 `b3.7.2`，GitHub 标签为 `b3.7.2`；Cargo 包内语义化版本仍为 `3.7.1`）。

**b3.5.0 已完成的安全与体验整改（b3.7.2 继续保留）**

- **启动即开启 EasyTier**：`lan::enabled()` 在未显式关闭时默认开启；首次启动自动生成本机虚拟局域网名/密钥并用本机私钥加密保存，启动时自动拉起 EasyTier 并刷新公网可推导地址，便于公网加好友。设置页仍可手动关闭，或启动时加 `--no-public`。
- **删除启动开发者信息卡**：网页版 `#splashMask` 默认隐藏、不再启动计时；Windows 不再调用启动信息卡；Android `onCreate` 直接进入口令/主界面。**「更多 → 帮助」里的同一张开发者信息卡保留**（含「有问题请联系我 QQ」与联系邮箱）。
- **内置 RustDesk（FXQE 自己的 GUI）**：远控能力/window/源码包全部保留（`third_party/rustdesk-1.5.5/`、`crates/core/src/rd*`、`rdengine.rs`、`remote.rs`），文案统一为「内置 RustDesk」，不写「自研」，不声称外部 RustDesk 窗口；联机前 6 位码面板、联机后整屏观看都在 FXQE 自己的 GUI 内完成，关闭一次即彻底退出。
- **`ml-dsa` 升级到 0.1.3**：签名/验签/私钥仍为 ML-DSA-87（FIPS 204 Level 5）；新身份用 32 字节随机 seed 生成，落盘仍导出并加密封存 FIPS 204 expanded 私钥（4896 字节），因此旧版 b3.4.0 的密钥文件、`self_seal` 封存的棘轮状态与明文缓存可直接平滑升级，不需要重建身份。
- **核心库与 CLI 非测试路径 `unwrap/expect` 清零**：X448 私钥改用不会失败的 `Secret::from([u8;56])`，DH 失败返回零共享密钥由上层拒绝，群密钥 ChaCha 构造改用固定 `Key`，链接握手/同步帧序列化/本机接口 JSON/打洞表锁/二维码兜底全部改为安全兜底；测试代码与旧 CLI 仍保留部分 `expect`。
- **架构分组（P4）**：新增 `crypto/`、`net/`、`remote/`、`ui/` 四个模块目录，旧顶层路径（如 `crate::identity`、`crate::rd`、`crate::ui_server`、`crate::link`）通过 `pub use` 兼容保留；`lan` 仍是独立模块，按用户要求启动默认开启、可在设置关闭（`--no-public`）。
- **安全测试补强**：新增 `dr_replay_rejected_and_parallel_send_safe`（同一密文重放拒绝 + 多线程并发发送棘轮串行化）、`expanded_secret_compat_with_b350`（旧版 4896 字节 expanded 私钥可载入并保持 `self_seal` 兼容）。
- **保留 b3.4.0 安全整改**：无明文降级、严格 `qdr1:`/`qe1:` 入站校验、本机接口 `api_token` + 同源 Origin + 敏感操作二次确认、棘轮状态/明文缓存 `sealed1:`/`ps1:` 加密落库、旧简易棘轮下线、远控被控端默认关闭 + 一次性邀请码 + 默认仅观看、0600 文件权限与 `security.log`。

**前向保密边界（如实说明）**

- 自研棘轮会话（FXQE DR v1） 的消息密钥随用随弃，拿到某一时刻的链密钥推不出更早消息，满足会话内的前向保密。
- 但会话状态必须落盘才能支撑离线与乱序消息，目前用本机私钥加密保存在 `fxqe.db`。若攻击者同时拿到 `fxqe.db` 与你的启动口令（或已解锁进程的内存），仍可解开棘轮状态并解密之后的会话消息——这是「持久化会话」模型的固有权衡，不等同于 Signal 的「重启即丢链密钥」模型。

**自研与集成边界（如实说明）**

- **自研**：FXQE 核心（身份/签名封装、自研棘轮会话（FXQE DR v1）、群密钥分发、P2P 连接与同步协议、文件/共享文件夹、朋友圈、界面与三端原生壳等）。
- **集成/复用（不是自研）**：虚拟局域网使用外部 **EasyTier** 可执行文件（启动默认拉起，不是 FXQE 自己实现的组网）；远控的抓屏/键鼠注入参考并移植了 **RustDesk 1.5.5**（AGPL-3.0，原样源码在 `third_party/rustdesk-1.5.5/`，边界见 `third_party/README.md`），统称「内置 RustDesk」，并支持调用官方 RustDesk 内核；音视频采集/播放使用外部 **FFmpeg**；TLS 使用 **rustls**，签名使用 **ml-dsa 0.1.3**，AEAD 使用 **chacha20poly1305**，数据库使用 **rusqlite**。
- 第三方组件许可证与来源见 `NOTICE.md`。

**仍未完成 / 已知风险**

- 核心库与 CLI 的非测试路径 `unwrap/expect` 已清零（CLI 用 `OrDie` 打印中文原因并以退出码 1 结束）；仅单元测试代码保留 `unwrap/expect`。
- 架构层面：已按 `crypto` / `net` / `remote` / `ui` 分组（旧路径兼容），但仍是同一个 `fxqe-core` crate 内模块，不是独立 crate 边界；「虚拟局域网改为默认关闭的可选插件」与用户“启动即开启 EasyTier”要求冲突，因此保持**独立 `lan` 模块 + 可随时关闭**（设置开关 / `--no-public`），不默认关闭。
- **未经第三方安全审计**。请把它当开源实验/Beta 项目使用，高敏感场景请先自行审计。
- 启动开发者信息卡已删除；「更多 → 帮助」里的开发者信息卡保留。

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
