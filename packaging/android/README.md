# Android 出包说明

现状：**源码已可跨到 Android 目标，但 APK 需要 Android SDK/NDK 与移动壳，本机（Linux 云主机，无 SDK）无法产出。**

## 需要的环境

- JDK 17
- Android SDK Platform 34 + Build-Tools 34.0.0
- NDK 26.1.10909125
- Rust 目标：`aarch64-linux-android`、`armv7-linux-androideabi`、`x86_64-linux-android`

## 步骤

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
export NDK_HOME=$ANDROID_HOME/ndk/26.1.10909125
cargo install cargo-ndk
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o ./jniLibs build --release -p fxqe-core
```

把 `jniLibs` 放进 Android 工程的 `app/src/main/jniLibs`，用 JNI 或 UniFFI 暴露 `fxqe` 的 init/serve/send 接口；界面可用 Compose 或 WebView 包一层 `127.0.0.1:8737`。

## 注意事项

- Android 10+ 后台服务需 `FOREGROUND_SERVICE` 权限与常驻通知，否则 P2P 长连接会被系统杀掉。
- EasyTier 需要 VpnService 权限（虚拟网卡），首次启动要用户手动授权。
- 鸿蒙（HarmonyOS NEXT 纯血版）不支持 APK 侧载，必须单独用 ArkTS 重写壳，Rust 侧可复用 `fxqe-core` 的 C ABI。
