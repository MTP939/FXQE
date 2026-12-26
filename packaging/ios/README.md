# iOS 出包说明

现状：**必须在 Mac + Xcode 上编译，且需要 Apple Developer 账号（99 美元/年）。本机是 Linux，无法产出 IPA。**

## 硬性限制

- iOS 不允许后台常驻任意 Socket 服务；P2P 只能靠 `BGAppRefreshTask` 或推送唤醒，做不到桌面端那种「一直在线的节点」。
- 自签安装只有 7 天有效期（免费账号），需要每 7 天重签一次。
- EasyTier 在 iOS 上要走 NetworkExtension（Packet Tunnel Provider），需要单独的 entitlement 审批。

## 可行路线

1. 用 `cargo build --release --target aarch64-apple-ios` 产出静态库。
2. Xcode 里建一个 SwiftUI 壳，用 `URLSession` 访问内嵌的本地 HTTP 服务（需把 `serve` 改成绑 `127.0.0.1` 且由 App 自己拉起）。
3. 真机调试用免费账号即可，但 7 天过期；上架或长期分发需付费账号。

在拿到 Mac 与开发者账号之前，iOS 端只能停留在源码与脚本层面，这一点不做虚假承诺。
