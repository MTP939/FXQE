# NOTICE · 第三方组件与许可

> **下载安装与在线帮助**
> - 🌐 图形化下载安装页（在线选择下载 / 安装步骤 / 常见问题）：<https://mtp939.github.io/FXQE/>
> - 📥 已构建版本（GitHub Releases）：<https://github.com/MTP939/FXQE/releases/latest>
> - 📖 在线使用帮助（完整版手册）：<https://mtp939.github.io/FXQE/help.html>
>
> | 平台 | 文件 | 直接下载 |
> | --- | --- | --- |
> | Windows 11/10 x64 + Linux x64 便携版 | `FXQE-b3.5.1-pc.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.5.1/FXQE-b3.5.1-pc.zip) |
> | Android 8+（arm64） | `FXQE-b3.5.1-arm64.apk` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.5.1/FXQE-b3.5.1-arm64.apk) |
> | 全套（说明 + APK + PC 包 + 源码包） | `FXQE-b3.5.1-all.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.5.1/FXQE-b3.5.1-all.zip) |
> | 纯净源码包 | `FXQE-b3.5.1-src.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.5.1/FXQE-b3.5.1-src.zip) |


FXQE 本体以 **GNU Affero General Public License v3.0（AGPL-3.0）** 发布，完整条款见根目录 `LICENSE`。

## 仓库内的第三方源码

| 组件 | 位置 | 许可证 | 说明 |
| --- | --- | --- | --- |
| RustDesk 1.5.5 | `third_party/rustdesk-1.5.5/` | AGPL-3.0（见 `third_party/rustdesk-1.5.5/LICENCE`） | 上游 <https://github.com/rustdesk/rustdesk> 标签 `1.5.5` 原样源码；`libs/hbb_common/` 来自 <https://github.com/rustdesk/hbb_common>。FXQE 的 `crates/core/src/remote/rd/` 是按其协议/抓屏/输入思路移植的子集，不是完整 RustDesk。 |

> 因为仓库包含 AGPL-3.0 的 RustDesk 源码，且发行物包含基于其移植的代码，**FXQE 整体按 AGPL-3.0 分发**：再分发（包括通过网络提供服务）时必须提供对应源码并保留许可证与版权声明。

## 通过 Cargo 引入的第三方库

依赖及精确版本见 `Cargo.lock`。主要包括（均为宽松许可证，如 MIT / Apache-2.0 / BSD / ISC / Zlib）：

- `serde` / `serde_json`（MIT OR Apache-2.0）
- `sha2`、`hkdf`、`hex`（MIT OR Apache-2.0）
- `rand`（MIT OR Apache-2.0）
- `chacha20poly1305`（Apache-2.0 OR MIT）
- `x448`（Apache-2.0 OR MIT）
- `ml-dsa`（Apache-2.0 OR MIT）
- `argon2`（MIT OR Apache-2.0）
- `rusqlite`（MIT，bundled SQLite 为 Public Domain）
- `rustls` / `webpki-roots`（Apache-2.0 / MIT / ISC）

各库完整许可证文本随 crates.io 源码包提供；如对外分发二进制，建议同时附带 `cargo metadata` 生成的许可证清单。

## 运行期可选外部程序（不随源码仓库分发）

- **EasyTier**（LGPL-3.0 / Apache-2.0 双许可，<https://github.com/EasyTier/EasyTier>）：用于虚拟局域网，便携包内单独放置 `easytier-core` 可执行文件，源码仓库不内置二进制。
- **FFmpeg / FFplay**（LGPL/GPL，视编译选项）：语音/视频/看屏/摄像头通话的外部采集与播放程序，由用户自行安装，不在仓库/发行包内。
- **RustDesk 官方客户端**（AGPL-3.0）：可选外部远控引擎，按需下载或由用户自行安装。
- **ZXing core**（Apache-2.0）：Android 构建脚本按需下载用于生成二维码。
