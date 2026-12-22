//! CLI 入口：只做参数收集与退出码传递，逻辑在库层（可注入测试）。

use std::ffi::OsString;
use std::io;

fn main() {
    let mut argv = std::env::args_os();
    let prog = argv.next().unwrap_or_else(|| OsString::from("grep-rs"));
    let args: Vec<OsString> = argv.collect();
    let code = grep_rs::run(prog, args, io::stdin(), io::stdout(), io::stderr());
    std::process::exit(code);
}
