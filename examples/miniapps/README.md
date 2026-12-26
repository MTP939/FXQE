# FXQE 高性能 WASM 小程序示例

把 Rust / C / C++ 编译成 `.wasm` 后，在 FXQE「小程序中心 → 新建/编辑」里上传到已保存的自建小程序，页面中这样调用：

```js
const w = await FXQE.loadWasm('rust_core.wasm');
document.body.textContent = 'fib(30) = ' + w.exports.fib(30);
```

安全边界：WASM 在 `sandbox="allow-scripts"` 的 iframe 内运行，无法直接访问文件系统或网络；含 `.wasm` 的小程序每次打开都会弹出「谨慎运行提示」，确认后才加载。单个模块 ≤ 2MB，且必须包含 `\0asm` 魔数。

## 编译

```bash
bash build.sh
```

- Rust：`rustup target add wasm32-unknown-unknown`
- C/C++：安装 `clang` 与 `lld`（Ubuntu：`sudo apt-get install clang lld`）
- 需要重新编译进内置示例时，把产出的 `.wasm` 复制到 `crates/core/assets/miniapps/` 后重新构建 FXQE。

## 导出函数

| 模块 | 导出 |
| --- | --- |
| `rust_core.wasm` | `fib(n)`, `sum_squares(n)`, `reverse_bits(x)` |
| `c_core.wasm` | `gcd(a,b)`, `sum_to(n)`, `is_prime(n)` |
| `cpp_core.wasm` | `fib_iter(n)`, `collatz_steps(n)`, `sum_primes(n)` |
