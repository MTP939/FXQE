# 安全说明

> **下载安装与在线帮助**
> - 🌐 图形化下载安装页（在线选择下载 / 安装步骤 / 常见问题）：<https://mtp939.github.io/FXQE/>
> - 📥 已构建版本（GitHub Releases）：<https://github.com/MTP939/FXQE/releases/latest>
> - 📖 在线使用帮助（完整版手册）：<https://mtp939.github.io/FXQE/help.html>
>
> | 平台 | 文件 | 直接下载 |
> | --- | --- | --- |
> | Windows 11/10 x64 + Linux x64 便携版 | `FXQE-3.2.0-pc.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/v3.2.0/FXQE-3.2.0-pc.zip) |
> | Android 8+（arm64） | `FXQE-3.2.0-arm64.apk` | [下载](https://github.com/MTP939/FXQE/releases/download/v3.2.0/FXQE-3.2.0-arm64.apk) |
> | 全套（说明 + APK + PC 包 + 源码包） | `FXQE-3.2.0-all.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/v3.2.0/FXQE-3.2.0-all.zip) |
> | 纯净源码包 | `FXQE-3.2.0-src.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/v3.2.0/FXQE-3.2.0-src.zip) |


## 报告安全问题

请不要在公开 Issue 里贴出可利用细节、真实身份私钥、启动口令或未打码的聊天记录。请通过仓库维护者邮箱私下联系，并在修复发布后再公开。

## 加密与身份模型（如实说明）

- 身份：X448 密钥交换 + ML-DSA-87 签名；启动口令经 Argon2 派生后加密本机私钥。
- 单聊：完整版 Double Ratchet（前向保密 + 后向恢复）；群聊：群密钥分发。
- 传输：FXQE 自己的加密帧（`crates/core` 的 `proto` / `link` / `sync` / `ratchet`），不依赖 TLS 证书体系。
- 远控：复用 FXQE 已加密会话，权限分「仅观看 / 可控制 / 一次性授权」；内置抓屏与键鼠注入是 RustDesk 协议子集移植。
- 虚拟局域网：每台电脑有自己的 EasyTier 网络，加好友时交换配置并用对方/本机私钥加密保存；默认关闭 UPnP、不做端口转发。

> **未经第三方安全审计。** 自研密码协议与实现可能存在未知缺陷，请把它当开源实验项目使用；涉及高敏感场景请先自行审计或等待社区审计结果。不要在公网直接暴露本机界面端口（默认只监听 `127.0.0.1:8737`）。

## 小程序沙箱

- WASM 小程序在受限沙箱中运行，有内存/时间/权限限制；**非 WASM（原生可执行/脚本）小程序会弹出风险提示**，只运行你信任的来源。
- 不要运行来源不明的小程序。

## 依赖与二进制

- 源码仓库不包含任何预编译二进制、APK、身份私钥或数据库。
- EasyTier、FFmpeg、RustDesk 官方客户端为外部可选程序，请从官方渠道获取并自行核对签名/哈希。
