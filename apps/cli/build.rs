// 交叉编译到 Windows 时，rusqlite(bundled) 生成的 libsqlite3.a 有时不会被自动挂到链接行，
// 表现为 `undefined reference to sqlite3_finalize`。这里在 build.rs 里显式把
// libsqlite3-sys 的 out 目录（含 libsqlite3.a）加进链接搜索路径并静态链接。
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }
    let Ok(out) = std::env::var("OUT_DIR") else { return };
    // OUT_DIR 形如 <target>/<triple>/release/build/fxqe/<hash>/out，往上找到 build 目录
    let mut dir = PathBuf::from(&out);
    let mut build_dir: Option<PathBuf> = None;
    while dir.pop() {
        if dir.file_name().map(|n| n == "build").unwrap_or(false) {
            build_dir = Some(dir.clone());
            break;
        }
    }
    let Some(build_dir) = build_dir else { return };
    let Ok(entries) = std::fs::read_dir(&build_dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("libsqlite3-sys") {
            continue;
        }
        let mut cands: Vec<PathBuf> = vec![e.path().join("out")];
        if let Ok(inner) = std::fs::read_dir(e.path()) {
            for i in inner.flatten() {
                cands.push(i.path().join("out"));
            }
        }
        for p in cands {
            if p.join("libsqlite3.a").exists() {
                // 直接以「链接输入文件」的形式追加到命令行末尾：静态库必须排在引用它的对象之后，
                // 只写 rustc-link-lib 会被 cargo 排到前面去，符号仍然找不到。
                println!("cargo:rustc-link-arg={}", p.join("libsqlite3.a").display());
            }
        }
    }
}
