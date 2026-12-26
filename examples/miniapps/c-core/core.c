/* FXQE 高性能小程序示例：C → WebAssembly（freestanding，无 libc）
 * 编译见 build.sh，导出 gcd / sum_to / is_prime */
typedef unsigned int u32;
typedef unsigned long long u64;

__attribute__((visibility("default"))) u32 gcd(u32 a, u32 b) {
    while (b) { u32 t = a % b; a = b; b = t; }
    return a;
}
__attribute__((visibility("default"))) u64 sum_to(u32 n) {
    if (n > 2000000000u) n = 2000000000u;
    return (u64)n * (u64)(n + 1) / 2;
}
__attribute__((visibility("default"))) int is_prime(u32 n) {
    if (n < 2) return 0;
    if (n % 2 == 0) return n == 2;
    for (u32 i = 3; (u64)i * i <= n; i += 2) if (n % i == 0) return 0;
    return 1;
}
