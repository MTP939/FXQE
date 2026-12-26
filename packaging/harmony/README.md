# HarmonyOS（鸿蒙）出包说明

**结论：本机（Linux 云主机）不能产出可安装的 .hap，这一点不做虚假承诺。**

原因有三条，都是硬门槛：

1. 鸿蒙应用由 DevEco Studio / hvigor 构建，官方只提供 Windows 与 macOS 版本，没有 Linux 版工具链。
2. HAP 必须用华为开发者证书签名（.p12 + .cer + .p7b profile），签名材料要在 AppGallery Connect 用实名开发者账号申请。
3. HarmonyOS NEXT 的 ArkTS 运行时没有 JNI/NDK 那套「把 .so 直接塞进 APK」的自由度，原生库要以 HAR/HSP 形式声明依赖并重新打包。

## 已经准备好的部分

- `entry/src/main/ets/pages/Index.ets`：ArkTS 页面，用 `Web` 组件加载 `http://127.0.0.1:8737`，与 Android / 桌面共用同一套界面。
- `entry/src/main/module.json5`：声明 INTERNET 权限与页面入口。
- Rust 侧把 `fxqe-core` 编成 `aarch64-unknown-linux-ohos` 的 cdylib 即可（HarmonyOS 的 NDK 提供 ohos 目标），接口与 `apps/android/rust/src/lib.rs` 完全一致，只需把 `Java_...` 的 JNI 导出换成 NAPI 导出。

## 你需要做的

1. Windows/Mac 上装 DevEco Studio 5.x，建一个 Empty Ability 工程，把本目录 `entry/` 覆盖进去。
2. 用 `cargo build --release --target aarch64-unknown-linux-ohos` 编出 `libfxqe.so`，放进 `entry/libs/arm64-v8a/`。
3. 在 DevEco 里 File → Project Structure → Signing Configs，登录华为账号自动生成调试签名。
4. Build → Build Hap(s)/APP(s)，产物在 `entry/build/default/outputs/default/entry-default-signed.hap`。

装到手机：`hdc install entry-default-signed.hap`（需开启开发者模式与 USB 调试）。
