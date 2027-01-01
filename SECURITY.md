# 安全说明

> **下载安装与在线帮助**
> - 🌐 图形化下载安装页（在线选择下载 / 安装步骤 / 常见问题）：<https://mtp939.github.io/FXQE/>
> - 📥 已构建版本（GitHub Releases）：<https://github.com/MTP939/FXQE/releases/latest>
> - 📖 在线使用帮助（完整版手册）：<https://mtp939.github.io/FXQE/help.html>
>
> | 平台 | 文件 | 直接下载 |
> | --- | --- | --- |
> | Windows 11/10 x64 + Linux x64 便携版 | `FXQE-b3.7.1-pc.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.7.1/FXQE-b3.7.1-pc.zip) |
> | Android 8+（arm64） | `FXQE-b3.7.1-arm64.apk` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.7.1/FXQE-b3.7.1-arm64.apk) |
> | 全套（说明 + APK + PC 包 + 源码包） | `FXQE-b3.7.1-all.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.7.1/FXQE-b3.7.1-all.zip) |
> | 纯净源码包 | `FXQE-b3.7.1-src.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.7.1/FXQE-b3.7.1-src.zip) |


## b3.7.1（Beta）验证补齐：KAT、fuzz 冒烟、威胁模型

- **官方测试向量（KAT）**：新增 RFC 7748 X448、RFC 8439 ChaCha20-Poly1305、RFC 5869 HKDF-SHA256、SHA-256 标准向量测试（`crates/core/src/crypto/mod.rs::kats`）。KAT 用来证明原语实现与公开规范一致，而不只是“自洽”。
- **Fuzz**：新增 3 项确定性 fuzz 冒烟（4000 组随机 AEAD 输入、合法密文逐位翻转、畸形 `qdr1:`/`qe1:` 文本），随 `cargo test` 执行；仓库新增 `fuzz/` cargo-fuzz 目标（需 nightly + cargo-fuzz）。
- **威胁模型**：新增 `THREAT_MODEL.md`，列明资产、信任边界、攻击场景与缓解、**明确不防护的项**与残余风险。
- **安全整改对照**：新增 `AUDIT.md`，逐条对照外部意见记录已落地证据与未完成项。
- **默认网络行为**：EasyTier 仍按用户要求“启动默认开启”以便公网加好友；这是与“默认最小能力”的显式取舍，设置页与威胁模型均标注风险，可用设置或 `--no-public` 关闭。
- 未完成项如实保留：无第三方独立审计；未嵌入 ML-DSA-87 FIPS 204 ACVP 全量 KAT；未接 7×24 云 fuzz；消息数据库正文未整体加密。


## b3.7.1（Beta）CLI 错误处理

- 新增 `OrDie`：CLI 参数、数据库、文件读写失败时打印中文原因并以退出码 1 结束（不 panic、不打印回溯）；JSON 序列化/本地地址解析改为安全兜底。
- 核心库与 CLI 非测试路径 `unwrap/expect` 清零；仅测试代码保留。

## b3.7.1（Beta）架构整理与测试

- 密码学集中到 `crates/core/src/crypto/`（AEAD/KDF/X448、`identity`、`doubleratchet`、`simplex`）便于单独审计；`net/`、`remote/`、`ui/` 分组，旧路径用 `pub use` 兼容。
- 核心库非测试路径 `unwrap/expect` 清零；X448 使用不会失败的 `Secret::from`，DH 失败不 panic。
- 新增安全测试：重放拒绝、并发发送棘轮串行化、旧版 expanded 私钥兼容（共 115 项通过）。

## b3.7.1（Beta）本轮改动

- 启动时默认开启 EasyTier 虚拟局域网（首次自动生成配置并用本机私钥加密保存，设置里可关闭，`--no-public` 可禁用），便于公网加好友。
- 启动时的 5 秒开发者信息卡已删除（网页/Windows/Android），「更多 → 帮助」中的开发者信息卡保留。
- 远控保留并统一称为「内置 RustDesk（FXQE 自己的 GUI）」：RustDesk 1.5.5 移植代码与随包官方内核能力未删除，界面完全在 FXQE 自己的 GUI 内，不启动外部 RustDesk 窗口。
- `ml-dsa` 从 0.0.4 升级到 0.1.3（seed 生成，兼容旧版 4896 字节 expanded 私钥与原有本机封装）；核心库非测试路径的部分 `unwrap/expect` 改为安全兜底。

## b3.7.1（Beta）本机接口与存储加固（延续 b3.4.0，已落地）

- **本机 HTTP 接口鉴权**：每次启动生成一次性随机 `api_token`（写入 `<数据目录>/api_token`，Unix 0600，并注入页面）。所有非 GET 的 `/api/*` 必须携带 `X-FXQE-Token`，否则返回 401。带 `Origin` 的请求只允许同源 `http://127.0.0.1:<端口>` / `http://localhost:<端口>` / `http://[::1]:<端口>`，`Sec-Fetch-Site: cross-site` 直接 403（防 CSRF / DNS 重绑定）。远控、删除好友/文件/动态、踢人、修改设置等敏感操作还要求 `X-FXQE-Confirm: 1`（网页端先弹二次确认框）。
- **无明文降级 / 严格解密**：单聊文本必须为 `qdr1:` 且通过 自研棘轮会话（FXQE DR v1） AEAD；群文本必须为 `qe1:` 且通过群密钥 AEAD（AAD 绑定群 ID）；明文、旧版 `qr1:`、篡改密文一律丢弃并写入 `security.log`。加密失败直接报错终止发送。
- **落盘加密**：会话棘轮状态用本机私钥派生密钥封装为 `sealed1:`，明文缓存封装为 `ps1:`；旧明文状态/缓存首次读取时自动迁移。`fxqe.db`、`identity.keystore.json`、`api_token`、`security.log` 在 Unix 上为 0600。
- **远控收紧**：被控端默认关闭；6 位邀请码与邀请凭证一次性；默认权限为「仅观看」，键鼠注入需显式授权，被控端按会话权限校验输入；旧版简易棘轮 `ratchet.rs` 已删除。
- **安全日志**：`warn/error` 及以上级别同时追加写入 `<数据目录>/security.log`，与普通运行日志分离。

## 前向保密边界（如实说明）

- 内存中满足会话内前向保密：消息密钥随用随弃，后续链密钥推不出历史消息密钥。
- 但棘轮状态为支持离线/乱序消息需要持久化，当前以本机私钥加密存于 `fxqe.db`。如果攻击者同时掌握数据库文件与启动口令（或已解锁进程内存），就能恢复棘轮状态并解密后续消息；这是持久化会话模型的固有权衡，不等于 Signal「重启即丢链密钥」模型。

## 已知未完成项（b3.7.1）

- 核心库与 CLI 非测试路径 `unwrap/expect` 已清零；仅测试代码保留 `expect`。
- 已在同一 crate 内按 `crypto` / `net` / `remote` / `ui` 分组，但尚未拆成独立 crate；虚拟局域网按用户要求启动默认开启（保留设置开关与 `--no-public`），不默认关闭。
- 本轮补了官方 KAT、确定性 fuzz 冒烟与 `THREAT_MODEL.md`/`AUDIT.md`，但仍**未经第三方独立安全审计**；ML-DSA-87 未嵌入 FIPS 204 ACVP 全量向量（依赖上游 crate 测试）。

## 报告安全问题

请不要在公开 Issue 里贴出可利用细节、真实身份私钥、启动口令或未打码的聊天记录。请通过仓库维护者邮箱私下联系，并在修复发布后再公开。

## 加密与身份模型（如实说明）

- 身份：X448 密钥交换 + ML-DSA-87 签名；启动口令经 Argon2 派生后加密本机私钥。
- 单聊：自研棘轮会话（FXQE DR v1）（前向保密 + 后向恢复）；群聊：群密钥分发。
- 传输：FXQE 自己的加密帧（`crates/core` 的 `proto` / `link` / `sync` / `doubleratchet`），不依赖 TLS 证书体系；旧 `ratchet` 简易棘轮已下线删除。
- 远控：复用 FXQE 已加密会话，被控端默认关闭；权限分「仅观看 / 可控制 / 一次性授权」，邀请码一次性，默认仅观看。内置 RustDesk（FXQE 自己的 GUI）：抓屏与键鼠注入参考并移植自 RustDesk 1.5.5（AGPL-3.0，原样源码见 `third_party/rustdesk-1.5.5/`），属于集成/复用而非自研；也可按设置调用官方 RustDesk 内核，但界面始终使用 FXQE 自己的 GUI。
- 虚拟局域网：集成外部 EasyTier 可执行文件（不是 FXQE 自研组网）；每台电脑有自己的 EasyTier 网络，加好友时交换配置并用对方/本机私钥加密保存；默认关闭 UPnP、不做端口转发。

> **未经第三方安全审计。** 自研密码协议与实现可能存在未知缺陷，请把它当开源实验项目使用；涉及高敏感场景请先自行审计或等待社区审计结果。不要在公网直接暴露本机界面端口（默认只监听 `127.0.0.1:8737`）。

## 自更新（开机自启 / 启动检查更新）的信任模型

- 更新检查优先读静态清单（GitHub Pages 上的 `version.json`），并依次回退 **jsDelivr CDN → gh-proxy → ghproxy → raw.githubusercontent → Pages → Releases API**；安装包同样按「直连 + 镜像」测速选源；可用 `FXQE_UPDATE_FEED` 指向自建镜像或本地清单。
- 镜像只是**传输通道**：任何一个镜像返回的包都必须与 `SHA256SUMS.txt` 里的 SHA-256 一致才会被安装，镜像本身无法替换代码（但它可以控制「给你哪个版本」的清单，见下条）。
- 下载的 `FXQE-<版本>-pc.zip` 必须与同一次 release 的 `SHA256SUMS.txt` 中记录的 SHA-256 一致才允许替换；不一致直接删除并写 `security.log`。
- **信任边界如实说明**：清单与校验和都来自同一个发布方（本仓库/Pages/镜像反代），因此这只能防传输损坏与镜像投毒，不能防发布账号本身被攻破；当前没有独立于仓库的离线签名密钥。手动导入本地包时若完全离线拿不到任何清单，会只做结构校验并在日志里写明「无校验清单」，此时以你自己的下载来源为准。
- 替换方式：把当前可执行文件改名为 `<原名>.old-<时间戳>` 备份，再写入新文件；写入失败会回滚。只保留最近两个备份。
- 开机自启只写**当前用户**范围（Windows `HKCU\...\Run`、Linux `~/.config/autostart`、macOS `~/Library/LaunchAgents`），不需要管理员权限，也不注册系统服务。

## 小程序沙箱

- WASM 小程序在受限沙箱中运行，有内存/时间/权限限制；**非 WASM（原生可执行/脚本）小程序会弹出风险提示**，只运行你信任的来源。
- 不要运行来源不明的小程序。

## 依赖与二进制

- 源码仓库不包含任何预编译二进制、APK、身份私钥或数据库。
- EasyTier、FFmpeg、RustDesk 官方客户端为外部可选程序，请从官方渠道获取并自行核对签名/哈希。
