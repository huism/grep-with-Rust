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
    // Apple 批次 AA（L）：getopt 消息无引号；GNU 两侧单引号。
    #[cfg(target_vendor = "apple")]
    assert!(err.contains("invalid option -- Q"), "{err}");
    #[cfg(not(target_vendor = "apple"))]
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
    // 消息 + rc0；无命中 → rc1 无消息；-a/--binary-files=text → 原样输出。
    // 消息流/格式平台分叉（批次 AA-3）：GNU = stderr `{prog}: (standard
    // input): binary file matches`（一次性）；Apple = **stdout** 裸
    // `Binary file (standard input) matches\n`（errstr[7]，util.c
    // L465-467；无 -s/dev_null 抑制——probe-aa3 实测）。
    // Apple 批次 AA（J）：诊断前缀 = basename(argv[0])（getprogname 语义）；
    // GNU 实测用完整 argv[0]。
    #[cfg(not(target_vendor = "apple"))]
    {
        let prog = bin().to_string_lossy().into_owned();
        let msg = format!("{prog}: (standard input): binary file matches\n");
        let o = grep(&["a"], b"a\0b\n");
        assert_out(&o, b"", msg.as_bytes(), 0);
        let o = grep(&["z"], b"a\0b\n");
        assert_out(&o, b"", b"", 1);
    }
    #[cfg(target_vendor = "apple")]
    {
        let o = grep(&["a"], b"a\0b\n");
        assert_out(&o, b"Binary file (standard input) matches\n", b"", 0);
        let o = grep(&["z"], b"a\0b\n");
        assert_out(&o, b"", b"", 1);
    }
    let o = grep(&["-a", "a"], b"a\0b\n");
    assert_out(&o, b"a\0b\n", b"", 0);
    let o = grep(&["--binary-files=text", "a"], b"a\0b\n");
    assert_out(&o, b"a\0b\n", b"", 0);
}

// ---- 批次 AA-3：Apple 二进制/编码模型（子进程实测断言；参照
// /usr/bin/grep probe-aa3 电池全对齐——窗口 32768/消息流/行计数/-I
// 早退绕输出块/rdar 10462853 locale 切换/rdar 10680370 -q 抑制）----

/// grep() 变体：显式 LC_ALL（Apple 编码模型 locale 维度断言用）。
#[cfg(target_vendor = "apple")]
fn grep_lc(args: &[&str], stdin: &[u8], lc: &str) -> Output {
    let mut child = Command::new(bin())
        .args(args)
        .env("LC_ALL", lc)
        .env("TERM", "dumb")
        .env_remove("GREP_OPTIONS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn grep-rs");
    if let Err(e) = child.stdin.take().expect("piped stdin").write_all(stdin) {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "write stdin: {e}");
    }
    child.wait_with_output().expect("wait for grep-rs")
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa3_message_stdout_format_and_gates() {
    // 消息 = stdout 裸 `Binary file {name} matches\n`；-s/-n/-o/-A1/color
    // 不改变（无 sflag 检查；printmatch=false → 仅消息）。
    let bin_in = b"hello\nworld\0tail\n";
    let o = grep_lc(&["hello"], bin_in, "C");
    assert_out(&o, b"Binary file (standard input) matches\n", b"", 0);
    let o = grep_lc(&["-s", "hello"], bin_in, "C");
    assert_out(&o, b"Binary file (standard input) matches\n", b"", 0);
    let o = grep_lc(&["-n", "hello"], bin_in, "C");
    assert_out(&o, b"Binary file (standard input) matches\n", b"", 0);
    let o = grep_lc(&["-o", "hello"], bin_in, "C");
    assert_out(&o, b"Binary file (standard input) matches\n", b"", 0);
    let o = grep_lc(&["-A1", "hello"], bin_in, "C");
    assert_out(&o, b"Binary file (standard input) matches\n", b"", 0);
    let o = grep_lc(&["--color=always", "hello"], bin_in, "C");
    assert_out(&o, b"Binary file (standard input) matches\n", b"", 0);
    // --label（stdin → 消息用 label）
    let o = grep_lc(&["--label", "LBL", "hello"], bin_in, "C");
    assert_out(&o, b"Binary file LBL matches\n", b"", 0);
    // 无命中 → 无消息 rc1（lines==0）
    let o = grep_lc(&["zzz"], bin_in, "C");
    assert_out(&o, b"", b"", 1);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa3_count_line_based_and_q_suppression() {
    // 计数 = 按 \n 行（NUL 是内容；`a.b` 的 `.` 命中 NUL → 1；GNU 段模型 = 0）。
    // -q 抑制 -c/-l/-L 输出（rdar 10680370）。
    let seg = b"a\0b\nmatch\0x\n";
    let o = grep_lc(&["-c", "a.b"], seg, "C");
    assert_out(&o, b"1\n", b"", 0);
    let o = grep_lc(&["-c", "a"], seg, "C");
    assert_out(&o, b"2\n", b"", 0);
    let o = grep_lc(&["-c", "match"], seg, "C");
    assert_out(&o, b"1\n", b"", 0);
    let o = grep_lc(&["-c", "zzz"], seg, "C");
    assert_out(&o, b"0\n", b"", 1);
    // -q 抑制（含文本文件——门是 !qflag 而非二进制）
    let o = grep_lc(&["-c", "-q", "a"], b"a\nb\n", "C");
    assert_out(&o, b"", b"", 0);
    let o = grep_lc(&["-c", "-q", "zzz"], b"a\nb\n", "C");
    assert_out(&o, b"", b"", 1);
    let o = grep_lc(&["-l", "-q", "a"], b"a\n", "C");
    assert_out(&o, b"", b"", 0);
    let o = grep_lc(&["-l", "-q", "zzz"], b"a\n", "C");
    assert_out(&o, b"", b"", 1);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa3_list_modes_and_binary() {
    // -l：选中即发名早停；-L：lines==0 才发名；消息被 lflag/Lflag 门抑。
    let bin_in = b"hello\nworld\0tail\n";
    let o = grep_lc(&["-l", "hello"], bin_in, "C");
    assert_out(&o, b"(standard input)\n", b"", 0);
    let o = grep_lc(&["-L", "hello"], bin_in, "C");
    assert_out(&o, b"", b"", 0); // 有命中 → 不列名；rc = matched → 0
    let o = grep_lc(&["-L", "zzz"], bin_in, "C");
    assert_out(&o, b"(standard input)\n", b"", 1);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa3_skip_mode_bypasses_output_blocks() {
    // -I（BINFILE_SKIP）：检测 → 首记录早退 return 0——绕过**全部**输出块
    // （-c 计数「0」与 -L 列名都不发；util.c L417-423）。
    let bin_in = b"hello\nworld\0tail\n";
    let o = grep_lc(&["-I", "hello"], bin_in, "C");
    assert_out(&o, b"", b"", 1);
    let o = grep_lc(&["-I", "-c", "hello"], bin_in, "C");
    assert_out(&o, b"", b"", 1);
    let o = grep_lc(&["-I", "-L", "hello"], bin_in, "C");
    assert_out(&o, b"", b"", 1);
    let o = grep_lc(&["-I", "-l", "hello"], bin_in, "C");
    assert_out(&o, b"", b"", 1);
    // 未检测（无 NUL）→ 正常处理
    let o = grep_lc(&["-I", "hello"], b"hello\n", "C");
    assert_out(&o, b"hello\n", b"", 0);
    // 空文件：零读 → 无检测 → 无早退 → -L 正常列名
    let o = grep_lc(&["-I", "-L", "hello"], b"", "C");
    assert_out(&o, b"(standard input)\n", b"", 1);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa3_text_mode_and_sticky_removal() {
    // -a：文本处理（行发出、无消息）；R2 行级粘滞不存在（Apple 无）——
    // NUL 之后的行照常发出。
    let o = grep_lc(&["-a", "hello"], b"hello\nworld\0tail\n", "C");
    assert_out(&o, b"hello\n", b"", 0);
    let o = grep_lc(&["-a", "tail"], b"hello\nworld\0tail\n", "C");
    assert_out(&o, b"world\0tail\n", b"", 0);
    // -z：检测恒关（fileeol='\0'）
    let o = grep_lc(&["-z", "hello"], b"hello\0world\n", "C");
    assert_out(&o, b"hello\0", b"", 0);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa3_v_message_requires_selection() {
    // 消息条件 = lines≠0（本文件选中贡献，-v 反转后）——全匹配时 -v 零选中
    // → 无消息 rc1（GNU 模型 = 首个事件行即发 → 分叉；probe-aa3 vbin3 实测）。
    let all_match = b"hello\nxhello\0y\n";
    let o = grep_lc(&["-v", "hello"], all_match, "C");
    assert_out(&o, b"", b"", 1);
    let o = grep_lc(&["-v", "zzz"], all_match, "C");
    assert_out(&o, b"Binary file (standard input) matches\n", b"", 0);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa3_utf8_locale_switch_and_encoding() {
    // rdar 10462853：检测为二进制 → regexec 前切 C locale、后恢复（原始
    // f->binary 标志——`-a` 也切）。可观察后果（probe-aa3 实测）：
    // - 文本文件非法 UTF-8 行 → UTF-8 locale regexec NOMATCH（rc1 无消息）；
    // - 二进制文件同内容 → C 执行 → ASCII 模式命中（消息）；
    // - 多字节模式（UTF-8 编译）× C 执行 → 恒 NOMATCH（-F/-E 同）；
    // - C locale → 模式按字节编译 → 命中。
    let inv_line = b"a\xFFb\n";
    let o = grep_lc(&["a.b"], inv_line, "en_US.UTF-8");
    assert_out(&o, b"", b"", 1); // 文本：非法行 NOMATCH、无消息
    let bin_inv = b"x\0\na\xFFb\n";
    let o = grep_lc(&["a.b"], bin_inv, "en_US.UTF-8");
    assert_out(&o, b"Binary file (standard input) matches\n", b"", 0);
    let o = grep_lc(&["-c", "a.b"], bin_inv, "en_US.UTF-8");
    assert_out(&o, b"1\n", b"", 0);
    // -a 也切（原始标志）
    let o = grep_lc(&["-a", "-c", "a.b"], bin_inv, "en_US.UTF-8");
    assert_out(&o, b"1\n", b"", 0);
    // 多字节模式 × 二进制 → NOMATCH（-E 与 -F 同）
    let mb_bin = "éx\0y\n".as_bytes();
    let o = grep_lc(&["-E", "-c", "éx"], mb_bin, "en_US.UTF-8");
    assert_out(&o, b"0\n", b"", 1);
    let o = grep_lc(&["-F", "-c", "éx"], mb_bin, "en_US.UTF-8");
    assert_out(&o, b"0\n", b"", 1);
    // 文本对照（UTF-8 执行 → 命中）
    let o = grep_lc(&["-F", "-c", "éx"], "éxz\n".as_bytes(), "en_US.UTF-8");
    assert_out(&o, b"1\n", b"", 0);
    // C locale：模式按字节编译执行 → 命中
    let o = grep_lc(&["-F", "-c", "éx"], mb_bin, "C");
    assert_out(&o, b"1\n", b"", 0);
    // -w 边界在恢复 locale（UTF-8）执行：前邻 é（词构成）→ NOMATCH；
    // C locale 下 0xA9 非词 → 命中。
    let bin_abc = "éabc\0z\n".as_bytes();
    let o = grep_lc(&["-c", "-w", "abc"], bin_abc, "en_US.UTF-8");
    assert_out(&o, b"0\n", b"", 1);
    let o = grep_lc(&["-c", "-w", "abc"], bin_abc, "C");
    assert_out(&o, b"1\n", b"", 0);
    // -i 折叠范围：ASCII 模式 × 非 ASCII 输入字节（Ś = C5 9A）——C 执行
    // 仅 ASCII 折叠 → 不命中（简单案例映射不去附加符，Ś≠s）。
    let o = grep_lc(&["-F", "-i", "-c", "s"], b"\xC5\x9Ax\0y\n", "en_US.UTF-8");
    assert_out(&o, b"0\n", b"", 1);
    let o = grep_lc(&["-F", "-i", "-c", "É"], "é\n".as_bytes(), "en_US.UTF-8");
    assert_out(&o, b"1\n", b"", 0);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa3_fixed_invalid_pattern_rc2() {
    // Apple：-F 模式经 regcomp(REG_NOSPEC) → 多字节 locale 非法 UTF-8 模式
    // → rc2 系统 regerror 文案「illegal byte sequence」（probe-aa3 实测；
    // BRE/ERE 经系统 regcomp 本方 FFI 自动一致；C locale 字节恒有效 →
    // 字面匹配 rc0——`env LC_ALL=C` 直测复核）。
    // 非法字节参数不能过 String（lossy 会替换 U+FFFD）→ OsStr 原始字节 +
    // 内联 spawn（usage-error 立即退出 → BrokenPipe 容差同 grep()）。
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let pat = OsStr::from_bytes(b"a\xFFb");
    let subject = b"a\xFFb\n";
    let spawn = |lc: &str| {
        let mut child = Command::new(bin())
            .args([OsStr::new("-F"), pat])
            .env("LC_ALL", lc)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn grep-rs");
        if let Err(e) = child.stdin.take().expect("piped stdin").write_all(subject) {
            assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "write stdin: {e}");
        }
        child.wait_with_output().expect("wait for grep-rs")
    };
    let o = spawn("en_US.UTF-8");
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("illegal byte sequence"), "{err}");
    let o = spawn("C");
    assert_out(&o, b"a\xFFb\n", b"", 0);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa3_window_boundary_file() {
    // 检测窗口 = 首读 ≤32768（MAXBUFSIZ）：NUL@32767 → 检测（消息）；
    // NUL@32768 → 不检测（文本处理、行发出）。管道短读时序不可控 → 用文件。
    let dir = std::env::temp_dir().join("grep_rs_cli_aa3_win");
    let _ = std::fs::create_dir_all(&dir);
    let mut pre = vec![b'a'; 16384];
    pre.push(b'\n');
    let w_in = dir.join("w_in.txt");
    let mut c = pre.clone();
    c.extend_from_slice(&vec![b'a'; 16382]);
    c.push(0);
    c.extend_from_slice(b"END\n");
    std::fs::write(&w_in, &c).unwrap();
    let w_out = dir.join("w_out.txt");
    let mut c2 = pre.clone();
    c2.extend_from_slice(&vec![b'a'; 16383]);
    c2.push(0);
    c2.extend_from_slice(b"END\n");
    std::fs::write(&w_out, &c2).unwrap();
    // NUL@32767（首读含）→ 检测：END 命中 → 消息（无行发出）
    let p = w_in.to_str().unwrap().to_string();
    let o = grep_file(&["END", &p], b"");
    assert_out(&o, format!("Binary file {p} matches\n").as_bytes(), b"", 0);
    // hello 不在文件 → lines=0 → 无消息 rc1
    let o = grep_file(&["hello", &p], b"");
    assert_out(&o, b"", b"", 1);
    // NUL@32768（首读外）→ 不检测：命中行原样发出（含 NUL 字节）
    let p2 = w_out.to_str().unwrap().to_string();
    let o = grep_file(&["END", &p2], b"");
    let mut expect = vec![b'a'; 16383];
    expect.push(0);
    expect.extend_from_slice(b"END\n");
    assert_out(&o, &expect, b"", 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa3_multi_file_message_order_and_paths() {
    // 消息用真实路径（--label 仅 stdin）；多文件 = 每文件 procfile 尾部
    // 发出（处理顺序）；≥2 操作数 → 行前缀显名。
    let dir = std::env::temp_dir().join("grep_rs_cli_aa3_multi");
    let _ = std::fs::create_dir_all(&dir);
    let f1 = dir.join("b1.txt");
    std::fs::write(&f1, b"hello\nworld\0tail\n").unwrap();
    let f2 = dir.join("c2.txt");
    std::fs::write(&f2, b"hello\nworld\n").unwrap();
    let p1 = f1.to_str().unwrap().to_string();
    let p2 = f2.to_str().unwrap().to_string();
    let o = grep_file(&["hello", &p1, &p2], b"");
    let expect = format!("Binary file {p1} matches\n{p2}:hello\n");
    assert_out(&o, expect.as_bytes(), b"", 0);
    let o = grep_file(&["hello", &p2, &p1], b"");
    let expect = format!("{p2}:hello\nBinary file {p1} matches\n");
    assert_out(&o, expect.as_bytes(), b"", 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa3_m_limit_and_dev_null() {
    // -m 达限 break 后消息仍发（Apple 输出块在循环尾——probe-aa3 -m1 实测）；
    // stdout=/dev/null：Apple 无 out_quiet 概念 → rc 不变（选中 → 0）。
    let bin_in = b"hello\nworld\0tail\n";
    let o = grep_lc(&["-m1", "hello"], bin_in, "C");
    assert_out(&o, b"Binary file (standard input) matches\n", b"", 0);
    let o = grep_lc(&["-m1", "-c", "hello"], bin_in, "C");
    assert_out(&o, b"1\n", b"", 0);
    let mut child = Command::new(bin())
        .args(["hello"])
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn grep-rs");
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(bin_in)
        .expect("write stdin");
    let status = child.wait().expect("wait grep-rs");
    assert_eq!(status.code(), Some(0));
}

// ---- 批次 AA-4：Apple 输出/语义追平（dump 模式/Hflag 显名/linkbehave/
// -q 跨文件/rc 公式/隐式 cwd "./" 前缀——参照 /usr/bin/grep probe4/4b/4c/
// 4d/4e 电池实测确诊；util.c L296-303/L425-431 dump 分支、L452-470 EOF 块、
// grep.c L792-793 hflag 默认 + L600-607 rdar 25930963、grep_tree util.c
// L137-235 fts 映射）----

/// grep_file 变体：显式 current_dir（隐式 cwd 遍历测试用）。
#[cfg(target_vendor = "apple")]
fn grep_file_cwd(args: &[&str], stdin: &[u8], cwd: &std::path::Path) -> Output {
    let mut child = Command::new(bin())
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("TERM", "dumb")
        .env_remove("GREP_OPTIONS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn grep-rs");
    if let Err(e) = child.stdin.take().expect("piped stdin").write_all(stdin) {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "write stdin: {e}");
    }
    child.wait_with_output().expect("wait for grep-rs")
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa4_dump_mode_all_lines_rc1() {
    // -m≤0 dump：不匹配、不抑制、全行发出（原始字节 + 终止符），lines 恒 0
    // → rc1；无二进制消息（lines≠0 门）；-v/-o/-A/-B/-s 不影响；-I 二进制
    // 早退先于 dump；未尾记录与空行照发。
    let o = grep(&["-m0", "hello"], b"hello\nworld\n");
    assert_out(&o, b"hello\nworld\n", b"", 1);
    let o = grep(&["-m", "-1", "hello"], b"hello\nworld\n");
    assert_out(&o, b"hello\nworld\n", b"", 1);
    // 空 stdin：无记录 → rc1 无输出
    let o = grep(&["-m0", "hello"], b"");
    assert_out(&o, b"", b"", 1);
    // 二进制输入：原始行（含 NUL）照发，无消息
    let o = grep(&["-m0", "hello"], b"hello\nworld\0tail\n");
    assert_out(&o, b"hello\nworld\0tail\n", b"", 1);
    // -v/-o 忽略（dump 分支无条件）
    let o = grep(&["-m0", "-v", "zzz"], b"a\nb\n");
    assert_out(&o, b"a\nb\n", b"", 1);
    let o = grep(&["-m0", "-o", "hello"], b"hello\n");
    assert_out(&o, b"hello\n", b"", 1);
    // -q：dump 仍发（无 qflag 门）、rc1
    let o = grep(&["-m0", "-q", "hello"], b"a\nb\n");
    assert_out(&o, b"a\nb\n", b"", 1);
    // -I：干净输入正常 dump；二进制输入早退（无 dump、rc1）
    let o = grep(&["-m0", "-I", "hello"], b"hello\nworld\n");
    assert_out(&o, b"hello\nworld\n", b"", 1);
    let o = grep(&["-m0", "-I", "hello"], b"hello\0x\n");
    assert_out(&o, b"", b"", 1);
    // -A/-B 上下文不影响 dump（dump 分支绕过上下文引擎）
    let o = grep(&["-m0", "-A2", "-B1", "hello"], b"a\nb\n");
    assert_out(&o, b"a\nb\n", b"", 1);
    // 未尾记录追加终止符；空行照发
    let o = grep(&["-m0", "hello"], b"hello\nworld");
    assert_out(&o, b"hello\nworld\n", b"", 1);
    let o = grep(&["-m0", "a"], b"a\n\nb\n");
    assert_out(&o, b"a\n\nb\n", b"", 1);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa4_dump_metadata_and_names() {
    // dump 元数据：sep='-'（emit_line is_match=false 同模型）；-n/-b 组合；
    // 多文件显名（aargc>1）；--label 仅 stdin（单输入 hflag → 不可见）。
    let o = grep(&["-m0", "-n", "hello"], b"hello\nworld\n");
    assert_out(&o, b"1-hello\n2-world\n", b"", 1);
    let o = grep(&["-m0", "-b", "hello"], b"hello\nworld\n");
    assert_out(&o, b"0-hello\n6-world\n", b"", 1);
    let o = grep(&["-m0", "-n", "-b", "hello"], b"hello\nworld\n");
    assert_out(&o, b"1-0-hello\n2-6-world\n", b"", 1);
    let o = grep(&["-m0", "--label=LBL", "hello"], b"a\nb\n");
    assert_out(&o, b"a\nb\n", b"", 1);
    // 多文件：显名 + '-' 分隔（probe4b #10 实测形态）
    let dir = std::env::temp_dir().join("grep_rs_cli_aa4_dumpm");
    let _ = std::fs::create_dir_all(&dir);
    let f1 = dir.join("f1.txt");
    std::fs::write(&f1, b"hello\nx\n").unwrap();
    let f2 = dir.join("f2.txt");
    std::fs::write(&f2, b"y\nhello\n").unwrap();
    let p1 = f1.to_str().unwrap().to_string();
    let p2 = f2.to_str().unwrap().to_string();
    let o = grep_file(&["-m0", "hello", &p1, &p2], b"");
    let expect = format!("{p1}-hello\n{p1}-x\n{p2}-y\n{p2}-hello\n");
    assert_out(&o, expect.as_bytes(), b"", 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa4_dump_count_list_modes() {
    // 输出块门控（util.c L452-470）：dump 无条件先发；-c 尾发计数 "0"
    //（rdar 10680370 -q 抑制）；-l 不发名（lines≠0 假）；-L 发名（lines==0
    // 真）；多文件计数带显名门（"%s:"）。实测形态（/usr/bin/grep）：
    // `-m0 -c` → dump + "0"；`-m0 -l` → 仅 dump；`-m0 -L` → dump + 名单。
    let o = grep(&["-m0", "-c", "hello"], b"a\nb\n");
    assert_out(&o, b"a\nb\n0\n", b"", 1);
    let o = grep(&["-m0", "-q", "-c", "hello"], b"a\nb\n");
    assert_out(&o, b"a\nb\n", b"", 1);
    let o = grep(&["-m0", "-l", "hello"], b"a\nb\n");
    assert_out(&o, b"a\nb\n", b"", 1);
    let o = grep(&["-m0", "-L", "hello"], b"a\nb\n");
    assert_out(&o, b"a\nb\n(standard input)\n", b"", 1);
    // 多文件 -c：每文件 dump + "{name}:0"（显名门）
    let dir = std::env::temp_dir().join("grep_rs_cli_aa4_dumpc");
    let _ = std::fs::create_dir_all(&dir);
    let f1 = dir.join("t1.txt");
    std::fs::write(&f1, b"hello\n").unwrap();
    let f2 = dir.join("t2.txt");
    std::fs::write(&f2, b"hello\n").unwrap();
    let p1 = f1.to_str().unwrap().to_string();
    let p2 = f2.to_str().unwrap().to_string();
    let o = grep_file(&["-m0", "-c", "hello", &p1, &p2], b"");
    let expect = format!("{p1}-hello\n{p1}:0\n{p2}-hello\n{p2}:0\n");
    assert_out(&o, expect.as_bytes(), b"", 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa4_dump_invalid_pattern_rc2() {
    // dump 模式仍编译模式（GNU -m0 短路编译 → rc1 为平台分叉）；
    // 非法模式 → regcomp 失败 → rc2（probe4b #12 实测两侧一致）。
    let o = grep(&["-m0", "["], b"clean\n");
    assert_eq!(o.status.code(), Some(2), "rc: {:?}", o.status.code());
    assert!(!o.stderr.is_empty(), "stderr empty");
    let o = grep(&["-m", "-1", "["], b"clean\n");
    assert_eq!(o.status.code(), Some(2));
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa4_hflag_recursive_names() {
    // Hflag（rdar 25930963）：-r/-R/--directories=recurse 强制显名——
    // 单文件操作数也显名（GNU：无目录操作数不显名——平台分叉）；
    // -h 覆盖（with_filename=Some(false)）。
    let dir = std::env::temp_dir().join("grep_rs_cli_aa4_hflag");
    let _ = std::fs::create_dir_all(&dir);
    let f1 = dir.join("f1.txt");
    std::fs::write(&f1, b"hello\n").unwrap();
    let p1 = f1.to_str().unwrap().to_string();
    let expect = format!("{p1}:hello\n");
    for args in [
        vec!["-r", "hello"],
        vec!["-R", "hello"],
        vec!["--directories=recurse", "hello"],
    ] {
        let mut a = args.clone();
        a.push(&p1);
        let o = grep_file(&a, b"");
        assert_out(&o, expect.as_bytes(), b"", 0);
    }
    // -r -h：显式 -h 优先（hflag sticky）
    let o = grep_file(&["-r", "-h", "hello", &p1], b"");
    assert_out(&o, b"hello\n", b"", 0);
    let o = grep_file(&["-h", "-r", "hello", &p1], b"");
    assert_out(&o, b"hello\n", b"", 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa4_implicit_cwd_dot_prefix() {
    // 隐式 cwd 遍历（Apple fts(wd=".")）：条目路径带 "./" 前缀 + Hflag 显名
    // （GNU F12 实测：裸名——平台分叉）。
    let dir = std::env::temp_dir().join("grep_rs_cli_aa4_cwd");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("only.txt"), b"hello\n").unwrap();
    let o = grep_file_cwd(&["-r", "hello"], b"", &dir);
    assert_out(&o, b"./only.txt:hello\n", b"", 0);
    // 显式 "." 操作数：两侧同形（"./" 前缀保持——GNU H28 同）
    let o = grep_file_cwd(&["-r", "hello", "."], b"", &dir);
    assert_out(&o, b"./only.txt:hello\n", b"", 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa4_link_operands_skip_under_recurse() {
    // LINK_SKIP（Apple -r/-R/-d recurse 默认，rdar 25930963）：递归模式下
    // 显式符号链接操作数（含断链/目录链）静默跳过 rc1 无诊断
    // （grep_tree FTS_PHYSICAL → FTS_SL/SLNONE → break；probe4b #23/#25、
    // probe4c #16、probe4e #5 实测）。非递归：stat 跟随（两侧一致）。
    let dir = std::env::temp_dir().join("grep_rs_cli_aa4_link");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(dir.join("sub"));
    std::fs::write(dir.join("sub/target.txt"), b"hello\n").unwrap();
    std::os::unix::fs::symlink("sub/target.txt", dir.join("link.txt")).unwrap();
    std::os::unix::fs::symlink("/nonexistent-target-aa4", dir.join("broken.ln")).unwrap();
    std::os::unix::fs::symlink("sub", dir.join("dirlink")).unwrap();
    let p_link = dir.join("link.txt").to_str().unwrap().to_string();
    let p_broken = dir.join("broken.ln").to_str().unwrap().to_string();
    let p_dirlink = dir.join("dirlink").to_str().unwrap().to_string();
    // -r：符号链接操作数静默跳过（rc1、无输出、无诊断）
    for p in [&p_link, &p_broken, &p_dirlink] {
        let o = grep_file(&["-r", "hello", p], b"");
        assert_out(&o, b"", b"", 1);
    }
    // -p 显式 Skip 同语义
    let o = grep_file(&["-r", "-p", "hello", &p_link], b"");
    assert_out(&o, b"", b"", 1);
    // 非递归：跟随（GNU 同语义——stat 操作数）
    let o = grep_file(&["hello", &p_link], b"");
    assert_out(&o, b"hello\n", b"", 0);
    // -r -S（LINK_READ）：操作数跟随 + Hflag 显名
    let o = grep_file(&["-r", "-S", "hello", &p_link], b"");
    let expect = format!("{p_link}:hello\n");
    assert_out(&o, expect.as_bytes(), b"", 0);
    // 递归 + 缺失操作数：诊断 + rc2（fts FTS_ERR 与 stat 错误两侧一致）
    let o = grep_file(&["-r", "hello", dir.join("absent").to_str().unwrap()], b"");
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("No such file or directory"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa4_link_read_tree_follow() {
    // -S（LINK_READ → FTS_LOGICAL）：树内符号链接跟随——文件链处理、
    // 目录链下降、断链 → procfile ENOENT 诊断 + rc2（SLNONE fallthrough）。
    // 遍历顺序依赖 readdir——用 contains 断言。
    let dir = std::env::temp_dir().join("grep_rs_cli_aa4_read");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(dir.join("sub"));
    std::fs::write(dir.join("sub/real.txt"), b"hello\n").unwrap();
    std::os::unix::fs::symlink("sub/real.txt", dir.join("lnkfile")).unwrap();
    std::os::unix::fs::symlink("sub", dir.join("lkdir")).unwrap();
    std::os::unix::fs::symlink("/nonexistent-target-aa4", dir.join("broken.ln")).unwrap();
    let d = dir.to_str().unwrap().to_string();
    let o = grep_file(&["-r", "-S", "hello", &d], b"");
    assert_eq!(o.status.code(), Some(2), "rc: {:?}", o.status.code());
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains(&format!("{d}/lnkfile:hello\n")), "{out}");
    assert!(
        out.contains(&format!("{d}/lkdir/real.txt:hello\n")),
        "{out}"
    );
    assert!(out.contains(&format!("{d}/sub/real.txt:hello\n")), "{out}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains(&format!("{d}/broken.ln: No such file or directory")),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa4_loop_warning_not_sflag_gated() {
    // 真实环（可解析自引用）：Apple FTS_DC 警告无 sflag 门（util.c L193-196
    // 实测 -s 仍发——GNU H24 分叉）；警告不置 file_err → rc 不变。
    let dir = std::env::temp_dir().join("grep_rs_cli_aa4_loop");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(dir.join("cyc"));
    std::fs::write(dir.join("cyc/f.txt"), b"hello\n").unwrap();
    std::os::unix::fs::symlink("../cyc", dir.join("cyc/loop")).unwrap();
    let cyc = dir.join("cyc").to_str().unwrap().to_string();
    let expect_warn = format!("warning: {cyc}/loop: recursive directory loop");
    for extra in [vec![], vec!["-s"]] {
        let mut a = vec!["-r", "-S", "hello"];
        a.extend(extra);
        a.push(&cyc);
        let o = grep_file(&a, b"");
        // f.txt 命中 → rc0（警告不置 file_err——GNU H12 同）
        assert_eq!(o.status.code(), Some(0), "rc: {:?}", o.status.code());
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(out.contains(&format!("{cyc}/f.txt:hello\n")), "{out}");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains(&expect_warn), "{err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa4_quiet_continues_and_rc_formula() {
    // Apple rc 公式（grep.c L833）：matched && file_err && qflag → 0（GNU 无
    // 特例 → 2）；-q 逐文件短路但主循环跨文件继续——后续文件诊断可观察
    // （probe4 #31 实测）。
    let dir = std::env::temp_dir().join("grep_rs_cli_aa4_quiet");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let hit = dir.join("hit.txt");
    std::fs::write(&hit, b"hello\n").unwrap();
    let binf = dir.join("bin.txt");
    std::fs::write(&binf, b"hello\0x\n").unwrap();
    let absent = dir.join("absent.txt");
    let p_hit = hit.to_str().unwrap().to_string();
    let p_bin = binf.to_str().unwrap().to_string();
    let p_absent = absent.to_str().unwrap().to_string();
    // -q 命中 + 缺失：rc0 + 缺失诊断仍发
    let o = grep_file(&["-q", "hello", &p_hit, &p_absent], b"");
    assert_eq!(o.status.code(), Some(0), "rc: {:?}", o.status.code());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("No such file or directory"), "{err}");
    // -q 命中二进制 + 缺失：rc0 + 诊断（probe4 #31）
    let o = grep_file(&["-q", "hello", &p_bin, &p_absent], b"");
    assert_eq!(o.status.code(), Some(0));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("No such file or directory"), "{err}");
    // -q 未命中（无错误）：rc1；-q 未命中 + 错误：rc2
    let o = grep_file(&["-q", "zzz", &p_hit], b"");
    assert_out(&o, b"", b"", 1);
    let o = grep_file(&["-q", "zzz", &p_absent], b"");
    assert_eq!(o.status.code(), Some(2));
    // 非 -q：命中 + 错误 → rc2（诊断 + 选中输出）
    let o = grep_file(&["hello", &p_hit, &p_absent], b"");
    assert_eq!(o.status.code(), Some(2));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains(&format!("{p_hit}:hello\n")), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- 批次 AA-5：Apple 输入解压（file.c grep_open/grep_refill 语义）----
//
// 参照实测（probe-aa5 电池）确诊的 Apple 语义：
// - `-Z/-J/-M/-X/--mmap/-u` 均写 filebehave（last-wins，无组合冲突报错）；
//   FILE_MMAP 时解压分支整体跳过（refill 早退 0），mmap 读与原样读无可观测
//   差异。
// - grep_open：gzdopen/BZ2_bzdopen/decoder-init 失败或**open 时早 refill
//   失败**（"also catches errors early"）→ NULL → util.c procfile：
//   `file_err = true; if (!sflag) warn("%s", fn)`（裸 strerror，无
//   "read error:" 前缀）→ 文件操作数 rc 走公式；
// - **stdin-only（aargc==0 && dirbehave!=DIR_RECURSE）→ `exit(!matched)`
//   ——file_err 完全忽略，rc ∈ {0,1}**（grep.c __APPLE__ 分支实测：
//   bz2 管道魔数回落 lseek ESPIPE → "Illegal seek" 诊断但 rc=1）；
// - gzread 直通：非 gzip 数据原样返回（实测含 NUL 二进制也原样）→ 后续
//   二进制检测基于直通字节；
// - bzip2 魔数错（BZ_DATA_ERROR_MAGIC）→ BZ2_bzReadClose + lseek(fd,0) +
//   本文件后续恒 plain read；lseek 失败（管道 ESPIPE）→ refill -1 → open
//   失败诊断；
// - xz/lzma：refill 循环（read → lzma_code，EOF 时 LZMA_FINISH）；库错误
//   → -1（静默截断或 open 失败诊断，取决于是否早 refill）；xz 解码器带
//   LZMA_CONCATENATED（多流透明续接），lzma_alone 无；
// - **STREAM_END 后 FINISH 返回 STREAM_END（良性，ABI 探针实测）→ 无尾
//   换行的尾行存活**；
// - 二进制检测（AA-3 模型）作用于**解压后**首 ≤32K 缓冲；
// - 大文件（>32K）多轮 refill；`-c` 计数跨 refill 正确。
//
// 夹具：python3 lzma/gzip/bz2 模块生成的合成压缩数据（内嵌常量，CI 无关；
// 明文 = "hello world\nsecond line\nthird line no newline-end\n"）。
// 夹具仅被 cfg(apple) 测试引用，逐项加 apple 门控避免 Linux 侧 dead_code 警告。

#[cfg(target_vendor = "apple")]
const AA5_A_GZ: &[u8] = &[
    0x1f, 0x8b, 0x08, 0x00, 0x17, 0xc4, 0x2b, 0x6b, 0x02, 0xff, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57,
    0x28, 0xcf, 0x2f, 0xca, 0x49, 0xe1, 0x2a, 0x4e, 0x4d, 0xce, 0xcf, 0x4b, 0x51, 0xc8, 0xc9, 0xcc,
    0x4b, 0xe5, 0x2a, 0xc9, 0xc8, 0x2c, 0x82, 0x30, 0x15, 0xf2, 0xf2, 0x15, 0xf2, 0x52, 0xcb, 0x41,
    0x4c, 0xdd, 0xd4, 0xbc, 0x14, 0x2e, 0x00, 0xda, 0xb8, 0x84, 0x9f, 0x32, 0x00, 0x00, 0x00,
];

#[cfg(target_vendor = "apple")]
const AA5_A_BZ2: &[u8] = &[
    0x42, 0x5a, 0x68, 0x39, 0x31, 0x41, 0x59, 0x26, 0x53, 0x59, 0xec, 0xdc, 0xba, 0x4a, 0x00, 0x00,
    0x0a, 0xd1, 0x80, 0x00, 0x10, 0x40, 0x02, 0x0e, 0x65, 0x9c, 0x80, 0x20, 0x00, 0x21, 0xa6, 0xa8,
    0xde, 0xa9, 0xe9, 0x3f, 0x29, 0x3d, 0x42, 0x98, 0x00, 0x0d, 0x04, 0x43, 0xe8, 0x90, 0xd9, 0x86,
    0xb9, 0x1f, 0x7e, 0xfd, 0x74, 0xae, 0x0c, 0x68, 0xcc, 0xa4, 0x1a, 0xcb, 0x5e, 0x41, 0xbd, 0xfe,
    0x2e, 0xe4, 0x8a, 0x70, 0xa1, 0x21, 0xd9, 0xb9, 0x74, 0x94,
];

#[cfg(target_vendor = "apple")]
const AA5_A_XZ: &[u8] = &[
    0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00, 0x00, 0x04, 0xe6, 0xd6, 0xb4, 0x46, 0x02, 0x00, 0x21, 0x01,
    0x16, 0x00, 0x00, 0x00, 0x74, 0x2f, 0xe5, 0xa3, 0xe0, 0x00, 0x31, 0x00, 0x2e, 0x5d, 0x00, 0x34,
    0x19, 0x49, 0xee, 0x8d, 0xe9, 0x17, 0x89, 0x3a, 0x33, 0x5f, 0xfc, 0xaf, 0x40, 0x29, 0xd5, 0x5b,
    0xa3, 0x16, 0x6d, 0x5d, 0xca, 0x31, 0x50, 0x6d, 0xc3, 0x8e, 0x3d, 0xa1, 0x95, 0xcf, 0x86, 0xca,
    0x94, 0x9c, 0x18, 0x95, 0xfd, 0x2e, 0x8a, 0xa3, 0x77, 0xdd, 0x64, 0xb1, 0x68, 0x00, 0x00, 0x00,
    0x35, 0xb8, 0x36, 0x39, 0xdc, 0x80, 0x57, 0x93, 0x00, 0x01, 0x4a, 0x32, 0x24, 0x43, 0xc7, 0xe2,
    0x1f, 0xb6, 0xf3, 0x7d, 0x01, 0x00, 0x00, 0x00, 0x00, 0x04, 0x59, 0x5a,
];

#[cfg(target_vendor = "apple")]
const AA5_MULTI_XZ: &[u8] = &[
    0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00, 0x00, 0x04, 0xe6, 0xd6, 0xb4, 0x46, 0x02, 0x00, 0x21, 0x01,
    0x16, 0x00, 0x00, 0x00, 0x74, 0x2f, 0xe5, 0xa3, 0x01, 0x00, 0x0c, 0x66, 0x69, 0x72, 0x73, 0x74,
    0x20, 0x73, 0x74, 0x72, 0x65, 0x61, 0x6d, 0x0a, 0x00, 0x00, 0x00, 0x00, 0xae, 0x5b, 0x49, 0xe3,
    0x3a, 0x00, 0x7f, 0xe7, 0x00, 0x01, 0x25, 0x0d, 0x71, 0x19, 0xc4, 0xb6, 0x1f, 0xb6, 0xf3, 0x7d,
    0x01, 0x00, 0x00, 0x00, 0x00, 0x04, 0x59, 0x5a, 0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00, 0x00, 0x04,
    0xe6, 0xd6, 0xb4, 0x46, 0x02, 0x00, 0x21, 0x01, 0x16, 0x00, 0x00, 0x00, 0x74, 0x2f, 0xe5, 0xa3,
    0x01, 0x00, 0x0d, 0x73, 0x65, 0x63, 0x6f, 0x6e, 0x64, 0x20, 0x73, 0x74, 0x72, 0x65, 0x61, 0x6d,
    0x0a, 0x00, 0x00, 0x00, 0x74, 0x00, 0x6e, 0xe2, 0x82, 0xa3, 0x1f, 0x86, 0x00, 0x01, 0x26, 0x0e,
    0x08, 0x1b, 0xe0, 0x04, 0x1f, 0xb6, 0xf3, 0x7d, 0x01, 0x00, 0x00, 0x00, 0x00, 0x04, 0x59, 0x5a,
];

#[cfg(target_vendor = "apple")]
const AA5_A_LZMA: &[u8] = &[
    0x5d, 0x00, 0x00, 0x80, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x34, 0x19,
    0x49, 0xee, 0x8d, 0xe9, 0x17, 0x89, 0x3a, 0x33, 0x5f, 0xfc, 0xaf, 0x40, 0x29, 0xd5, 0x5b, 0xa3,
    0x16, 0x6d, 0x5d, 0xca, 0x31, 0x50, 0x6d, 0xc3, 0x8e, 0x3d, 0xa1, 0x95, 0xcf, 0x86, 0xca, 0x94,
    0x9c, 0x18, 0x95, 0xfd, 0x2e, 0x8a, 0xa3, 0x77, 0xdf, 0xde, 0xbf, 0xa3, 0xff, 0xff, 0x18, 0x74,
    0x00, 0x00,
];

#[cfg(target_vendor = "apple")]
const AA5_TRUNC_XZ: &[u8] = &[0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00, 0x00, 0x04, 0xe6, 0xd6];

#[cfg(target_vendor = "apple")]
const AA5_EMPTY_XZ: &[u8] = &[
    0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00, 0x00, 0x04, 0xe6, 0xd6, 0xb4, 0x46, 0x00, 0x00, 0x00, 0x00,
    0x1c, 0xdf, 0x44, 0x21, 0x1f, 0xb6, 0xf3, 0x7d, 0x01, 0x00, 0x00, 0x00, 0x00, 0x04, 0x59, 0x5a,
];

#[cfg(target_vendor = "apple")]
const AA5_NONL_XZ: &[u8] = &[
    0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00, 0x00, 0x04, 0xe6, 0xd6, 0xb4, 0x46, 0x02, 0x00, 0x21, 0x01,
    0x16, 0x00, 0x00, 0x00, 0x74, 0x2f, 0xe5, 0xa3, 0x01, 0x00, 0x13, 0x6c, 0x61, 0x73, 0x74, 0x20,
    0x6c, 0x69, 0x6e, 0x65, 0x20, 0x6e, 0x6f, 0x20, 0x6e, 0x65, 0x77, 0x6c, 0x69, 0x6e, 0x65, 0x00,
    0x5e, 0x76, 0xe8, 0x7a, 0xa6, 0xcd, 0x53, 0x52, 0x00, 0x01, 0x2c, 0x14, 0xf8, 0x0a, 0x6d, 0x03,
    0x1f, 0xb6, 0xf3, 0x7d, 0x01, 0x00, 0x00, 0x00, 0x00, 0x04, 0x59, 0x5a,
];

#[cfg(target_vendor = "apple")]
const AA5_NONL_LZMA: &[u8] = &[
    0x5d, 0x00, 0x00, 0x80, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x36, 0x18,
    0x4a, 0xce, 0x1c, 0xf6, 0xe8, 0x2a, 0xf3, 0xea, 0xec, 0x32, 0x01, 0x9f, 0x98, 0x42, 0x18, 0xb7,
    0x11, 0xd8, 0x6e, 0x3f, 0x1f, 0xfb, 0x5b, 0x64, 0x00,
];

#[cfg(target_vendor = "apple")]
const AA5_BIN_XZ: &[u8] = &[
    0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00, 0x00, 0x04, 0xe6, 0xd6, 0xb4, 0x46, 0x02, 0x00, 0x21, 0x01,
    0x16, 0x00, 0x00, 0x00, 0x74, 0x2f, 0xe5, 0xa3, 0x01, 0x00, 0x0b, 0x68, 0x65, 0x6c, 0x6c, 0x6f,
    0x00, 0x77, 0x6f, 0x72, 0x6c, 0x64, 0x0a, 0x00, 0xba, 0x36, 0xf9, 0x16, 0x9e, 0x99, 0x55, 0x6e,
    0x00, 0x01, 0x24, 0x0c, 0xa6, 0x18, 0xd8, 0xd8, 0x1f, 0xb6, 0xf3, 0x7d, 0x01, 0x00, 0x00, 0x00,
    0x00, 0x04, 0x59, 0x5a,
];

#[cfg(target_vendor = "apple")]
const AA5_BIG_GZ: &[u8] = &[
    0x1f, 0x8b, 0x08, 0x00, 0x17, 0xc4, 0x2b, 0x6b, 0x02, 0xff, 0xed, 0xca, 0xb1, 0x09, 0x00, 0x21,
    0x10, 0x00, 0xc1, 0xdc, 0x2a, 0xae, 0x04, 0x5b, 0x52, 0x7c, 0xe4, 0x40, 0xc4, 0xfe, 0xa3, 0x87,
    0x0f, 0xbf, 0x05, 0x67, 0x93, 0x4d, 0xa6, 0xe7, 0x8c, 0x95, 0xfb, 0x89, 0xfa, 0x15, 0xa7, 0x8d,
    0x91, 0x7b, 0xfe, 0x5f, 0x3a, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71,
    0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c,
    0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7,
    0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71,
    0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c,
    0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7,
    0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71,
    0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c,
    0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7,
    0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71,
    0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c,
    0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7,
    0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71,
    0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c,
    0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7,
    0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71,
    0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c,
    0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7,
    0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71,
    0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c,
    0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7,
    0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71, 0x1c, 0xc7, 0x71,
    0xdc, 0xa5, 0xee, 0x05, 0x7d, 0xfd, 0x7a, 0x4c, 0xc0, 0xd4, 0x01, 0x00,
];

#[cfg(target_vendor = "apple")]
const AA5_BIG_XZ: &[u8] = &[
    0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00, 0x00, 0x04, 0xe6, 0xd6, 0xb4, 0x46, 0x02, 0x00, 0x21, 0x01,
    0x16, 0x00, 0x00, 0x00, 0x74, 0x2f, 0xe5, 0xa3, 0xe1, 0xd4, 0xbf, 0x00, 0x6e, 0x5d, 0x00, 0x31,
    0x1a, 0x49, 0x14, 0x96, 0x7a, 0x9c, 0xdd, 0x7e, 0x64, 0x3f, 0x82, 0x7f, 0xe2, 0x0e, 0xa3, 0x76,
    0xed, 0x28, 0x4f, 0x86, 0xa0, 0xbb, 0xae, 0x58, 0x8f, 0x3f, 0xe2, 0xa3, 0xe5, 0x08, 0xf7, 0xd8,
    0x1a, 0x4e, 0xee, 0xe2, 0xa7, 0x15, 0xd1, 0xc4, 0x78, 0xd1, 0x13, 0xb5, 0xf8, 0xf3, 0x77, 0xad,
    0x3b, 0x42, 0x6e, 0x7b, 0x35, 0x0b, 0xaf, 0xd5, 0x5c, 0xa1, 0xd0, 0x9f, 0xf7, 0x04, 0xc6, 0x1b,
    0x58, 0xa4, 0xf5, 0x74, 0xff, 0x20, 0xb6, 0x7d, 0x91, 0x13, 0x2e, 0x79, 0xe9, 0x67, 0xb9, 0x1b,
    0x19, 0xe5, 0x34, 0x0f, 0x69, 0x7e, 0xd4, 0x42, 0x8e, 0x73, 0x8f, 0x85, 0x45, 0xf0, 0x0c, 0xcf,
    0xd1, 0x1c, 0x5a, 0xa1, 0xb4, 0xa8, 0x0f, 0xf2, 0x3f, 0xe0, 0x8f, 0x80, 0x00, 0x00, 0x00, 0x00,
    0xde, 0x83, 0x78, 0x4f, 0xa7, 0xf1, 0x8f, 0x49, 0x00, 0x01, 0x8a, 0x01, 0xc0, 0xa9, 0x07, 0x00,
    0xfd, 0xd4, 0xbb, 0xae, 0xb1, 0xc4, 0x67, 0xfb, 0x02, 0x00, 0x00, 0x00, 0x00, 0x04, 0x59, 0x5a,
];

/// 3000 行重复文本（解压后 > 32K，多轮 refill）
#[cfg(target_vendor = "apple")]
fn aa5_big_text() -> Vec<u8> {
    let mut v = Vec::new();
    for i in 0..3000 {
        v.extend_from_slice(format!("big line {i:06} padding padding padding\n").as_bytes());
    }
    v
}

/// 隔离临时夹具目录（唯一名，测试间不互扰）
#[cfg(target_vendor = "apple")]
fn aa5_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("grep_rs_cli_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa5_gzip_hit_passthrough_and_modes() {
    let dir = aa5_dir("aa5_gz");
    let gz = dir.join("a.gz");
    std::fs::write(&gz, AA5_A_GZ).unwrap();
    let gzb = dir.join("garbage.gz");
    std::fs::write(&gzb, b"plain text not gzipped\n").unwrap();
    let p_gz = gz.to_str().unwrap().to_string();
    let p_gb = gzb.to_str().unwrap().to_string();
    // 命中（单文件 → hflag 裸行）
    let o = grep_file(&["-Z", "hello", &p_gz], b"");
    assert_out(&o, b"hello world\n", b"", 0);
    // -c / -n / -F / -q
    let o = grep_file(&["-Z", "-c", "hello", &p_gz], b"");
    assert_out(&o, b"1\n", b"", 0);
    let o = grep_file(&["-Z", "-n", "hello", &p_gz], b"");
    assert_out(&o, b"1:hello world\n", b"", 0);
    let o = grep_file(&["-Z", "-F", "world", &p_gz], b"");
    assert_out(&o, b"hello world\n", b"", 0);
    let o = grep_file(&["-Z", "-q", "hello", &p_gz], b"");
    assert_out(&o, b"", b"", 0);
    // gzread 直通：非 gzip 普通文件原样（file.c L118-120 注释语义）
    let o = grep_file(&["-Z", "plain", &p_gb], b"");
    assert_out(&o, b"plain text not gzipped\n", b"", 0);
    // stdin 管道 gz
    let o = grep(&["-Z", "hello"], AA5_A_GZ);
    assert_out(&o, b"hello world\n", b"", 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa5_bzip2_hit_magic_fallback_and_pipe_espipe() {
    let dir = aa5_dir("aa5_bz");
    let bz = dir.join("a.bz2");
    std::fs::write(&bz, AA5_A_BZ2).unwrap();
    let gb = dir.join("garbage.bz2");
    std::fs::write(&gb, b"plain text not bzip2\n").unwrap();
    let p_bz = bz.to_str().unwrap().to_string();
    let p_gb = gb.to_str().unwrap().to_string();
    // 命中
    let o = grep_file(&["-J", "third", &p_bz], b"");
    assert_out(&o, b"third line no newline-end\n", b"", 0);
    // 魔数错 → lseek(0) → 本文件恒 plain（file 重定向可 seek）
    let o = grep_file(&["-J", "plain", &p_gb], b"");
    assert_out(&o, b"plain text not bzip2\n", b"", 0);
    // stdin 管道 bz2 命中
    let o = grep(&["-J", "hello"], AA5_A_BZ2);
    assert_out(&o, b"hello world\n", b"", 0);
    // 管道 plain + -J：魔数回落 lseek(0) → ESPIPE → open 失败诊断，但
    // **stdin-only rc = !matched（file_err 忽略）→ 1**（grep.c __APPLE__）
    let o = grep(&["-J", "hello"], b"hello plain\n");
    assert_eq!(
        o.status.code(),
        Some(1),
        "stdin-only ignores file_err: {:?}",
        o.status
    );
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("Illegal seek"), "{err}");
    assert!(err.contains("(standard input)"), "{err}");
    // 管道 plain + -Z：gzread 直通无需 lseek → 命中原样数据 rc0
    let o = grep(&["-Z", "hello"], b"hello plain\n");
    assert_out(&o, b"hello plain\n", b"", 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa5_xz_hit_multistream_and_error_paths() {
    let dir = aa5_dir("aa5_xz");
    let xz = dir.join("a.xz");
    std::fs::write(&xz, AA5_A_XZ).unwrap();
    let multi = dir.join("multi.xz");
    std::fs::write(&multi, AA5_MULTI_XZ).unwrap();
    let trunc = dir.join("trunc.xz");
    std::fs::write(&trunc, AA5_TRUNC_XZ).unwrap();
    let empty = dir.join("empty.xz");
    std::fs::write(&empty, AA5_EMPTY_XZ).unwrap();
    let garbage = dir.join("garbage.xz");
    std::fs::write(&garbage, b"this is not xz data at all\n").unwrap();
    let p_xz = xz.to_str().unwrap().to_string();
    let p_multi = multi.to_str().unwrap().to_string();
    let p_trunc = trunc.to_str().unwrap().to_string();
    let p_empty = empty.to_str().unwrap().to_string();
    let p_garbage = garbage.to_str().unwrap().to_string();
    // 命中
    let o = grep_file(&["-X", "third", &p_xz], b"");
    assert_out(&o, b"third line no newline-end\n", b"", 0);
    // CONCATENATED 多流透明续接
    let o = grep_file(&["-X", "stream", &p_multi], b"");
    assert_out(&o, b"first stream\nsecond stream\n", b"", 0);
    // -m1 首匹配即停
    let o = grep_file(&["-X", "-m1", "stream", &p_multi], b"");
    assert_out(&o, b"first stream\n", b"", 0);
    // 截断流：早 refill 失败 → open 失败诊断 + rc2（文件操作数公式）
    let o = grep_file(&["-X", "hello", &p_trunc], b"");
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("trunc.xz"), "{err}");
    assert!(o.stdout.is_empty());
    // 垃圾数据：FORMAT_ERROR 同上
    let o = grep_file(&["-X", "hello", &p_garbage], b"");
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("garbage.xz"), "{err}");
    // 空流：干净 rc1（早 refill STREAM_END bufrem=0 → open 成功）
    let o = grep_file(&["-X", "hello", &p_empty], b"");
    assert_out(&o, b"", b"", 1);
    // 目录操作数：read(dirfd) EISDIR → 早 refill 失败 → 诊断 rc2
    let o = grep_file(&["-X", "hello", dir.to_str().unwrap()], b"");
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("Is a directory"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa5_lzma_alone_and_tail_line() {
    let dir = aa5_dir("aa5_lzma");
    let lz = dir.join("a.lzma");
    std::fs::write(&lz, AA5_A_LZMA).unwrap();
    let nonl = dir.join("nonl.lzma");
    std::fs::write(&nonl, AA5_NONL_LZMA).unwrap();
    let garbage = dir.join("garbage.lzma");
    std::fs::write(&garbage, b"not lzma either\n").unwrap();
    let p_lz = lz.to_str().unwrap().to_string();
    let p_nonl = nonl.to_str().unwrap().to_string();
    let p_garbage = garbage.to_str().unwrap().to_string();
    // 命中（lzma_alone_decoder，无 CONCATENATED）
    let o = grep_file(&["-M", "third", &p_lz], b"");
    assert_out(&o, b"third line no newline-end\n", b"", 0);
    // 无尾换行尾行存活（STREAM_END 后 FINISH 良性 → bufrem=0 → partial line）
    let o = grep_file(&["-M", "newline", &p_nonl], b"");
    assert_out(&o, b"last line no newline\n", b"", 0);
    // 垃圾数据 → rc2 诊断
    let o = grep_file(&["-M", "hello", &p_garbage], b"");
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("garbage.lzma"), "{err}");
    // stdin 管道 lzma
    let o = grep(&["-M", "hello"], AA5_A_LZMA);
    assert_out(&o, b"hello world\n", b"", 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa5_nonl_xz_binary_and_big_multirefill() {
    let dir = aa5_dir("aa5_bin_big");
    let nonl = dir.join("nonl.xz");
    std::fs::write(&nonl, AA5_NONL_XZ).unwrap();
    let binf = dir.join("bin.xz");
    std::fs::write(&binf, AA5_BIN_XZ).unwrap();
    let biggz = dir.join("big.gz");
    std::fs::write(&biggz, AA5_BIG_GZ).unwrap();
    let bigxz = dir.join("big.xz");
    std::fs::write(&bigxz, AA5_BIG_XZ).unwrap();
    let p_nonl = nonl.to_str().unwrap().to_string();
    let p_bin = binf.to_str().unwrap().to_string();
    let p_big_gz = biggz.to_str().unwrap().to_string();
    let p_big_xz = bigxz.to_str().unwrap().to_string();
    // xz 无尾换行尾行存活
    let o = grep_file(&["-X", "newline", &p_nonl], b"");
    assert_out(&o, b"last line no newline\n", b"", 0);
    // 解压后含 NUL → 二进制消息（stdout，AA-3 模型作用于解压后字节）
    let o = grep_file(&["-X", "hello", &p_bin], b"");
    let expect = format!("Binary file {p_bin} matches\n");
    assert_out(&o, expect.as_bytes(), b"", 0);
    // 大文件多轮 refill（解压后 126KB > 32K 窗口）
    let o = grep_file(&["-Z", "-c", "padding", &p_big_gz], b"");
    assert_out(&o, b"3000\n", b"", 0);
    let o = grep_file(&["-X", "-c", "padding", &p_big_xz], b"");
    assert_out(&o, b"3000\n", b"", 0);
    // 大文件全文命中行数（抽样断言防夹具漂移）
    let text = aa5_big_text();
    assert!(text.len() > 32768, "fixture must exceed refill window");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa5_stdin_xz_and_empty_input() {
    // stdin 管道 xz / 空输入
    let o = grep(&["-X", "hello"], AA5_A_XZ);
    assert_out(&o, b"hello world\n", b"", 0);
    // 空 stdin + -X：零字节输入 → lzma FINISH FORMAT_ERROR → open 失败
    // 诊断（errno 残值 0 → "Undefined error: 0"，与 Apple 逐字节一致——
    // probe-aa5 实测）；但 stdin-only rc = !matched → 1（file_err 忽略）
    let o = grep(&["-X", "hello"], b"");
    assert_eq!(o.status.code(), Some(1), "stdin-only ignores file_err");
    assert!(o.stdout.is_empty());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("(standard input)"), "{err}");
    // 空 stdin + -Z：gzread 0 字节 → refill 成功（nr=0 → bufrem=0）→ 干净 rc1
    let o = grep(&["-Z", "hello"], b"");
    assert_out(&o, b"", b"", 1);
    // 空 stdin + -J：bzip2 空流 → default 错误臂（非魔数回落——lseek 未达，
    // errno 残值 0）→ 诊断 + stdin-only rc1（probe-aa5 实测四格式两侧全一致）
    let o = grep(&["-J", "hello"], b"");
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("(standard input)"), "{err}");
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa5_mmap_ordering_and_mixed_behave() {
    let dir = aa5_dir("aa5_mmap");
    let gz = dir.join("a.gz");
    std::fs::write(&gz, AA5_A_GZ).unwrap();
    let bz = dir.join("a.bz2");
    std::fs::write(&bz, AA5_A_BZ2).unwrap();
    let plain = dir.join("plain.txt");
    std::fs::write(&plain, b"hello plain\n").unwrap();
    let p_gz = gz.to_str().unwrap().to_string();
    let p_bz = bz.to_str().unwrap().to_string();
    let p_plain = plain.to_str().unwrap().to_string();
    // last-wins：-Z 后 --mmap → MMAP 生效 → 解压整体跳过 → 读原始压缩字节
    let o = grep_file(&["-Z", "--mmap", "hello", &p_gz], b"");
    assert_out(&o, b"", b"", 1);
    // --mmap 后 -Z → GZIP 生效 → 解压命中
    let o = grep_file(&["--mmap", "-Z", "hello", &p_gz], b"");
    assert_out(&o, b"hello world\n", b"", 0);
    // 全局 filebehave 逐文件一致应用：a.bz2 被当 gz → 直通原始字节 → 无命中
    let o = grep_file(&["-Z", "hello", &p_gz, &p_bz], b"");
    let expect = format!("{p_gz}:hello world\n");
    assert_out(&o, expect.as_bytes(), b"", 0);
    // -u（Apple = FILE_MMAP，无可观测差异）：原始字节读取
    let o = grep_file(&["-u", "hello", &p_gz], b"");
    assert_out(&o, b"", b"", 1);
    // --mmap 常规文件：mmap 读 == 原样读
    let o = grep_file(&["--mmap", "hello", &p_plain], b"");
    assert_out(&o, b"hello plain\n", b"", 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_vendor = "apple")]
#[test]
fn aa5_file_operand_rc_formula_and_suppress() {
    let dir = aa5_dir("aa5_rc");
    let trunc = dir.join("trunc.xz");
    std::fs::write(&trunc, AA5_TRUNC_XZ).unwrap();
    let xz = dir.join("a.xz");
    std::fs::write(&xz, AA5_A_XZ).unwrap();
    let absent = dir.join("missing.gz");
    let p_trunc = trunc.to_str().unwrap().to_string();
    let p_xz = xz.to_str().unwrap().to_string();
    let p_absent = absent.to_str().unwrap().to_string();
    // 命中 + open 失败（文件操作数公式）：matched && file_err && !qflag → rc2
    let o = grep_file(&["-X", "hello", &p_trunc, &p_xz], b"");
    assert_eq!(o.status.code(), Some(2));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains(&format!("{p_xz}:hello world\n")), "{out}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("trunc.xz"), "{err}");
    // -s 抑制诊断但 rc 仍 2
    let o = grep_file(&["-X", "-s", "hello", &p_trunc], b"");
    assert_out(&o, b"", b"", 2);
    // 缺失文件 + -Z：常规 ENOENT 诊断 rc2
    let o = grep_file(&["-Z", "hello", &p_absent], b"");
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("No such file or directory"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}
