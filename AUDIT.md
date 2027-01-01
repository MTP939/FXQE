# FXQE 安全整改对照表（b3.4.0 → b3.7.1）

> 对应外部“锐评”与后续复核意见，逐条记录**已落地证据**与**未完成/边界**。所有结论以仓库代码、测试和本文档为准；未经第三方审计。

## P0/P1 项

| 项目 | 状态 | 证据/测试 | 说明 |
|---|---|---|---|
| 加密失败降级明文 | 已修复 | `crypto/doubleratchet.rs`（仅 `qdr1:`）、`crypto/simplex.rs`（仅 `qe1:`）、`net/relay.rs` `check_incoming_*` | 加密失败返回错误终止；无前缀/错误前缀丢弃，不回退明文 |
| 本地 HTTP 无鉴权/无 Origin | 已修复 | `ui/mod.rs`（原 `ui_server.rs`）：`api_token`、`X-FXQE-Token`、同源 Origin 校验、`X-FXQE-Confirm: 1` | 页面注入 token；无 token/跨源 403；安全日志单独落盘 |
| 棘轮密钥明文存 SQLite | 已修复 | `crypto/doubleratchet.rs` `sealed1:` + 测试 `dr_state_sealed_at_rest` | 状态用本机私钥封装；旧明文 JSON 一次性迁移后重存密文 |
| 两套棘轮并存/旧路径未下线 | 已修复 | 删除旧 `ratchet.rs`，仅保留 `crypto/doubleratchet.rs` | 旧 `crate::ratchet` 路径已移除 |
| 远控默认开放 | 已修复 | `remote/mod.rs`：被控端默认关闭、邀请码一次性、默认仅观看、敏感确认 | 按用户要求远控统一称「内置 RustDesk（FXQE 自己的 GUI）」，能力与源码保留 |
| 本机文件权限 | 已修复 | 敏感文件 0600、`security.log` 单独落盘 | Windows 上依 ACL/用户目录 |
| 核心/CLI unwrap/expect | 已修复 | 非测试路径静态扫描为 0；CLI `OrDie` | 仅单元测试代码保留 |
| 模块耦合 | 已改善 | `crypto/`、`net/`、`remote/`、`ui/` 分组；旧路径兼容 shim | **仍为同一 `fxqe-core` crate 内分组，未拆独立 crate** |
| 日志分级/安全告警 | 已做 | `security.log` 单独落盘；安全事件记录 | 未做外部 SIEM 接入 |

## 本轮（b3.7.1）针对“清单式整改/缺验证”的补强

| 复核意见 | 本轮处理 |
|---|---|
| 缺官方测试向量 KAT | 新增 RFC 7748 X448、RFC 8439 ChaCha20-Poly1305、RFC 5869 HKDF-SHA256、SHA-256 标准向量测试（`crypto/mod.rs::kats`，4 项，全部通过） |
| 缺 fuzz | 新增确定性 fuzz 冒烟 3 项（AEAD 随机/逐位翻转、畸形 `qdr1:`、畸形 `qe1:`），随 `cargo test` 运行；新增 `fuzz/` cargo-fuzz 目标（需 nightly + cargo-fuzz，未在本环境编译运行） |
| 缺旧消息兼容回归 | 已有 `expanded_secret_compat_with_b350`（旧私钥兼容）；新增 KAT/重放拒绝/并发发送测试；明文降级回归由严格前缀测试覆盖 |
| 缺威胁模型文档 | 新增 `THREAT_MODEL.md`：资产、信任边界、攻击场景与缓解、明确不防护项、残余风险 |
| 默认开启 EasyTier 争议 | 按用户明确要求保持默认开启（可用 `--no-public` 或设置关闭）；在 `THREAT_MODEL.md`、`SECURITY.md` 与设置页显著标注风险与关闭方式 |
| 缺独立审计 | **未完成**：无预算/人力，仍为自测；本文档不声称“已安全/已审计” |

## 尚未完成 / 如实边界

- 第三方独立安全审计。
- ML-DSA-87 FIPS 204 ACVP 全量 KAT（依赖上游 crate 测试；本轮未嵌入 ACVP 向量）。
- 7×24 云 fuzz 与形式化验证。
- 整个消息数据库静态加密（当前仅身份与棘轮状态加密，消息正文依赖 OS 权限）。
- 模块仍同 crate 分组，未拆分为独立 crate。
- Windows 真机/Wine 与 Android 模拟器未在本环境点测（仅 Linux 网页版实测 + 交叉编译/构建验证）。

## 验证命令

```bash
cargo test -p fxqe-core            # 130 项通过（含更新/版本比较/镜像候选等用例）
cargo test -p fxqe-core kats       # 官方 KAT 4 项
cargo test -p fxqe-core fuzz_smoke # 确定性 fuzz 冒烟 3 项
```


## b3.7.1 链路层与下载安全整改

- **握手无身份认证**：`net/link.rs` `Hello` 增加 ML-DSA-87 签名与服务端 `bind`（客户端 Hello 哈希）；会话密钥盐绑定双方 Hello 原文；新增 `hello_signature_binds_identity_and_transcript` 测试。
- **拨号未校验期望对端**：新增 `dial_peer` / `dial_first_peer`；发消息、加好友、发文件、SOS 路径校验目标 `peer_id`；`handshake_and_replay_over_tcp` 测试期望不匹配被拒。
- **帧计数器可重放**：`recv_value` 严格校验 `ctr == recv_ctr`，同会话重放/跳号/乱序拒绝。
- **“完整版 Double Ratchet”名不副实**：文档与界面统一改称「自研棘轮会话（FXQE DR v1）」，明确无 X3DH/预密钥、KDF 为 SHA-256 标签拼接、非 Signal 协议兼容；未切换 vodozemac/libsignal（未完成，如实保留）。
- **外部下载未固定/未校验**：EasyTier 固定 v2.6.4 并内置三平台及 Android 资产 SHA-256；ZXing 3.5.3 校验 SHA-256；FFmpeg 固定 n8.1 分支文件并校验同 release `checksums.sha256`（上游无不可变版本 URL，仍是滚动构建 + 校验清单）。
- **EasyTier 默认开启**：按用户明确要求保留，不默认关闭；设置页与威胁模型标注风险。
- **远控/无障碍/网卡拆独立二进制**：未完成；当前远控默认关闭、无障碍需用户在系统设置显式开启、EasyTier 可按设置关闭。单体架构未拆分，如实保留。
