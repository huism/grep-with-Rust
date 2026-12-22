//! 编译 native/posix.c 垫片为静态库 posix_shim。
//! 垫片封装 POSIX regex 的不透明布局（regex_t/regoff_t 各平台尺寸不同），
//! Rust 侧只接触不透明指针与 long long 偏移。

fn main() {
    println!("cargo:rerun-if-changed=native/posix.c");
    cc::Build::new()
        .file("native/posix.c")
        .compile("posix_shim");
}
