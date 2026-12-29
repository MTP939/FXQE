# FXQE fuzz 目标

这些目标针对「解析/解密任意输入」的密码学入口，要求遇到畸形数据只能安全返回 `None`/报错，不能 panic。

- `aead_open.rs`：任意 nonce / AAD / 密文喂给 `AeadKey::open`。
- `group_text.rs`：任意文本喂给 `decrypt_group_text` / `display_group_text`，并验证 `encrypt_group_text` 往返。

## 运行

```bash
cargo install cargo-fuzz
cargo +nightly fuzz run aead_open
cargo +nightly fuzz run group_text
```

需要 nightly 工具链与 `cargo-fuzz`。若环境没有 nightly，可直接运行仓库自带的确定性变异冒烟测试：

```bash
cargo test -p fxqe-core fuzz_smoke
```

该测试对 4000 组随机 AEAD 输入、合法密文逐位翻转、畸形 `qdr1:` / `qe1:` 文本做循环验证，随 `cargo test` 在 CI 中执行。
