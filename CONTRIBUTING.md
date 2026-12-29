# 参与贡献

> **下载安装与在线帮助**
> - 🌐 图形化下载安装页（在线选择下载 / 安装步骤 / 常见问题）：<https://mtp939.github.io/FXQE/>
> - 📥 已构建版本（GitHub Releases）：<https://github.com/MTP939/FXQE/releases/latest>
> - 📖 在线使用帮助（完整版手册）：<https://mtp939.github.io/FXQE/help.html>
>
> | 平台 | 文件 | 直接下载 |
> | --- | --- | --- |
> | Windows 11/10 x64 + Linux x64 便携版 | `FXQE-b3.5.2-pc.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.5.2/FXQE-b3.5.2-pc.zip) |
> | Android 8+（arm64） | `FXQE-b3.5.2-arm64.apk` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.5.2/FXQE-b3.5.2-arm64.apk) |
> | 全套（说明 + APK + PC 包 + 源码包） | `FXQE-b3.5.2-all.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.5.2/FXQE-b3.5.2-all.zip) |
> | 纯净源码包 | `FXQE-b3.5.2-src.zip` | [下载](https://github.com/MTP939/FXQE/releases/download/b3.5.2/FXQE-b3.5.2-src.zip) |


1. **先交流再大改**：涉及协议（`crates/core/src/proto.rs`、`sync.rs`、`ratchet.rs`、`link.rs`）或加密格式的改动，请先开 Issue 说明动机与兼容方案。
2. **保持三端一致**：同一功能尽量在核心库（`crates/core`）实现，再分别接入网页 UI（`crates/core/src/ui/ui.html`）、Windows 原生 GUI（`apps/cli/src/gui_win.rs`）、Android 原生界面（`apps/android/java/top/fxqe/app/MainActivity.java`）。
3. **不引入 WebView / 外部浏览器依赖**：Android 端只保留原生界面；Windows 端以原生 GUI 为主，网页版作为同功能面板。
4. **真实测试**：提交前至少运行 `RUST_MIN_STACK=33554432 cargo test -p fxqe-core --offline`，并说明是否实测了 Windows（或 Wine）/Linux/Android。
5. **如实写限制**：未在真机/真实 Windows 上验证的内容请明确标注，不要写“已完全实现”。
6. **许可证**：贡献即表示同意以 AGPL-3.0 发布；不要提交来源不明或许可证不兼容的代码/二进制。
