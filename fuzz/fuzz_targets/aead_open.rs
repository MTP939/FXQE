#![no_main]
use libfuzzer_sys::fuzz_target;
use fxqe_core::crypto::AeadKey;

fuzz_target!(|data: &[u8]| {
    // 输入布局: [12B nonce][aad][ct]；密文任意变异都只能返回 None 或合法明文
    if data.len() < 12 { return; }
    let key = AeadKey::new([0x42u8; 32]);
    let nonce: [u8; 12] = data[..12].try_into().unwrap();
    let rest = &data[12..];
    let split = if rest.is_empty() { 0 } else { (rest[0] as usize) % rest.len() };
    let (aad, ct) = rest.split_at(split);
    let _ = key.open(&nonce, aad, ct);
});
