#!/usr/bin/env bash
# 编译 FXQE 高性能小程序示例（Rust / C / C++ → wasm32）
set -euo pipefail
cd "$(dirname "$0")"
ROOT=$(cd ../.. && pwd)
OUT="$ROOT/crates/core/assets/miniapps"
mkdir -p "$OUT"

# Rust
(cd rust-core && cargo build --release --target wasm32-unknown-unknown)
cp rust-core/target/wasm32-unknown-unknown/release/rust_core.wasm "$OUT/rust_core.wasm"

# C
clang --target=wasm32 -O3 -nostdlib -Wl,--no-entry \
  -Wl,--export=gcd -Wl,--export=sum_to -Wl,--export=is_prime \
  -o "$OUT/c_core.wasm" c-core/core.c

# C++
clang++ --target=wasm32 -O3 -nostdlib -fno-exceptions -fno-rtti -Wl,--no-entry \
  -Wl,--export=fib_iter -Wl,--export=collatz_steps -Wl,--export=sum_primes \
  -o "$OUT/cpp_core.wasm" cpp-core/core.cpp

ls -l "$OUT"
