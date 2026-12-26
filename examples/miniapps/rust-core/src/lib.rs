//! FXQE 高性能小程序示例：Rust → WebAssembly（无第三方依赖）
//! 编译：cargo build --release --target wasm32-unknown-unknown
//! 产物：target/wasm32-unknown-unknown/release/rust_core.wasm

#[no_mangle]
pub extern "C" fn fib(n: u32) -> u32 {
    if n > 46 { return 0; }
    let (mut a, mut b) = (0u32, 1u32);
    for _ in 0..n { let t = a.wrapping_add(b); a = b; b = t; }
    a
}

#[no_mangle]
pub extern "C" fn sum_squares(n: u32) -> u64 {
    let n = n.min(20000) as u64;
    n * (n + 1) * (2 * n + 1) / 6
}

#[no_mangle]
pub extern "C" fn reverse_bits(x: u32) -> u32 {
    x.reverse_bits()
}
