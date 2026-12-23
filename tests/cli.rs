//! CLI 集成测试（GREP_PROMPT 第 5.2 节）：真实编译产物、真实子进程，
//! 按字节断言 stdout/stderr 与退出状态。
//!
//! 固定期望的用例不依赖系统 grep，可独立运行；与参照程序的差分测试在
//! `tests/differential.rs`（M1-T8）实现。环境隔离：LC_ALL=C、TERM=dumb、
//! 清除 GREP_OPTIONS（GNU 3.11 实测忽略 GREP_OPTIONS，仍显式清除）。
//!
//! 注意：stdin 经管道写入，夹具必须远小于管道缓冲（64KB）；大输入夹具
//! 需改用线程写入（M3/M5 扩充时处理）。

use std::ffi::OsStr;
use std::io::Write;
use std::process::{Command, Output, Stdio};

fn bin() -> &'static OsStr {
    OsStr::new(env!("CARGO_BIN_EXE_grep-rs"))
}

fn grep(args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(bin())
        .args(args)
        .env("LC_ALL", "C")
        .env("TERM", "dumb")
        .env_remove("GREP_OPTIONS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn grep-rs");
    // 子进程可能在写 stdin 前已退出（usage-error 路径立即 exit）——低核数
    // runner 上调度竞态窗口放大（CI 首跑实测：2 核下 BrokenPipe panic；
    // 16 核本地不复现）。BrokenPipe 为预期；其他写错误仍报错（stdin 投递
    // 错误会被输出断言捕获）。参照差分 harness 同约定（differential.rs
    // 写线程 `let _ = write_all`）。
    if let Err(e) = child.stdin.take().expect("piped stdin").write_all(stdin) {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "write stdin: {e}");
    }
    child.wait_with_output().expect("wait for grep-rs")
}

/// 断言 stdout、stderr、退出码三者（纯字节比较，不做任何规范化）。
fn assert_out(o: &Output, stdout: &[u8], stderr: &[u8], code: i32) {
    assert_eq!(
        o.stdout.as_slice(),
        stdout,
        "stdout mismatch: got {:?}",
        o.stdout
    );
    assert_eq!(o.stderr.as_slice(), stderr, "stderr mismatch");
    assert_eq!(o.status.code(), Some(code), "exit code mismatch");
}

// ---- 夹具 T01/T02（GREP_PROMPT 第 5 节第一批）----

#[test]
fn t01_pattern_hit_on_stdin() {
    let o = grep(&["hit"], b"miss\nhit\n");
    assert_out(&o, b"hit\n", b"", 0);
}

#[test]
fn t02_pattern_miss_exits_1() {
    let o = grep(&["hit"], b"miss\n");
    assert_out(&o, b"", b"", 1);
}

#[test]
fn t16_last_line_without_newline() {
    let o = grep(&["x"], b"x");
    assert_out(&o, b"x\n", b"", 0);
}

#[test]
fn empty_stdin_no_match() {
    let o = grep(&["x"], b"");
    assert_out(&o, b"", b"", 1);
}

// ---- 批次 A 已实现的边界行为（GNU 3.11 实测对照）----

#[test]
fn crlf_record_keeps_cr() {
    // GNU 实测：CR 属于记录内容，`x$` 不匹配 "x\r"
    let o = grep(&["x"], b"x\r\ny\r\n");
    assert_out(&o, b"x\r\n", b"", 0);
    let o = grep(&["x$"], b"x\r\n");
    assert_out(&o, b"", b"", 1);
}

#[test]
fn double_dash_pattern() {
    // T06 形状：`-- -n` 中 `-n` 是模式（批次 A 仅模式路径）
    let o = grep(&["--", "-n"], b"-n\nn\n");
    assert_out(&o, b"-n\n", b"", 0);
}

#[test]
fn invalid_pattern_exits_2() {
    let o = grep(&["["], b"x\n");
    assert_eq!(o.status.code(), Some(2));
    assert!(!o.stderr.is_empty(), "invalid pattern must diagnose");
    // 文案与 GNU 的对齐在 M4-T5，此处只断言非空
}

#[test]
fn no_pattern_exits_2() {
    let o = grep(&[], b"x\n");
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn unknown_option_exits_2() {
    // -Z 自批次 B 起是合法选项（--null），用真正未知的 -Q 验证
    let o = grep(&["-Q", "x"], b"x\n");
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("invalid option -- 'Q'"), "{err}");
    assert!(err.contains("Usage:"), "{err}");
}

#[test]
fn file_argument_single_and_missing() {
    // 批次 B：文件参数已实现（M1-T7）。单文件无前缀；缺失文件 → 诊断 + rc2。
    let dir = std::env::temp_dir().join("grep_rs_cli_files");
    let _ = std::fs::create_dir_all(&dir);
    let f = dir.join("f1.txt");
    std::fs::write(&f, b"x\ny\n").unwrap();
    let o = grep_file(&["x", f.to_str().unwrap()], b"");
    assert_out(&o, b"x\n", b"", 0);
    let o = grep_file(&["x", dir.join("absent").to_str().unwrap()], b"");
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("No such file or directory"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn grep_file(args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(bin())
        .args(args)
        .env("LC_ALL", "C")
        .env("TERM", "dumb")
        .env_remove("GREP_OPTIONS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn grep-rs");
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(stdin)
        .expect("write stdin");
    child.wait_with_output().expect("wait for grep-rs")
}

#[test]
fn binary_nul_default_message_and_a_verbatim() {
    // M3-T3（GNU 3.11 实测）：缺省二进制检测——含 NUL 输入有命中 →
    // stderr 一次性消息 + rc0、stdout 空；无命中 → rc1 无消息；
    // -a/--binary-files=text → 原样输出（NUL 按普通字节）。
    let prog = bin().to_string_lossy().into_owned();
    let msg = format!("{prog}: (standard input): binary file matches\n");
    let o = grep(&["a"], b"a\0b\n");
    assert_out(&o, b"", msg.as_bytes(), 0);
    let o = grep(&["z"], b"a\0b\n");
    assert_out(&o, b"", b"", 1);
    let o = grep(&["-a", "a"], b"a\0b\n");
    assert_out(&o, b"a\0b\n", b"", 0);
    let o = grep(&["--binary-files=text", "a"], b"a\0b\n");
    assert_out(&o, b"a\0b\n", b"", 0);
}
