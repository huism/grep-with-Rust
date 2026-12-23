//! 编译 native 垫片为静态库：
//! - `posix_shim`（双平台）：封装 POSIX regex 的不透明布局
//!   （regex_t/regoff_t 各平台尺寸不同），Rust 侧只接触不透明指针与
//!   long long 偏移。
//! - `decomp_shim`（仅 Apple，批次 AA-5）：输入解压（-Z/-J/-M/-X，
//!   file.c grep_open/grep_refill 语义复刻）+ 自声明 liblzma ABI
//!   （SDK 无 lzma.h）；链接 SDK tbd：libz/libbz2/liblzma。

fn main() {
    println!("cargo:rerun-if-changed=native/posix.c");
    cc::Build::new()
        .file("native/posix.c")
        .compile("posix_shim");

    // Apple 解压垫片：链接系统 zlib/bzip2/liblzma（SDK tbd 存根，运行时
    // 经 dyld shared cache 解析；abi_probe 实测验证）。
    if std::env::var("CARGO_CFG_TARGET_VENDOR").as_deref() == Ok("apple") {
        println!("cargo:rerun-if-changed=native/decomp.c");
        cc::Build::new()
            .file("native/decomp.c")
            .compile("decomp_shim");
        println!("cargo:rustc-link-lib=z");
        println!("cargo:rustc-link-lib=bz2");
        println!("cargo:rustc-link-lib=lzma");
    }
}
