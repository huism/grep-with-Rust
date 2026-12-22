//! 差分测试（GREP_PROMPT 第 5.3/5.4 节）：同一环境、同一工作目录布局下
//! 分别启动 grep-rs 与参照 GNU grep，逐字节比较 stdout、stderr 与退出状态。
//!
//! 规则落实：
//! - 参照定位：`$GREP_RS_REF_GREP` → `/usr/bin/grep` → `/bin/grep`，并校验
//!   `--version` 含 "GNU grep"。**找不到参照时测试必须失败**（CI 中参照恒存在；
//!   PATH 上的 grep 可能是 ugrep 等非 GNU 实现，禁止用作基线）。
//! - 参数以数组传递（不拼接 shell）；stdin 相同；两程序在同一个隔离临时目录
//!   中顺序运行（同构夹具、相同相对文件名、独立打开的输入）。
//! - 环境隔离：env_clear 后仅设 PATH/LC_ALL=C/TERM=dumb，清除 GREP_OPTIONS、
//!   POSIXLY_CORRECT 等隐式影响。
//! - 比较：stdout/stderr 逐字节 + 退出码（或信号）；唯一允许的替换是已说明的
//!   动态字段——程序名前缀（argv[0] 全路径与 basename → `@PROG@`）。不做
//!   全局去空白、不排序、不忽略 stderr。
//! - 子进程超时（10s）：写 stdin、排空两路输出均在独立线程；超时后 kill 并
//!   回收进程、测试失败。
//!
//! 用例来源：T01–T18 夹具（GNU grep 3.11 实测核对）+ 批次 B 语义探测登记
//! （docs/COMPATIBILITY.md「参数解析语义」「输出与控制」「上下文」节）。
//! 已知差异（错误文案 D10 等）不在此层断言，登记于矩阵并关联 M4-T5。

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------
// 参照程序定位（必须失败而非跳过）
// ---------------------------------------------------------------------------

fn find_reference() -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("GREP_RS_REF_GREP") {
        if !p.is_empty() {
            candidates.push(PathBuf::from(p));
        }
    }
    candidates.push(PathBuf::from("/usr/bin/grep"));
    candidates.push(PathBuf::from("/bin/grep"));
    for path in &candidates {
        if !path.exists() {
            continue;
        }
        let out = Command::new(path)
            .arg("--version")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .output();
        if let Ok(o) = out {
            let text = String::from_utf8_lossy(&o.stdout);
            if text.contains("GNU grep") {
                return path.clone();
            }
        }
    }
    panic!(
        "未找到经身份验证的 GNU grep 参照程序（探测过: {:?}）。\n\
         差分测试必须有参照；请安装 GNU grep 或设置 GREP_RS_REF_GREP 绝对路径。\n\
         注意：PATH 上的 grep 可能是 ugrep 等非 GNU 实现，不得用作基线。",
        candidates
    );
}

fn our_binary() -> &'static OsStr {
    OsStr::new(env!("CARGO_BIN_EXE_grep-rs"))
}

// ---------------------------------------------------------------------------
// 子进程运行：线程写 stdin、排空双输出、超时 kill 回收
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct RunResult {
    status: String, // "code:N" 或 "signal:N"（可比较形式）
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn run_one(prog: &Path, args: &[&[u8]], stdin: &[u8], cwd: &Path) -> RunResult {
    let mut child = Command::new(prog)
        .args(args.iter().map(|a| OsStr::from_bytes(a)))
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("TERM", "dumb")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("spawn {:?}: {e}", prog));

    // 写 stdin（独立线程，避免大输入死锁；写完即关闭 → EOF）
    let stdin_data = stdin.to_vec();
    let mut child_stdin = child.stdin.take().expect("piped stdin");
    std::thread::spawn(move || {
        let _ = child_stdin.write_all(&stdin_data);
        // drop → 关闭写端
    });

    // 排空两路输出（各一线程 + mpsc，主线程限时收取）
    let (tx_out, rx_out) = mpsc::channel();
    let (tx_err, rx_err) = mpsc::channel();
    let mut child_stdout = child.stdout.take().expect("piped stdout");
    let mut child_stderr = child.stderr.take().expect("piped stderr");
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = child_stdout.read_to_end(&mut buf);
        let _ = tx_out.send(buf);
    });
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = child_stderr.read_to_end(&mut buf);
        let _ = tx_err.send(buf);
    });

    let stdout = match rx_out.recv_timeout(TIMEOUT) {
        Ok(b) => b,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            panic!("子进程超时（stdout 未在 {TIMEOUT:?} 内排空）: {prog:?}");
        }
    };
    let stderr = match rx_err.recv_timeout(TIMEOUT) {
        Ok(b) => b,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            panic!("子进程超时（stderr 未在 {TIMEOUT:?} 内排空）: {prog:?}");
        }
    };
    let status = match child.wait() {
        Ok(s) => s,
        Err(e) => panic!("wait {prog:?}: {e}"),
    };
    let status_str = if let Some(sig) = status.signal() {
        format!("signal:{sig}")
    } else {
        format!("code:{}", status.code().unwrap_or(-1))
    };
    RunResult {
        status: status_str,
        stdout,
        stderr,
    }
}

/// 程序名归一化：argv[0] 全路径与 basename → `@PROG@`（唯一允许的动态字段
/// 替换；GNU 诊断前缀用完整 argv[0]、Usage 行用 basename，实测登记）。
fn normalize(out: &[u8], prog: &Path) -> Vec<u8> {
    let full = prog.as_os_str().as_bytes();
    let base = prog
        .file_name()
        .map(|s| s.as_bytes().to_vec())
        .unwrap_or_default();
    let mut r = out.to_vec();
    if !full.is_empty() {
        r = replace_all(&r, full, b"@PROG@");
    }
    if !base.is_empty() {
        r = replace_all(&r, &base, b"@PROG@");
    }
    r
}

fn replace_all(hay: &[u8], needle: &[u8], repl: &[u8]) -> Vec<u8> {
    if needle.is_empty() {
        return hay.to_vec();
    }
    let mut out = Vec::with_capacity(hay.len());
    let mut i = 0;
    while i < hay.len() {
        if i + needle.len() <= hay.len() && &hay[i..i + needle.len()] == needle {
            out.extend_from_slice(repl);
            i += needle.len();
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 用例驱动
// ---------------------------------------------------------------------------

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "grep-rs-diff-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&p).expect("create temp dir");
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 运行一个差分用例：两程序在同一临时目录（同构夹具）顺序运行并比较。
fn diff_case(id: &str, args: &[&[u8]], stdin: &[u8], files: &[(&str, &[u8])]) {
    let tmp = TempDir::new(id);
    for (name, content) in files {
        std::fs::write(tmp.0.join(name), content).unwrap_or_else(|e| panic!("fixture {name}: {e}"));
    }
    // argv 以字节传递（支持非 UTF-8 夹具）
    let arg_refs: Vec<&[u8]> = args.to_vec();
    let ours = run_one(Path::new(our_binary()), &arg_refs, stdin, &tmp.0);
    let refg = find_reference();
    let theirs = run_one(&refg, &arg_refs, stdin, &tmp.0);

    let our_out = normalize(&ours.stdout, Path::new(our_binary()));
    let their_out = normalize(&theirs.stdout, &refg);
    let our_err = normalize(&ours.stderr, Path::new(our_binary()));
    let their_err = normalize(&theirs.stderr, &refg);

    let ctx = format!(
        "用例 {id}: args={:?} stdin={:?}\n参照: {:?}\n本方: {:?}",
        args,
        String::from_utf8_lossy(stdin),
        theirs,
        ours
    );
    assert_eq!(our_out, their_out, "stdout 差异\n{ctx}");
    assert_eq!(our_err, their_err, "stderr 差异\n{ctx}");
    assert_eq!(ours.status, theirs.status, "退出状态差异\n{ctx}");
}

// ---------------------------------------------------------------------------
// 夹具 T01–T18（GNU grep 3.11 实测核对；与 tests/data/fixtures.json 同源，
// 该 JSON 由 tools/verify_fixtures.py 独立复核，漂移会在任一层暴露）
// ---------------------------------------------------------------------------

fn s(x: &str) -> &[u8] {
    x.as_bytes()
}

/// 夹具用例：(ID, argv 字节, stdin 字节)。
type FixtureCase = (&'static str, Vec<&'static [u8]>, &'static [u8]);

#[test]
fn fixtures_t01_t18() {
    let cases: Vec<FixtureCase> = vec![
        ("T01", vec![s("hit")], b"miss\nhit\n"),
        ("T02", vec![s("hit")], b"miss\n"),
        ("T03", vec![s("-Fin"), s("a.b")], b"axb\nA.B\n"),
        ("T04", vec![s("-v"), s("-e"), s("")], b"a\n\n"),
        (
            "T05",
            vec![s("-x"), s("-e"), s("x"), s("-e"), s("y")],
            b"x\nxy\ny\n",
        ),
        ("T06", vec![s("--"), s("-n")], b"-n\nn\n"),
        ("T07", vec![s("-c"), s("x")], b"xx\nx\nz\n"),
        ("T08", vec![s("-q"), s("x")], b"x\n"),
        ("T09", vec![s("-G"), s("^\\(ab\\)\\1$")], b"abab\nab\n"),
        ("T10", vec![s("-Eo"), s("a|ab")], b"ab\n"),
        ("T11", vec![s("-o"), s("^")], b"abc\n"),
        ("T12", vec![s("-nbo"), s("ab")], b"x\nzab ab\n"),
        ("T13", vec![s("-n"), s("-C1"), s("x")], b"a\nx\nb\nx\nc\n"),
        ("T14", vec![s("-z"), s("b")], b"a\0b\nc\0"),
        ("T15", vec![s("-m1"), s("x")], b"x1\nx2\n"),
        ("T16", vec![s("x")], b"x"),
        ("T17", vec![s("-s"), s("x"), s("absent")], b""),
        ("T18", vec![s("-qs"), s("x"), s("absent"), s("-")], b"x\n"),
    ];
    for (id, args, stdin) in cases {
        diff_case(id, &args, stdin, &[]);
    }
}

// ---------------------------------------------------------------------------
// 批次 B 语义探测登记用例（docs/COMPATIBILITY.md）
// ---------------------------------------------------------------------------

#[test]
fn word_regexp_cases() {
    // 标点为词边界；下划线/字母数字为词字符（C locale 实测）
    diff_case(
        "W01",
        &[b"-w", b"foo"],
        b"foo,bar;foo.baz foo\nafoo\nfoo_foo\n_foo_\n",
        &[],
    );
    diff_case("W02", &[b"-w", b"-o", b"foo"], b"afoo foo\n", &[]);
    diff_case("W03", &[b"-w", b"-o", b"a*"], b"aaa\n", &[]);
    diff_case("W04", &[b"-w", b"-e", b""], b"a\n", &[]);
    diff_case("W05", &[b"-wo", b"ab|b"], b"abab\n", &[]); // BRE：| 字面量
    diff_case("W06", &[b"-w", b"-x", b"foo"], b"foo\nafoo\n", &[]);
}

#[test]
fn context_cases() {
    let gap = b"a\nx\nb\nc\nd\nx\ne\n";
    diff_case("C01", &[b"-C1", b"x"], gap, &[]);
    diff_case("C02", &[b"-C1", b"--group-separator=@@", b"x"], gap, &[]);
    diff_case("C03", &[b"-C1", b"--no-group-separator", b"x"], gap, &[]);
    diff_case("C04", &[b"-C1", b"x"], b"a\nx\nb\nc\nx\n", &[]); // 相邻合并
    diff_case("C05", &[b"-C1", b"-o", b"x"], b"a\nx\nb\nc\nd\nx\ne\n", &[]);
    diff_case(
        "C06",
        &[b"-C1", b"-o", b"-n", b"x"],
        b"a\nx\nb\nx\nc\n",
        &[],
    );
    diff_case("C07", &[b"-A1", b"-v", b"x"], b"a\nx\nb\n", &[]);
    diff_case("C08", &[b"-B1", b"-v", b"x"], b"a\nx\nb\n", &[]);
    diff_case("C09", &[b"-m1", b"-A2", b"x"], b"x\na\nb\nc\n", &[]);
    diff_case("C10", &[b"-m2", b"-A1", b"x"], b"x\na\nx\nb\nx\n", &[]);
    diff_case("C11", &[b"-m1", b"-C1", b"-n", b"x"], b"x\nx\ny\n", &[]);
    diff_case("C12", &[b"-m1", b"-A2", b"x"], b"x\na\nx\ny\nz\n", &[]);
    diff_case("C13", &[b"-2", b"x"], b"a\nx\nb\n", &[]); // -NUM 简写
    diff_case("C14", &[b"-2n", b"x"], b"a\nx\nb\n", &[]); // 简写+簇尾
    diff_case("C15", &[b"-A", b"2 ", b"x"], b"x\n", &[]); // 非法上下文值
    diff_case(
        "C16",
        &[b"-A", b"99999999999999999999", b"x"],
        b"x\ny\n",
        &[],
    );
    diff_case("C17", &[b"-C1", b"-T", b"x"], b"a\nx\nb\n", &[]);
    // 文件边界分隔（实测：前文件发过上下文行 → 新输入首组前 "--"）
    diff_case(
        "C18",
        &[b"-C1", b"x", b"a.txt", b"c.txt"],
        b"",
        &[("a.txt", b"x\nq\n"), ("c.txt", b"m\nx\n")],
    );
    diff_case(
        "C19",
        &[b"-C1", b"x", b"n.txt", b"c.txt"],
        b"",
        &[("n.txt", b"q\nq2\n"), ("c.txt", b"m\nx\n")],
    );
    diff_case("C20", &[b"-C1", b"-b", b"-n", b"x"], b"a\nx\nb\n", &[]);
}

#[test]
fn prefix_and_format_cases() {
    let fx: &[(&str, &[u8])] = &[("a.txt", b"x\nq\n"), ("b.txt", b"y\nz\n")];
    diff_case("P01", &[b"-n", b"x", b"a.txt", b"b.txt"], b"", fx);
    diff_case("P02", &[b"-H", b"x", b"a.txt"], b"", fx);
    diff_case("P03", &[b"-h", b"-H", b"x", b"a.txt", b"b.txt"], b"", fx);
    diff_case("P04", &[b"-H", b"-h", b"x", b"a.txt", b"b.txt"], b"", fx);
    diff_case("P05", &[b"-l", b"x", b"a.txt", b"b.txt"], b"", fx);
    diff_case("P06", &[b"-L", b"x", b"a.txt", b"b.txt"], b"", fx);
    diff_case("P07", &[b"-c", b"x", b"a.txt", b"b.txt"], b"", fx);
    diff_case("P08", &[b"-Z", b"-H", b"x", b"a.txt", b"b.txt"], b"", fx);
    diff_case("P09", &[b"-Z", b"-l", b"x", b"a.txt"], b"", fx);
    diff_case("P10", &[b"-T", b"-n", b"x", b"a.txt", b"b.txt"], b"", fx);
    diff_case(
        "P11",
        &[b"--label=LBL", b"-H", b"x", b"-", b"a.txt"],
        b"x\n",
        fx,
    );
    diff_case("P12", &[b"--label=", b"-H", b"x", b"-"], b"x\n", &[]);
    diff_case("P13", &[b"-H", b"x", b"-"], b"x\n", &[]);
    diff_case("P14", &[b"-x", b"a.txt"], b"", fx); // 单文件无前缀
    diff_case("P15", &[b"-bo", b"x", b"a.txt", b"b.txt"], b"", fx);
    diff_case("P16", &[b"-Hno", b"-b", b"zab"], b"zab ab\n", &[]);
}

#[test]
fn matcher_semantics_cases() {
    diff_case("M01", &[b"-Ex", b"foo|barfoo"], b"barfoo\n", &[]);
    diff_case("M02", &[b"-Exo", b"(ab)+"], b"abab\n", &[]);
    diff_case("M03", &[b"-x", b"-e", b"", b"-e", b"a"], b"a\n\nb\n", &[]);
    diff_case("M04", &[b"-v", b"-o", b"ab"], b"ab ab\n", &[]);
    diff_case("M05", &[b"-E", b"*a"], b"xa\n", &[]); // 前导星：警告+忽略（D7 处置）
    diff_case("M06", &[b"-E", b"***a"], b"a\n", &[]);
    diff_case("M07", &[b"-E", b"\\*a"], b"*a\n", &[]);
    diff_case("M08", &[b"-i", b"hello"], b"HELLO\nHello\n", &[]);
    diff_case("M09", &[b"-Fo", b"-e", b"a", b"-e", b"ab"], b"ab ab\n", &[]);
    diff_case("M10", &[b"-e", b"", b"-e", b"a"], b"a\nb\n", &[]);
    diff_case("M11", &[b"-x", b"-e", b"x", b"-e", b"xy"], b"x\nxy\n", &[]);
    diff_case("M12", &[b"-Eo", b"a|ab"], b"abab\nab\n", &[]);
    diff_case("M13", &[b"-G", b"a\\{2,3\\}"], b"aaaa\na\n", &[]);
    diff_case("M14", &[b"-o", b"x*"], b"aba\n", &[]);
}

#[test]
fn input_and_status_cases() {
    diff_case("I01", &[b"x"], b"x\r\ny\r\n", &[]); // CRLF 保留
    diff_case("I02", &[b"x$"], b"x\r\n", &[]); // $ 不匹配 CR 后
    diff_case("I03", &[b"x"], b"", &[]); // 空输入 → rc1
    diff_case("I04", &[b"x", b"-", b"-"], b"x\n", &[]); // 重复 -
    diff_case("I05", &[b"x", b"-", b"a.txt"], b"x\n", &[("a.txt", b"x\n")]);
    diff_case("I06", &[b"-q", b"x", b"absent", b"-"], b"x\n", &[]); // -q 命中即 0
    diff_case("I07", &[b"-q", b"x", b"absent2", b"-"], b"y\n", &[]); // -q 未命中+错误 → 2
    diff_case(
        "I08",
        &[b"x", b"absent3", b"a.txt"],
        b"",
        &[("a.txt", b"x\n")],
    ); // 错误优先
    diff_case("I09", &[b"-s", b"x", b"absent4"], b"", &[]);
    diff_case("I10", &[b"-z", b"b"], b"a\0b\nc\0", &[]);
    diff_case("I11", &[b"-z", b"-n", b"a"], b"a\0zz\n", &[]);
    diff_case("I12", &[b"-m0", b"x"], b"x\n", &[]); // -m0 短路
    diff_case(
        "I13",
        &[b"-m1", b"x", b"f1.txt", b"f2.txt"],
        b"",
        &[("f1.txt", b"x\nx\n"), ("f2.txt", b"x\n")],
    ); // -m 按输入计
    diff_case("I14", &[b"caf\xc3\xa9"], b"caf\xc3\xa9\n", &[]); // UTF-8 字节（C locale）
    diff_case("I15", &[b"-v", b"x"], b"a\nb\n", &[]);
    diff_case("I16", &[b"-cv", b"x"], b"x\nz\n", &[]);
}

#[test]
fn parse_error_cases() {
    // 解析/用法错误文案（除已登记差异 D10 正则错误文案外，其余应逐字节一致）
    diff_case("E01", &[b"--bogus", b"x"], b"", &[]);
    diff_case("E02", &[b"-Q", b"x"], b"", &[]);
    diff_case("E03", &[], b"", &[]); // 无模式 → Usage
    diff_case("E04", &[b"-e"], b"", &[]); // 短选项缺参
    diff_case("E05", &[b"--max-count"], b"", &[]); // 长选项缺参
    diff_case("E06", &[b"-EF", b"x"], b"x\n", &[]); // 冲突匹配器
    diff_case("E07", &[b"-m", b"abc", b"x"], b"x\n", &[]); // invalid max count
    diff_case("E08", &[b"-m", b"2x", b"x"], b"x\n", &[]);
    diff_case("E09", &[b"--binary-files=weird", b"x"], b"x\n", &[]);
    diff_case("E10", &[b"-D", b"bogus", b"x"], b"x\n", &[]);
    // 注：`--color=bogus`（GNU 怪癖：打印完整帮助 + rc0）不入差分——本项目
    // 帮助文本按提示词要求标明自身身份、不冒充 GNU 全文（差异 D10 登记，
    // M5-T2 文档阶段复核结构一致性）。
    diff_case("E12", &[b"-m", b"-1", b"x"], b"x\n", &[]); // 负数 → 无限
    diff_case("E13", &[b"-A", b"-1", b"x"], b"x\n", &[]); // 负上下文 → 错误
    diff_case("E14", &[b"--", b"--line-number"], b"x\n", &[]); // -- 后为模式
    diff_case("E15", &[b"-f", b"/tmp", b"x"], b"x\n", &[]); // -f 目录 → 错误
}

#[test]
fn traversal_and_pcre_are_clear_errors() {
    // 未实现功能必须明确报错（rc2），不得静默——与参照的行为差异已登记
    // （GNU 会执行遍历/PCRE），此处断言本方形态：rc=2 + 诊断非空。
    let cases: [(&str, Vec<&[u8]>); 4] = [
        ("X01", vec![b"-r", b"x"]),
        ("X02", vec![b"-R", b"x"]),
        ("X03", vec![b"-P", b"x"]),
        ("X04", vec![b"--include=*.c", b"x", b"a.txt"]),
    ];
    for (id, args) in cases {
        let tmp = TempDir::new(id);
        std::fs::write(tmp.0.join("a.txt"), b"x\n").unwrap();
        let ours = run_one(Path::new(our_binary()), &args, b"", &tmp.0);
        assert_eq!(ours.status, "code:2", "用例 {id} 应 rc=2: {ours:?}");
        assert!(!ours.stderr.is_empty(), "用例 {id} 应有诊断");
        let text = String::from_utf8_lossy(&ours.stderr);
        assert!(text.contains("not implemented"), "用例 {id}: {text}");
    }
}

// ---------------------------------------------------------------------------
// M2-T11：写错误 / SIGPIPE（GNU 3.11 实测登记，差异 D11 处置验证）
// ---------------------------------------------------------------------------

fn status_str(status: std::process::ExitStatus) -> String {
    if let Some(sig) = status.signal() {
        format!("signal:{sig}")
    } else {
        format!("code:{}", status.code().unwrap_or(-1))
    }
}

/// stdout 以管道运行：读满 `keep` 字节后关闭读端，模拟 `grep 大输出 | head`。
/// GNU 实测：进程以 SIGPIPE 终止（shell 侧 141）；本方 main.rs 恢复默认处置后
/// 必须一致。返回（可比较状态, 已读到的前缀字节）。
fn run_pipe_closed(
    prog: &Path,
    args: &[&[u8]],
    stdin: &[u8],
    cwd: &Path,
    keep: usize,
) -> (String, Vec<u8>) {
    let mut child = Command::new(prog)
        .args(args.iter().map(|a| OsStr::from_bytes(a)))
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("TERM", "dumb")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("spawn {:?}: {e}", prog));
    let stdin_data = stdin.to_vec();
    let mut cs = child.stdin.take().expect("piped stdin");
    std::thread::spawn(move || {
        let _ = cs.write_all(&stdin_data);
        // drop → 关闭写端（子进程先死后 EPIPE 被忽略）
    });
    let mut so = child.stdout.take().expect("piped stdout");
    let mut head = Vec::new();
    while head.len() < keep {
        let mut buf = [0u8; 4096];
        match so.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                head.extend_from_slice(&buf[..n]);
                if head.len() > keep {
                    head.truncate(keep);
                }
            }
            Err(_) => break,
        }
    }
    drop(so); // 关闭读端 → 子进程下一次写触发 SIGPIPE（默认处置）
    drop(child.stderr.take());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    let status = rx
        .recv_timeout(TIMEOUT)
        .unwrap_or_else(|_| panic!("子进程超时（SIGPIPE 未触发）: {prog:?}"))
        .expect("wait");
    (status_str(status), head)
}

/// 自定义 stdout/stderr 去向运行一次，返回（可比较状态, stderr 字节）。
/// stderr 为文件/设备时返回空字节（无法回收内容）。
fn run_custom(
    prog: &Path,
    args: &[&[u8]],
    stdin: &[u8],
    cwd: &Path,
    stdout: Stdio,
    stderr: Stdio,
) -> (String, Vec<u8>) {
    let mut child = Command::new(prog)
        .args(args.iter().map(|a| OsStr::from_bytes(a)))
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("TERM", "dumb")
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .unwrap_or_else(|e| panic!("spawn {:?}: {e}", prog));
    let stdin_data = stdin.to_vec();
    let mut cs = child.stdin.take().expect("piped stdin");
    std::thread::spawn(move || {
        let _ = cs.write_all(&stdin_data);
    });
    let es = child.stderr.take();
    let (txs, rx_status) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = txs.send(child.wait());
    });
    let err_rx = es.map(|mut es| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = es.read_to_end(&mut buf);
            let _ = tx.send(buf);
        });
        rx
    });
    let status = rx_status
        .recv_timeout(TIMEOUT)
        .unwrap_or_else(|_| panic!("子进程超时: {prog:?}"))
        .expect("wait");
    let stderr = match err_rx {
        Some(rx) => rx.recv_timeout(TIMEOUT).unwrap_or_default(),
        None => Vec::new(),
    };
    (status_str(status), stderr)
}

#[test]
fn closed_pipe_sigpipe_matches() {
    // GNU 实测：`grep 大输出 | head` → 进程以 SIGPIPE 终止（PIPESTATUS 141）。
    // Rust 运行时默认 SIGPIPE=SIG_IGN，main.rs 已恢复默认处置；本用例验证
    // 两侧同为 signal:13 且被 head 读走的前缀字节一致。
    let mut stdin_data = Vec::new();
    for i in 0..200_000u32 {
        stdin_data.extend_from_slice(format!("line{i} x\n").as_bytes());
    }
    let tmp = TempDir::new("sigpipe");
    let args: Vec<&[u8]> = vec![b"x"];
    let refg = find_reference();
    let (ref_status, ref_head) = run_pipe_closed(&refg, &args, &stdin_data, &tmp.0, 100);
    let (our_status, our_head) =
        run_pipe_closed(Path::new(our_binary()), &args, &stdin_data, &tmp.0, 100);
    assert_eq!(
        ref_status, "signal:13",
        "参照应以 SIGPIPE 终止: {ref_status}"
    );
    assert_eq!(our_status, ref_status, "SIGPIPE 终止状态不一致");
    assert_eq!(our_head, ref_head, "关闭前缀字节不一致");
}

/// /dev/full 为 Linux 特有设备；不存在的平台跳过本组用例（参照缺失不允许跳过，
/// 但设备可用性属环境能力，跳过时打印原因）。
fn devfull_available() -> bool {
    Path::new("/dev/full").exists()
}

fn devfull_stdio() -> Stdio {
    Stdio::from(
        std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .expect("open /dev/full"),
    )
}

#[test]
fn write_error_devfull_matches() {
    // GNU 实测：stdout → /dev/full → 一次性 `{prog}: write error:
    // No space left on device` + rc2；`-s` 不抑制该诊断（P2 探测）；
    // `-q` 无 stdout 输出 → rc0（P4 探测，另见差分 I06/T08 已覆盖 -q 语义）。
    if !devfull_available() {
        eprintln!("skip: /dev/full 在本平台不可用（环境能力，非参照缺失）");
        return;
    }
    let tmp = TempDir::new("devfull");
    let args: Vec<&[u8]> = vec![b"x"];
    let refg = find_reference();
    let (ref_status, ref_err) = run_custom(
        &refg,
        &args,
        b"x\n",
        &tmp.0,
        devfull_stdio(),
        Stdio::piped(),
    );
    let (our_status, our_err) = run_custom(
        Path::new(our_binary()),
        &args,
        b"x\n",
        &tmp.0,
        devfull_stdio(),
        Stdio::piped(),
    );
    assert_eq!(ref_status, "code:2", "参照应 rc=2: {ref_status}");
    assert_eq!(our_status, ref_status, "写错误退出码不一致");
    let ref_n = normalize(&ref_err, &refg);
    let our_n = normalize(&our_err, Path::new(our_binary()));
    // 防两侧同为空却“一致”：必须含实测诊断文本
    let text = String::from_utf8_lossy(&ref_n);
    assert!(
        text.contains("write error: No space left on device"),
        "参照诊断形态异常: {text:?}"
    );
    assert_eq!(our_n, ref_n, "写错误诊断不一致");
}

#[test]
fn stderr_write_error_does_not_change_rc() {
    // GNU 实测：stderr 写失败被忽略——P1：缺文件诊断写 /dev/full，错误状态
    // 仍在 → rc2；P5：无错误源 + stderr→/dev/full → rc0。本方 err 刷新失败
    // 一律忽略（runner.rs），行为必须一致。
    if !devfull_available() {
        eprintln!("skip: /dev/full 在本平台不可用（环境能力，非参照缺失）");
        return;
    }
    let tmp = TempDir::new("stderrfull");
    let refg = find_reference();
    // P1：错误源（缺文件）+ stderr→/dev/full → rc2
    let args1: Vec<&[u8]> = vec![b"x", b"absent-stderrfull"];
    let r1 = run_custom(
        &refg,
        &args1,
        b"x\n",
        &tmp.0,
        Stdio::null(),
        devfull_stdio(),
    );
    let o1 = run_custom(
        Path::new(our_binary()),
        &args1,
        b"x\n",
        &tmp.0,
        Stdio::null(),
        devfull_stdio(),
    );
    assert_eq!(r1.0, "code:2", "参照 P1 应 rc=2: {}", r1.0);
    assert_eq!(o1.0, r1.0, "P1 状态不一致（stderr 失败不应影响 rc）");
    // P5：无错误源 + stderr→/dev/full → rc0
    let args2: Vec<&[u8]> = vec![b"x"];
    let r2 = run_custom(
        &refg,
        &args2,
        b"x\n",
        &tmp.0,
        Stdio::null(),
        devfull_stdio(),
    );
    let o2 = run_custom(
        Path::new(our_binary()),
        &args2,
        b"x\n",
        &tmp.0,
        Stdio::null(),
        devfull_stdio(),
    );
    assert_eq!(r2.0, "code:0", "参照 P5 应 rc=0: {}", r2.0);
    assert_eq!(o2.0, r2.0, "P5 状态不一致");
}

// ---------------------------------------------------------------------------
// M3-T3：二进制检测（GNU 3.11 实测模型；探测 ID 见 COMPATIBILITY
// 「二进制检测实测语义基线」）。管道窗口为「读取时刻已可用」字节
// （时序相关，GNU 同样——Z92 登记），窗口边界用例一律用文件。
// ---------------------------------------------------------------------------

/// 规则 2 大文件：NUL 位于 ≥98304（窗口外）→ 行级粘滞语义。
fn rule2_data(line1: &[u8], filler: usize, tail: &[u8]) -> Vec<u8> {
    let mut data = line1.to_vec();
    data.extend_from_slice(&vec![b'q'; filler]);
    data.push(0);
    data.extend_from_slice(tail);
    data
}

#[test]
fn binary_detection_cases() {
    // 小 stdin（单读即全量，窗口=整输入 → 规则 1 语义，确定性）
    diff_case("B01", &[b"MATCH"], b"a\0b\nMATCH\n", &[]); // 命中 → 消息+rc0（P1）
    diff_case("B02", &[b"MATCH"], b"a\0b\nzz\n", &[]); // 无命中 → rc1 静默（P2）
    diff_case("B03", &[b"-c", b"f"], b"f\0f\0f\n", &[]); // 段计数（Z1）
    diff_case("B04", &[b"-c", b"-v", b"f"], b"f\0z\nzz\n", &[]); // -vc 段计数（Z29）
    diff_case("B05", &[b"-a", b"-c", b"f"], b"f\0f\0f\n", &[]); // -a 行计数（Z12）
    diff_case("B06", &[b"-a", b"f"], b"f\0f\0f\n", &[]); // -a 原样输出（Z12b/P35）
    diff_case("B07", &[b"-I", b"f"], b"f\0f\0f\n", &[]); // -I 命中 → 静默 rc1（P36）
    diff_case("B08", &[b"-I", b"-c", b"f"], b"f\0f\0f\n", &[]); // -I -c → 0（P36b）
    diff_case("B09", &[b"-q", b"f"], b"f\0f\0f\n", &[]); // -q → rc0 静默（P30）
    diff_case("B10", &[b"-l", b"MATCH"], b"a\0MATCH\n", &[]); // -l 列出（P28）
    diff_case("B11", &[b"-L", b"MATCH"], b"a\0b\nzz\n", &[]); // -L 无命中列出 rc1（C-L-bin2）
    diff_case("B12", &[b"-c", b""], b"f\0\n", &[]); // 空段计数（Z72）
    diff_case("B13", &[b"-c", b"-m2", b"f"], b"f\0f\0f\n", &[]); // -m 段限（Z21）
    diff_case("B13b", &[b"-c", b"-m1", b"f"], b"f\0f\0f\n", &[]); // -m1 段限 → "1"（计数尾必发）
    diff_case(
        "B13c",
        &[b"-c", b"-m1", b"x", b"f1.bin", b"f2.bin"],
        b"",
        &[("f1.bin", b"x\nx\n"), ("f2.bin", b"x\n")],
    ); // 多文件 -m 按输入计 + 计数尾
    diff_case("B13d", &[b"-a", b"-c", b"-m1", b"f"], b"f\nf\n", &[]); // -a 行限 → "1"
    diff_case("B14", &[b"-z", b"a"], b"a\0b\n", &[]); // -z 禁用检测（P45）
    diff_case("B15", &[b"--label=LBL", b"MATCH"], b"a\0MATCH\n", &[]); // stdin+label → 消息名 LBL（S-label）
    diff_case("B16", &[b"-A1", b"MATCH"], b"MATCH\na\0b\n", &[]); // 上下文 → 消息（P32）
    diff_case("B17", &[b"-o", b"MATCH"], b"a\0MATCH\n", &[]); // -o → 消息（P40）
    diff_case("B18", &[b"-n", b"MATCH"], b"a\0MATCH\n", &[]); // -n → 消息（P41）
    diff_case("B19", &[b"-s", b"MATCH"], b"a\0MATCH\n", &[]); // -s 不抑制消息（P39）
    diff_case("B20", &[b"-b", b"MATCH"], b"a\0MATCH\n", &[]); // -b → 消息（P48）
    diff_case(
        "B21",
        &[b"MATCH", b"f1.bin", b"absent-b"],
        b"",
        &[("f1.bin", b"a\0MATCH\n")],
    ); // 二进制+缺文件共存 rc2（G-mix-err）
    diff_case(
        "B22",
        &[b"MATCH", b"g1.bin", b"g2.bin"],
        b"",
        &[("g1.bin", b"a\0MATCH1\n"), ("g2.bin", b"b\0MATCH2\n")],
    ); // 双二进制 → 两条消息（D2）
    diff_case(
        "B23",
        &[b"--label=LBL", b"MATCH", b"f1.bin"],
        b"",
        &[("f1.bin", b"a\0MATCH\n")],
    ); // 文件+label → 消息用真实名（P43/F-label）
    diff_case("B24", &[b"-v", b"MATCH"], b"a\0MATCH\n", &[]); // -v 全命中 → 消息（P31）
    diff_case("B25", &[b"-v", b"MATCH"], b"a\0b\nzz\n", &[]); // -v 有选中 → 消息（C-v-bin0）
}

#[test]
fn binary_window_boundary_cases() {
    // R1 窗口边界（文件实测）：NUL@98303 → 二进制（追溯）；@98304 → 非追溯。
    let mk = |pos: usize| -> Vec<u8> {
        let mut data = vec![b'f'; pos + 10];
        data[0..6].copy_from_slice(b"MATCH\n");
        data[pos] = 0;
        data
    };
    let d303 = mk(98303);
    let d304 = mk(98304);
    diff_case("W98303", &[b"MATCH"], b"", &[("w.bin", d303.as_slice())]);
    diff_case("W98304", &[b"MATCH"], b"", &[("w.bin", d304.as_slice())]);
}

#[test]
fn binary_rule2_cases() {
    // R2 行级粘滞：标志前行正常发出；标志行起选中抑制；消息 = 标志后首个
    // 事件行（matched||sel；-v 下任何行皆事件行）。NUL 均 ≥98304。
    // X10：行1 干净命中发出；行2 命中+NUL → 抑制+消息
    diff_case(
        "R10",
        &[b"z"],
        b"",
        &[("x.bin", rule2_data(b"z\n", 100000, b"zqqqqq\n").as_slice())],
    );
    // X11：标志行无命中 → 无消息
    diff_case(
        "R11",
        &[b"z"],
        b"",
        &[("x.bin", rule2_data(b"z\n", 100000, b"qqqqq\n").as_slice())],
    );
    // X14：标志行在前（无命中），命中在后 → 消息
    diff_case(
        "R14",
        &[b"z"],
        b"",
        &[("x.bin", rule2_data(b"", 99998, b"q\nz\n").as_slice())],
    );
    // Z25 上下文：标志前 match+context 发出；标志后抑制 + 消息
    diff_case(
        "R25",
        &[b"-A1", b"f"],
        b"",
        &[(
            "x.bin",
            rule2_data(b"f\nctx\n", 99000, b"q\nf\n").as_slice(),
        )],
    );
    // Z32b：-I 行模式：标志前发出、rc1（EOF 覆盖）
    let z32 = rule2_data(b"f\n", 99000, b"q\n");
    diff_case("R32b", &[b"-I", b"f"], b"", &[("x.bin", z32.as_slice())]);
    diff_case(
        "R32c",
        &[b"-I", b"-c", b"f"],
        b"",
        &[("x.bin", z32.as_slice())],
    );
    diff_case(
        "R32l",
        &[b"-I", b"-l", b"f"],
        b"",
        &[("x.bin", z32.as_slice())],
    );
    diff_case(
        "R32L",
        &[b"-I", b"-L", b"f"],
        b"",
        &[("x.bin", z32.as_slice())],
    );
    // Z53c：-I -L 仅标志后命中 → 列出 rc1
    diff_case(
        "R53c",
        &[b"-I", b"-L", b"f"],
        b"",
        &[("x.bin", rule2_data(b"q\n", 99000, b"q\nf\n").as_slice())],
    );
    // Z42：-L 规则2 无命中 → 列出 rc1
    diff_case(
        "R42",
        &[b"-L", b"f"],
        b"",
        &[("x.bin", rule2_data(b"q\n", 99000, b"q\n").as_slice())],
    );
    // Z86：-v 规则2：标志前选中发出；标志行原始命中（排除）→ 消息仍发
    diff_case(
        "R86",
        &[b"-v", b"z"],
        b"",
        &[("x.bin", rule2_data(b"q\nz", 99000, b"q\nzz\n").as_slice())],
    );
    // Z36：-m1 规则2：标志前命中 → 早停无消息
    diff_case(
        "R36",
        &[b"-m1", b"f"],
        b"",
        &[("x.bin", rule2_data(b"f\n", 99000, b"f\n").as_slice())],
    );
    // Z34：-q -I 规则1（窗口二进制）→ rc1 静默
    diff_case(
        "R34",
        &[b"-q", b"-I", b"MATCH"],
        b"",
        &[("x.bin", b"a\0MATCH\n")],
    );
    // Z27c：规则2 默认 -c 段计数不受标志影响
    diff_case(
        "R27c",
        &[b"-c", b"f"],
        b"",
        &[("x.bin", rule2_data(b"q\n", 99000, b"f\n").as_slice())],
    );
}

#[test]
fn pattern_lf_split_cases() {
    // GNU 实测：位置/-e 模式按 \n 拆分为多模式（尾随 \n 产生空模式——
    // 与 -f 语义不对称，t1 vs t7b）；对 BRE/ERE/-F 与行/计数/-o 均生效。
    diff_case("S01", &[b"-c", b"a\nc"], b"a\nb\nc\n", &[]); // 拆 a,c → 2（F6-split）
    diff_case("S02", &[b"a\nc"], b"a\nb\nc\n", &[]); // 行模式发出 a/c 行（F6-line）
    diff_case("S03", &[b"-c", b"a\n"], b"a\nb\nc\n", &[]); // ["a",""] → 3（t1）
    diff_case("S04", &[b"-c", b"\n"], b"a\nb\nc\n", &[]); // ["",""] → 3（t2）
    diff_case("S05", &[b"-v", b"-e", b"a\nb"], b"a\nb\nc\n", &[]); // -v 拆分 → 选中 c（t9b）
    diff_case("S06", &[b"-E", b"-c", b"a\nc"], b"a\nb\nc\n", &[]); // ERE 拆分（F6-E）
    diff_case("S07", &[b"-F", b"-c", b"a\nc"], b"a\nb\nc\n", &[]); // -F 拆分（F6-F）
    diff_case(
        "S08",
        &[b"-c", b"-e", b"a\nb", b"-e", b"zz"],
        b"a\nb\nc\n",
        &[],
    ); // 多 -e 各自拆分（F6-multi）
    diff_case("S09", &[b"-o", b"x\ny"], b"xa\nbx\n", &[]); // -o 拆分区间（F7-o）
}
