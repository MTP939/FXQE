//! RustDesk 1.5.5 源码级接入（方案 B）第一层。
//!
//! `proto`：按照 `third_party/rustdesk-1.5.5/libs/base/protos/message.proto` 与
//! `libs/hbb_common/src/bytes_codec.rs` 实现的协议子集（4 字节变长帧头 + protobuf 线格式），
//! 用于后续与 RustDesk 主控端/受控端互通消息。
//! `capture`：Windows GDI / Linux X11 原生抓屏、BMP 编码，替代看屏链路的外部 ffmpeg 进程。
//! `input`：采用 RustDesk `MouseEvent` / `KeyEvent` 事件模型（mask 位布局、ControlKey 枚举、
//! down/up 语义），替换 FXQE 原先只能单击/敲键的临时注入逻辑；现有网页远控 JSON 动作向后兼容。

pub mod android_bridge;
pub mod capture;
pub mod input;
pub mod inproc;
pub mod proto;
pub mod stream;
pub mod tiles;
