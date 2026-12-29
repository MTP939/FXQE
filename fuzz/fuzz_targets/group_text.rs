#![no_main]
use libfuzzer_sys::fuzz_target;
use fxqe_core::crypto::simplex::{decrypt_group_text, display_group_text, encrypt_group_text};

fuzz_target!(|data: &[u8]| {
    // 任意字节流当作群消息文本：解密不得 panic，且无 qe1: 前缀不得被当作密文
    let key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    let text = String::from_utf8_lossy(data);
    let out = decrypt_group_text(key, "fuzz-gid", &text);
    if !text.starts_with("qe1:") {
        assert!(out.is_none());
    }
    let _ = display_group_text("bad-key", "fuzz-gid", &text);
    // 任意字符串作为 gid/text 加密后必须能原样解回（或明确报错，不产生明文降级）
    if let Ok(c) = encrypt_group_text(key, &text, &text) {
        assert_eq!(decrypt_group_text(key, &text, &c).as_deref(), Some(text.as_ref()));
    }
});
