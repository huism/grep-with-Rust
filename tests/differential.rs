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
    // 帮助文本按提示词要求标明自身身份、不冒充 GNU 全文（差异 D11 登记，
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
