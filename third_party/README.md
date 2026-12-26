# third_party · RustDesk 1.5.5 源码（方案 B）

本目录 `rustdesk-1.5.5/` 是 RustDesk 官方仓库 `https://github.com/rustdesk/rustdesk` 标签 `1.5.5` 的**原样源码**（tarball：`https://github.com/rustdesk/rustdesk/archive/refs/tags/1.5.5.tar.gz`），未做修改。

- 许可证：AGPL-3.0（见 `rustdesk-1.5.5/LICENCE`）。FXQE 自身也以开源方式分发；如后续把 RustDesk 代码编译链接进 FXQE 发行物，发行物整体需按 AGPL-3.0 要求提供对应源码与许可证。
- 子模块：`libs/hbb_common/` 已按 RustDesk 1.5.5 记录的 gitlink `4aa4ed26519b15ede45ca3fa5b955c687b4cd3ae` 补全（来自 `https://github.com/rustdesk/hbb_common`，同样原样未改）。
- 当前状态（第一步已接入）：
  - `crates/core/src/rd/proto.rs`：按 `libs/base/protos/message.proto` 与 `libs/hbb_common/src/bytes_codec.rs` 移植的协议子集（1–4 字节变长帧头、`Message`/`KeyEvent`/`MouseEvent`/`VideoFrame`/`Misc` 等 protobuf 线格式）；
  - `crates/core/src/rd/input.rs`：按 RustDesk `handle_mouse`/`handle_key` 的 `mask` 位布局与 `ControlKey` 枚举重写被控端输入注入（支持 down/up/move、相对移动、滚轮、key_down/key_up、修饰键）；`remote::inject_input` 默认走这里。
  - `crates/core/src/rd/capture.rs`：按 RustDesk scrap 思路实现纯 Rust 内置抓屏（Windows GDI BitBlt / Linux X11 XGetImage，BMP 编码），用于远控截屏与后续视频帧源。
  - 主控端「连看」：每 0.9 秒通过 `/api/rc/shot` 拉一帧 800×450 BMP（`rd::capture` 缩放）在网页 img 连续刷新；短别名：`fxqe ss`/`fxqe rc`、`/api/rc/{shot,in,inv,req,sess,end}`。
  - **尚未接入**：RustDesk 完整 `libs/scrap`（DXGI/硬件编码）、enigo/rdev、登录/握手与中继、官方 RustDesk 客户端互通实测。现有看屏仍是 ffmpeg 外部采集流，不能声称 RustDesk 已整体可用。
- 后续接入点（方案 B）：
  1. `libs/hbb_common/`：传输协议、消息封装、protobuf 定义（`protos/`）与 ID/中继消息格式；
  2. `libs/scrap/`：跨平台抓屏（Windows DXGI/GDI、Linux X11/Wayland、Android MediaProjection 通过 Java 桥）；
  3. `libs/enigo/`：键鼠输入注入；
  4. `src/server.rs` / `src/client.rs` / `src/ipc/`：受控端/主控端会话状态机；
  5. 与 FXQE 的衔接：用 FXQE 已加密的 link/sync 通道替换 RustDesk 的 rendezvous 信令，身份沿用 FXQE 32 位网络 ID + ML-DSA-87 验签，远控权限仍受 `remote.rs` 的仅观看/可控制/一次性授权三档约束。

上游代码版权归 RustDesk 及其贡献者所有。


## 2026-12-20 后续接入

- `crates/core/src/rd/stream.rs`：连续抓屏 + ffmpeg/libvpx VP8 编码（IVF 解析，约 8 fps）→ `Message.video_frame.vp8s`（`EncodedVideoFrames`/`EncodedVideoFrame`）。
- `POST /api/rc/fr`（`/api/remote/frames`）主控端取帧；网页 `VideoDecoder`（WebCodecs）解码到 canvas；不支持时退回内置抓屏 BMP 轮询。
- 短邀请码：6 位码映射本机签名邀请；主控端 `/api/rc/join` 经 `rc_inv_fetch` 取回邀请并自动建会话。
- 仍未接入：RustDesk 登录握手/加密/中继、官方客户端互通、硬件编码、完整 `libs/scrap`。


## 2026-12-20 引擎切换（第一阶段）

- 新增 `crates/core/src/rdengine.rs` 与 `/api/rc/engine`（install/start/stop）：按用户方案 2，把**远控执行层**切到官方 RustDesk 1.5.5 可执行内核（Windows x64 exe / Linux AppImage / Android 唤起官方 APK `com.carriez.flutter_hbb`）。
- UI 远控面板顶部为 RustDesk 引擎卡片，旧内置远控收进折叠回退区。支持 `FXQE_RUSTDESK` 指定已有引擎、`FXQE_RD_URL` 指定镜像。
- 已验证：Linux 镜像下载→安装→启动→停止、Chromium 页面按钮、Wine 下官方 exe 检测/拉起/停止、Android APK 新 Java 唤起逻辑编入。
- 尚未完成：RustDesk rendezvous/中继/登录握手与身份加密链路替换；目前是官方内核 sidecar 管理，不是把 RustDesk 协议栈合进 FXQE。

## 2026-12-20 内置 GUI（第二阶段）

- `crates/core/src/rd/inproc.rs` + `/api/rc/inproc`、`/api/rc/mode`：默认 `internal`，内部引擎状态与能力查询；外部官方可执行文件降级为折叠可选项。
- `rd::proto::Clipboard`（`Message` 字段 16）接入远控剪贴板往返；UI 远控弹窗默认直接显示内部面板，不再把外部 RustDesk GUI 当主路径。
- 实测：双 Linux 实例 6 位码→加入→VP8/BMP/输入/剪贴板（protobuf）全通；Chromium 内部 canvas 800×450 实时解码 + 剪贴板往返；核心测试 67 项。
- 边界：官方 hbbs/hbbr rendezvous/中继/登录握手仍未接入；Android 被控抓屏仍需 MediaProjection 或外部 APK。

## 2026-12-20 安卓被控端（第三阶段）

- 新增 `FxqeScreenService` + `FxqeAccessibilityService`，MediaProjection 抓屏经 JNI 进入 `rd::android_bridge` 共享帧缓冲；无障碍手势/文本输入与系统剪贴板经命令队列桥接。
- APK 编译、Manifest 权限/服务、无障碍 XML 资源与 4 个 JNI 导出符号均已核对；70 项核心测试通过。
- 未做/未验证：真机录屏/无障碍实测；官方 hbbs/hbbr rendezvous/中继互通仍未接入。
