// FXQE 高性能小程序示例：C++ → WebAssembly（freestanding，无 STL/异常/RTTI）
extern "C" {
__attribute__((visibility("default"))) unsigned int fib_iter(unsigned int n) {
    if (n > 46) return 0;
    unsigned int a = 0, b = 1;
    for (unsigned int i = 0; i < n; ++i) { unsigned int t = a + b; a = b; b = t; }
    return a;
}
__attribute__((visibility("default"))) unsigned int collatz_steps(unsigned int n) {
    if (n == 0 || n > 100000000u) return 0;
    unsigned int steps = 0;
    unsigned long long x = n;
    while (x != 1 && steps < 10000) { x = (x & 1) ? (3 * x + 1) : (x / 2); ++steps; }
    return steps;
}
__attribute__((visibility("default"))) unsigned long long sum_primes(unsigned int n) {
    if (n < 2) return 0;
    if (n > 200000u) n = 200000;
    unsigned long long sum = 0;
    for (unsigned int x = 2; x <= n; ++x) {
        bool prime = true;
        for (unsigned int d = 2; (unsigned long long)d * d <= x; ++d) if (x % d == 0) { prime = false; break; }
        if (prime) sum += x;
    }
    return sum;
}
}
