//! CLI 入口：只做参数收集与退出码传递，逻辑在库层（可注入测试）。

use std::ffi::OsString;
use std::io;

fn main() {
    // M2-T11：Rust 运行时把 SIGPIPE 置为 SIG_IGN；GNU grep 保持默认处置——
    // stdout 为已关闭管道时进程以信号 13 终止（实测 shell PIPESTATUS 141）。
    // 安全：仅在程序启动、尚无任何线程时调用一次；处置为常量 SIG_DFL，
    // 不存在与信号处理函数的并发竞争。
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let mut argv = std::env::args_os();
    let prog = argv.next().unwrap_or_else(|| OsString::from("grep-rs"));
    let args: Vec<OsString> = argv.collect();
    let code = grep_rs::run(prog, args, io::stdin(), io::stdout(), io::stderr());
    std::process::exit(code);
}
