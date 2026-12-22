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
    run_one_locale(prog, args, stdin, cwd, "C")
}

/// 同 run_one 但 LC_ALL=locale（UTF-8 locale 差分组用；locale 不可用时
/// 两侧同退化为 C——setlocale 失败行为一致，差分仍有效）。
fn run_one_locale(
    prog: &Path,
    args: &[&[u8]],
    stdin: &[u8],
    cwd: &Path,
    locale: &str,
) -> RunResult {
    run_one_env(prog, args, stdin, cwd, locale, &[])
}

/// run_one_locale + 附加环境变量注入（M2-T12 color 组：GREP_COLORS/
/// GREP_COLOR/TERM 等；覆盖同名基础变量——env 设置序在基础变量之后）。
fn run_one_env(
    prog: &Path,
    args: &[&[u8]],
    stdin: &[u8],
    cwd: &Path,
    locale: &str,
    extra: &[(&str, &str)],
) -> RunResult {
    let mut cmd = Command::new(prog);
    cmd.args(args.iter().map(|a| OsStr::from_bytes(a)))
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", locale)
        .env("TERM", "dumb")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in extra {
        cmd.env(k, v);
    }
    let mut child = cmd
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

// ---------------------------------------------------------------------------
// M4-T3：ERE 花括号/操作符两阶段管线（GNU 3.11 lib/dfa.c + lib/regcomp.c +
// src/dfasearch.c 源码核对 + 探测矩阵，差异 D4/D7 处置验证）。
// 排除项：stage-1 致命错误的文案包装差异（D9，M4-T5 复核）——如 `a{}`、
// `a{2,1}`、`a{32768}`、`{[}`、`-e {2} -e a{2,1}`；前导/锚后花括号的
// `-o`/`-b` 区间（stage-1/stage-2 分叉已登记）。
// ---------------------------------------------------------------------------

#[test]
fn ere_brace_operator_cases() {
    let zzz: &[u8] = b"zzz\n";
    let flit: &[u8] = b"{}\n{2}\n{2x}\n";
    let fabc: &[u8] = b"abccc\nabc\n";
    let faa: &[u8] = b"aa\n";
    let fempty: &[u8] = b"\n";
    let fxy: &[u8] = b"xy\n";
    let fab: &[u8] = b"ab\n";
    let fzx: &[u8] = b"zxsx\n";
    let fxx: &[u8] = b"xx\n";
    let flitcar: &[u8] = b"a^b\n";
    let flitol: &[u8] = b"x$y\n";

    // 前导有效区间：警告 + 退化空匹配（选择一切记录）
    diff_case("B01", &[b"-E", b"-e", b"{2}"], b"", &[("f", zzz)]);
    diff_case(
        "B02",
        &[b"-E", b"-e", b"{2}", b"-e", b"{2}"],
        b"",
        &[("f", zzz)],
    ); // 去重 → 1 警告
    diff_case(
        "B03",
        &[b"-E", b"-e", b"{2}", b"-e", b"{3}"],
        b"",
        &[("f", zzz)],
    ); // 2 警告
    diff_case("B04", &[b"-E", b"-e", b"{2}{3}"], b"", &[("f", zzz)]); // 第二个非前导
    diff_case("B05", &[b"-E", b"-e", b"{2}abc"], b"", &[("f", fabc)]);
    diff_case("B06", &[b"-E", b"-e", b"{2}abc{3}"], b"", &[("f", fabc)]); // ≡ abccc
    diff_case("B07", &[b"-E", b"-e", b"{0}abc"], b"", &[("f", fabc)]);
    diff_case("B08", &[b"-E", b"-e", b"{2,}abc"], b"", &[("f", fabc)]);
    diff_case("B09", &[b"-E", b"-e", b"{999,}"], b"", &[("f", zzz)]);
    diff_case("B10", &[b"-E", b"-e", b"{,}"], b"", &[("f", zzz)]);
    diff_case("B11", &[b"-E", b"-e", b"{,3}"], b"", &[("f", zzz)]);
    diff_case("B12", &[b"-E", b"-e", b"{0}"], b"", &[("f", zzz)]);
    diff_case("B13", &[b"-E", b"-e", b"{32768}"], b"", &[("f", zzz)]); // 警告 + 小写溢出 rc2
    diff_case("B14", &[b"-E", b"-e", b"{99999}"], b"", &[("f", zzz)]); // 数字饱和 32768
    diff_case("B15", &[b"-E", b"-e", b"{2,32768}"], b"", &[("f", zzz)]);
    diff_case("B16", &[b"-E", b"-e", b"{32767}"], b"", &[("f", zzz)]); // 边界：不溢出
    diff_case("B17", &[b"-E", b"-e", b"{2,32767}"], b"", &[("f", zzz)]);
    diff_case("B18", &[b"-E", b"-e", b"^{2}"], b"", &[("f", zzz)]); // 锚不清 laststart
    diff_case(
        "B19",
        &[b"-E", b"-e", b"{2}", b"-e", b"{32768}"],
        b"",
        &[("f", zzz)],
    ); // 2 警告 + 错误
    diff_case(
        "B20",
        &[b"-E", b"-e", b"{32768}", b"-e", b"{2}"],
        b"",
        &[("f", zzz)],
    ); // die 停止后续
    diff_case("B21", &[b"-E", b"-e", b"{2}"], b"zzz\n", &[]); // stdin
    diff_case("B22", &[b"-c", b"-E", b"-e", b"{2}"], b"", &[("f", faa)]);
    diff_case("B23", &[b"-v", b"-E", b"-e", b"{2}"], b"", &[("f", zzz)]);
    diff_case("B24", &[b"-x", b"-E", b"-e", b"{2}"], b"", &[("f", fempty)]);
    diff_case("B25", &[b"-w", b"-E", b"-e", b"{2}"], b"", &[("f", zzz)]);
    diff_case("B26", &[b"-s", b"-E", b"-e", b"{2}"], b"", &[("f", zzz)]); // -s 不抑制警告
    diff_case("B27", &[b"-q", b"-E", b"-e", b"{2}"], b"", &[("f", zzz)]); // -q 不抑制警告
    diff_case(
        "B28",
        &[b"-E", b"-f", b"p"],
        b"",
        &[("f", zzz), ("p", b"{2}\n")],
    );

    // 字面量/回退形态（无警告）：stage-2 RE_INVALID_INTERVAL_ORD → normal_char
    diff_case(
        "B29",
        &[b"-E", b"-e", b"{999...}"],
        b"",
        &[("f", b"{999...}\n")],
    );
    diff_case("B30", &[b"-E", b"-e", b"{999...}"], b"", &[("f", zzz)]);
    diff_case("B31", &[b"-E", b"-e", b"{999...,}"], b"", &[("f", zzz)]);
    diff_case("B32", &[b"-E", b"-e", b"{2,999...}"], b"", &[("f", zzz)]);
    diff_case("B33", &[b"-E", b"-e", b"{2x}"], b"", &[("f", flit)]);
    diff_case("B34", &[b"-E", b"-e", b"{}"], b"", &[("f", flit)]); // stage-1 丢弃前导 `{` → 字面量
    diff_case("B35", &[b"-E", b"-e", b"{2, 3}"], b"", &[("f", zzz)]);
    diff_case("B36", &[b"-E", b"-e", b"{ 2}"], b"", &[("f", zzz)]);
    diff_case("B37", &[b"-E", b"-e", b"{2,3x}"], b"", &[("f", zzz)]);
    diff_case("B38", &[b"-E", b"-e", b"{"], b"", &[("f", zzz)]);
    diff_case("B39", &[b"-E", b"-e", b"{2"], b"", &[("f", zzz)]);
    diff_case("B40", &[b"-E", b"-e", b"{2,1}"], b"", &[("f", zzz)]);
    diff_case("B41", &[b"-E", b"-e", b"{2,3,4}"], b"", &[("f", zzz)]);
    diff_case("B41b", &[b"-E", b"-e", b"{2*}"], b"", &[("f", zzz)]);

    // 非前导 {0}/{0,0} 退化：glibc parse_dup_op 释放前件 ≡ dfa.c closure 移除
    diff_case("B42", &[b"-E", b"-e", b"a{0}"], b"", &[("f", zzz)]);
    diff_case("B43", &[b"-E", b"-e", b"ab{0}"], b"", &[("f", b"a\n")]);
    diff_case("B44", &[b"-E", b"-e", b"ab{0}"], b"", &[("f", b"b\n")]);
    diff_case("B45", &[b"-E", b"-e", b"a{0}b"], b"", &[("f", b"b\n")]);
    // 注：`a{2,32767}` 边界区间两端一致（探测手动核对 MATCH：rc0 命中 "aa"），
    // 但 GNU 大区间树展开超差分 harness 10s 超时——不入自动矩阵。
    diff_case("B47", &[b"-E", b"-e", b"a{2}"], b"", &[("f", faa)]);

    // 前导操作符：警告 + 剥离（退化忽略）
    diff_case("B48", &[b"-E", b"-e", b"*x"], b"", &[("f", zzz)]);
    diff_case("B49", &[b"-E", b"-e", b"+x"], b"", &[("f", zzz)]);
    diff_case("B50", &[b"-E", b"-e", b"?x"], b"", &[("f", zzz)]);
    diff_case("B51", &[b"-E", b"-e", b"*+x"], b"", &[("f", zzz)]); // 2 警告
    diff_case("B52", &[b"-E", b"-e", b"^+x"], b"", &[("f", zzz)]); // 锚不清 laststart
    diff_case("B53", &[b"-E", b"-e", b"*"], b"", &[("f", zzz)]); // 单独 ≡ 空匹配
    diff_case("B54", &[b"-E", b"-e", b"({2})"], b"", &[("f", zzz)]);
    diff_case("B55", &[b"-E", b"-e", b"a|{2}"], b"", &[("f", zzz)]);
    diff_case("B56", &[b"-E", b"-e", b"(|{2})"], b"", &[("f", zzz)]);

    // 锚后段族（ERE 锚恒锚；stage-1 剥离段首操作符/花括号，无 stage-1 错误）：
    // `*`/`?` 链 → ε 移除锚；`+`/`{n≥1}` → 保留锚；`{0}` 族 → ε；溢出 → 小写错误
    diff_case("B57", &[b"-E", b"-e", b"x$*y"], b"", &[("f", fxy)]);
    diff_case("B58", &[b"-E", b"-e", b"x$?y"], b"", &[("f", fxy)]);
    diff_case("B59", &[b"-E", b"-e", b"x$+y"], b"", &[("f", fxy)]);
    diff_case("B60", &[b"-E", b"-e", b"x$+"], b"", &[("f", fxx)]); // ≡ x 行尾
    diff_case("B61", &[b"-E", b"-e", b"x${2}"], b"", &[("f", fxx)]);
    diff_case("B62", &[b"-E", b"-e", b"x${2}y"], b"", &[("f", fxy)]);
    diff_case("B63", &[b"-E", b"-e", b"x${0}y"], b"", &[("f", fxy)]);
    diff_case("B64", &[b"-E", b"-e", b"x${0}"], b"", &[("f", fxx)]);
    diff_case("B65", &[b"-E", b"-e", b"x${0,3}y"], b"", &[("f", fxy)]);
    diff_case("B66", &[b"-E", b"-e", b"x${2,}y"], b"", &[("f", fxy)]);
    diff_case("B67", &[b"-E", b"-e", b"x${1,2}y"], b"", &[("f", fxy)]);
    diff_case("B68", &[b"-E", b"-e", b"x$**y"], b"", &[("f", fxy)]);
    diff_case("B69", &[b"-E", b"-e", b"x$+*y"], b"", &[("f", fxy)]);
    diff_case("B70", &[b"-E", b"-e", b"^*x"], b"", &[("f", fzx)]); // 警告 + ε ≡ x 任意处
    diff_case("B71", &[b"-E", b"-e", b"^?x"], b"", &[("f", fzx)]);
    diff_case("B72", &[b"-E", b"-e", b"^+x"], b"", &[("f", fzx)]); // ≡ ^x
    diff_case("B73", &[b"-E", b"-e", b"a^*b"], b"", &[("f", fab)]);
    diff_case("B74", &[b"-E", b"-e", b"a^+b"], b"", &[("f", fab)]);
    diff_case("B75", &[b"-E", b"-e", b"(^*x)"], b"", &[("f", fzx)]); // 组内 laststart
    diff_case("B76", &[b"-E", b"-e", b"a|^*x"], b"", &[("f", fzx)]);
    diff_case("B77", &[b"-E", b"-e", b"x${32768}y"], b"", &[("f", fxy)]); // 小写溢出无警告
    diff_case("B78", &[b"-E", b"-e", b"x${32768}"], b"", &[("f", fxx)]);
    diff_case("B79", &[b"-E", b"-e", b"x${2,32768}y"], b"", &[("f", fxy)]);
    diff_case("B80", &[b"-E", b"-e", b"x${2x}y"], b"", &[("f", fxy)]); // 无效 → 字面量（断链）
    diff_case("B81", &[b"-E", b"-e", b"a${999...}b"], b"", &[("f", fab)]);
    diff_case("B82", &[b"-E", b"-e", b"x$$y"], b"", &[("f", fxy)]); // 双锚永不匹配
    diff_case("B83", &[b"-E", b"-e", b"a^b"], b"", &[("f", flitcar)]); // 中段 ^ = 锚（非字面量）
    diff_case("B84", &[b"-E", b"-e", b"x$y"], b"", &[("f", flitol)]);
    diff_case("B85", &[b"-E", b"-e", b"x^^y"], b"", &[("f", flitol)]);

    // BRE/-F：花括号/操作符均字面量（不归一化、无警告）
    diff_case("B86", &[b"-G", b"-e", b"{2}"], b"", &[("f", flit)]);
    diff_case("B87", &[b"-G", b"-e", b"{2}"], b"", &[("f", zzz)]);
    diff_case("B88", &[b"-F", b"-e", b"{2}"], b"", &[("f", flit)]);
    diff_case("B89", &[b"-G", b"-e", b"a^b"], b"", &[("f", flitcar)]); // BRE 中段 ^ 字面量
    diff_case("B90", &[b"-G", b"-e", b"x$y"], b"", &[("f", flitol)]);
}

// ---------------------------------------------------------------------------
// M4-T3：长选项缩写/歧义/等价解析与 -u 警告（glibc getopt_long 规则实测 +
// src/grep.c long_options 表核对，差异 D8 处置验证）。歧义消息含完整 token
// （带 =值）与候选列表（排除与首匹配等价的项）；Usage/Try 行 basename 归一。
// ---------------------------------------------------------------------------

#[test]
fn long_abbrev_cases() {
    let zzz: &[u8] = b"zzz\n";
    let flit: &[u8] = b"{2}\n";
    let f2a: &[u8] = b"aa\naa\n";

    // 歧义缩写（消息逐字节对照）
    diff_case("A01", &[b"--c", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A02", &[b"--f", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A03", &[b"--i", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A04", &[b"--l", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A05", &[b"--line", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A06", &[b"--nul", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A07", &[b"--excl=x", b"f"], b"", &[("f", zzz)]); // 消息含完整 token（带 =值）
    diff_case("A08", &[b"--bin", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A09", &[b"--w", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A10", &[b"--r", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A11", &[b"--d", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A12", &[b"--=x", b"f"], b"", &[("f", zzz)]); // 空前缀 → 全表 50 项

    // 缺参：消息用解析后全名；no_argument +  Attached 值 → doesn't allow
    diff_case("A13", &[b"--max-c"], b"", &[]);
    diff_case("A14", &[b"--lab"], b"", &[]);
    diff_case("A15", &[b"--incl"], b"", &[]);
    diff_case("A16", &[b"--count=1"], b"", &[]);

    // 等价缩写解析（color/colour；fixed-regexp/fixed-strings）
    diff_case("A17", &[b"--colo", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A18", &[b"--fix", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A19", &[b"--fixed-s", b"x", b"f"], b"", &[("f", zzz)]);

    // 唯一前缀/精确/值消费怪癖
    diff_case("A20", &[b"--q", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A21", &[b"--s", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A22", &[b"--no-mess", b"x", b"nofile"], b"", &[("f", zzz)]); // rc2 无消息
    diff_case("A23", &[b"--direc=rec", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A24", &[b"--max-c", b"1", b"a", b"f2"], b"", &[("f2", f2a)]);
    diff_case("A25", &[b"--label", b"-n", b"x", b"f"], b"", &[("f", zzz)]); // 消费下一 argv（dash-like）
    diff_case("A26", &[b"--binary", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case(
        "A27",
        &[b"--fixed-regexp", b"{2}", b"f"],
        b"",
        &[("f", flit)],
    );
    diff_case("A28", &[b"--rec", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A29", &[b"--byte", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A30", &[b"--con", b"x", b"f"], b"", &[("f", zzz)]); // context 消费 x → 非法长度

    // -u 遗留选项警告（每次出现一条；-s/-q 不抑制）
    diff_case("A31", &[b"-u", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A32", &[b"-uu", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A33", &[b"-s", b"-u", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("A34", &[b"-u"], b"", &[]); // 警告 + usage rc2
    diff_case("A35", &[b"--unix-by", b"x", b"f"], b"", &[("f", zzz)]);
}

// ---------------------------------------------------------------------------
// M4-T3：-d/--directories 的 GNU argmatch 语义（lib/argmatch.c 源码 + 实测）：
// 精确优先（表序）；唯一前缀采用；多前缀 ambiguous；零个 invalid；大小写敏感；
// 空值 ambiguous。消息引用随 locale（LC_ALL=C → ASCII '；UTF-8 → ‘ ’），
// 转义：右 quote `\'`、控制字节三位八进制、\t 等命定转义（quotearg 规则）。
// ---------------------------------------------------------------------------

#[test]
fn dir_action_argmatch_cases() {
    let zzz: &[u8] = b"zzz\n";
    diff_case("DA01", &[b"-d", b"bogus", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("DA02", &[b"-d", b"r", b"x", b"f"], b"", &[("f", zzz)]); // read/recurse → ambiguous
    diff_case("DA03", &[b"-d", b"", b"x", b"f"], b"", &[("f", zzz)]); // 空前缀命中全部 → ambiguous
    diff_case("DA04", &[b"-d", b"re", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("DA05", &[b"-d", b"READ", b"x", b"f"], b"", &[("f", zzz)]); // 大小写敏感 → invalid
    diff_case("DA06", &[b"-d", b"rec", b"x", b"f"], b"", &[("f", zzz)]); // 唯一前缀
    diff_case("DA07", &[b"-d", b"rea", b"x", b"f"], b"", &[("f", zzz)]); // 仅 read 前缀
    diff_case("DA08", &[b"-d", b"s", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case("DA09", &[b"-d", b"ski", b"x", b"f"], b"", &[("f", zzz)]);
    diff_case(
        "DA10",
        &[b"--directories=bogus", b"x", b"f"],
        b"",
        &[("f", zzz)],
    );
    diff_case("DA11", &[b"-d", b"a'b", b"x", b"f"], b"", &[("f", zzz)]); // 右 quote 转义 \'
    diff_case("DA12", &[b"-d", b"\x01", b"x", b"f"], b"", &[("f", zzz)]); // \001 八进制
    diff_case("DA13", &[b"-d", b"\x7f", b"x", b"f"], b"", &[("f", zzz)]); // \177
    diff_case("DA14", &[b"-d", b"\t", b"x", b"f"], b"", &[("f", zzz)]); // \t 命定转义
    diff_case(
        "DA15",
        &[b"-d", b"\xc3\xa9", b"x", b"f"],
        b"",
        &[("f", zzz)],
    ); // C locale → \303\251
}

// 历史注记：原 X01–X04「遍历/PCRE 明确报错」断言已失效——遍历（traversal_*
// 组）与 `-P`（pcre_* 组）均已实现并差分对照。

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

// ---------------------------------------------------------------------------
// M3-T1/T2：目录遍历与过滤器（GNU grep 3.11 实测模型；探测证据登记于
// docs/COMPATIBILITY.md「目录遍历实测语义基线」：H/T/G/F 系列）。
// 夹具树在同构临时目录中构建（项目安全边界：隔离目录 + 合成数据）；
// 两侧程序在同一目录顺序运行 → readdir 顺序一致 → 输出可逐字节比较。
// ---------------------------------------------------------------------------

fn noop(_root: &Path) {}

/// 遍历差分用例：files（相对名，自动建父目录）+ setup/teardown 闭包
/// （符号链接/FIFO/socket/权限位/嵌套），两程序顺序运行并比较。
/// teardown 在比较前恢复夹具（如权限位），保证 TempDir 清理成功。
fn diff_tree(
    id: &str,
    args: &[&[u8]],
    stdin: &[u8],
    files: &[(&str, &[u8])],
    setup: impl Fn(&Path),
    teardown: impl Fn(&Path),
) {
    let tmp = TempDir::new(id);
    for (name, content) in files {
        let p = tmp.0.join(name);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("mkdir {name}: {e}"));
        }
        std::fs::write(&p, content).unwrap_or_else(|e| panic!("fixture {name}: {e}"));
    }
    setup(&tmp.0);
    let arg_refs: Vec<&[u8]> = args.to_vec();
    let ours = run_one(Path::new(our_binary()), &arg_refs, stdin, &tmp.0);
    let refg = find_reference();
    let theirs = run_one(&refg, &arg_refs, stdin, &tmp.0);
    teardown(&tmp.0);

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

fn symlink_at(root: &Path, link: &str, target: &str) {
    std::os::unix::fs::symlink(target, root.join(link)).unwrap();
}

/// FIFO 夹具（libc::mkfifo；隔离临时目录内）。
fn mkfifo_at(root: &Path, path: &str) {
    let c = std::ffi::CString::new(root.join(path).as_os_str().as_bytes()).unwrap();
    // SAFETY: mkfifo 为纯文件系统接口调用；参数为合法 C 字符串，路径为
    // 隔离临时目录内子路径。
    let rc = unsafe { libc::mkfifo(c.as_ptr(), 0o644) };
    assert_eq!(rc, 0, "mkfifo {path}");
}

#[test]
fn traversal_recursive_basics() {
    // T-01/T-07：无操作数 -r → 遍历 cwd（F12 实测：相对名、递归前缀、
    // 隐藏条目包含、深度无限制——F09）。readdir 顺序两侧一致 → 可逐字节比。
    let cwd_files: &[(&str, &[u8])] = &[
        ("f1.txt", b"MATCH1\n"),
        ("f2.txt", b"no\n"),
        ("sub/f3.txt", b"MATCH3\n"),
        ("sub/deep/f4.txt", b"MATCH4\n"),
        (".hidden/f5.txt", b"MATCH5\n"),
    ];
    diff_tree("T-01", &[s("-r"), s("MATCH")], b"", cwd_files, noop, noop);
    // T-02：-R 同树（无符号链接 → 与 -r 相同语义）
    let t02: &[(&str, &[u8])] = &[("f1.txt", b"MATCH1\n"), ("sub/f3.txt", b"MATCH3\n")];
    diff_tree("T-02", &[s("-R"), s("MATCH")], b"", t02, noop, noop);

    let tree: &[(&str, &[u8])] = &[
        ("tree/a.txt", b"MATCHa\n"),
        ("tree/b.txt", b"no\n"),
        ("tree/sub/c.txt", b"MATCHc\n"),
    ];
    // T-03：显式目录操作数（H10/T09：遍历 + 前缀 H65b）
    diff_tree(
        "T-03",
        &[s("-r"), s("MATCH"), s("tree")],
        b"",
        tree,
        noop,
        noop,
    );
    // T-04：-h/-H 前缀覆盖（H74/H81/H82 实测）
    diff_tree(
        "T-04",
        &[s("-r"), s("-h"), s("MATCH"), s("tree")],
        b"",
        tree,
        noop,
        noop,
    );
    diff_tree(
        "T-04b",
        &[s("-r"), s("-H"), s("MATCH"), s("tree")],
        b"",
        tree,
        noop,
        noop,
    );
    // T-05：-l/-L/-c 逐文件语义
    diff_tree(
        "T-05",
        &[s("-rl"), s("MATCH"), s("tree")],
        b"",
        tree,
        noop,
        noop,
    );
    diff_tree(
        "T-05b",
        &[s("-rL"), s("MATCH"), s("tree")],
        b"",
        tree,
        noop,
        noop,
    );
    diff_tree(
        "T-05c",
        &[s("-rc"), s("MATCH"), s("tree")],
        b"",
        tree,
        noop,
        noop,
    );
    // T-06：-q 早退（rc0 静默；无不可读目录——H69 流式语义见登记）
    diff_tree(
        "T-06",
        &[s("-rq"), s("MATCH"), s("tree")],
        b"",
        tree,
        noop,
        noop,
    );
    // T-08：尾随斜杠操作数（H27 实测："tree/" → "tree/a.txt" 单分隔符）
    diff_tree(
        "T-08",
        &[s("-r"), s("MATCH"), b"tree/"],
        b"",
        tree,
        noop,
        noop,
    );
    // T-09：./ 前缀保留（H28 实测）
    diff_tree(
        "T-09",
        &[s("-r"), s("MATCH"), b"./tree"],
        b"",
        tree,
        noop,
        noop,
    );
    // T-10：argv 顺序 + 重复操作数处理两次（F11b 实测）
    diff_tree(
        "T-10",
        &[s("-r"), s("MATCH"), b"tree/sub", b"tree", b"tree/sub"],
        b"",
        tree,
        noop,
        noop,
    );
    // T-13：空树 → rc1 静默（H77 实测）
    diff_tree(
        "T-13",
        &[s("-r"), s("M"), s("emptydir")],
        b"",
        &[],
        |root| {
            std::fs::create_dir(root.join("emptydir")).unwrap();
        },
        noop,
    );
    // T-14：混合操作数（文件 + 缺失 + 目录；H88 实测：诊断 + 继续、前缀）
    diff_tree(
        "T-14",
        &[s("-r"), s("MATCH"), b"tree/a.txt", b"absent", b"tree"],
        b"",
        tree,
        noop,
        noop,
    );
    // T-15：stdin 操作数 "-" 与目录遍历混合（argv 顺序）
    diff_tree(
        "T-15",
        &[s("-r"), s("MATCH"), b"-", b"tree"],
        b"MATCHstdin\n",
        tree,
        noop,
        noop,
    );
    // T-12：深嵌套（F09 实测 120 层无限制；此处 40 层）
    diff_tree(
        "T-12",
        &[s("-r"), s("MATCH"), s("deep")],
        b"",
        &[],
        |root| {
            let mut p = root.join("deep");
            std::fs::create_dir(&p).unwrap();
            for i in 0..40 {
                p = p.join(format!("d{i}"));
                std::fs::create_dir(&p).unwrap();
            }
            std::fs::write(p.join("f.txt"), b"MATCHdeep\n").unwrap();
        },
        noop,
    );
}

#[test]
fn traversal_symlinks_and_loops() {
    let files: &[(&str, &[u8])] = &[("tree/x.txt", b"MATCHx\n"), ("tree/sub/y.txt", b"MATCHy\n")];
    // T-20：-r 不跟随目录符号链接（H01 实测：静默跳过）；-R 跟随（T03/H70）
    let setup_link = |root: &Path| {
        symlink_at(root, "tree/linked", "sub");
    };
    diff_tree(
        "T-20",
        &[s("-r"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_link,
        noop,
    );
    diff_tree(
        "T-20b",
        &[s("-R"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_link,
        noop,
    );
    // T-21：断链——-R 诊断 + rc2（T02 实测）；-r 静默跳过（H01 系）
    let setup_broken = |root: &Path| {
        symlink_at(root, "tree/broken", "nowhere");
    };
    diff_tree(
        "T-21",
        &[s("-R"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_broken,
        noop,
    );
    diff_tree(
        "T-21b",
        &[s("-r"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_broken,
        noop,
    );
    // T-22：目录环（-R：(dev,ino) 祖先栈检测 → warning，不影响 rc——H12；
    // -s 抑制 warning——H24；-r 不跟随 → 无 warning）
    let setup_loop = |root: &Path| {
        symlink_at(root, "tree/sub/up", "..");
    };
    diff_tree(
        "T-22",
        &[s("-R"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_loop,
        noop,
    );
    diff_tree(
        "T-22b",
        &[s("-Rs"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_loop,
        noop,
    );
    diff_tree(
        "T-22c",
        &[s("-r"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_loop,
        noop,
    );
    // T-23：文件环（p→q、q→p）：-R → stat ELOOP 诊断 + rc2（H25 实测）；
    // -r → 符号链接条目静默跳过（rc1）
    let fl: &[(&str, &[u8])] = &[("tree/a.txt", b"MATCH\n")];
    let setup_floop = |root: &Path| {
        symlink_at(root, "tree/p", "q");
        symlink_at(root, "tree/q", "p");
    };
    diff_tree(
        "T-23",
        &[s("-R"), s("M"), s("tree")],
        b"",
        fl,
        setup_floop,
        noop,
    );
    diff_tree(
        "T-23b",
        &[s("-r"), s("M"), s("tree")],
        b"",
        fl,
        setup_floop,
        noop,
    );
    // T-24：-r -R / -R -r → -R 跟随语义胜（H70/H70b 实测：粘滞，与顺序无关）
    diff_tree(
        "T-24",
        &[s("-r"), s("-R"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_link,
        noop,
    );
    diff_tree(
        "T-24b",
        &[s("-R"), s("-r"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_link,
        noop,
    );
    // T-25：符号链接文件操作数（stat 跟随——T06/H67 实测）；断链操作数
    // → 诊断 + rc2（T05/H11 实测）
    let files2: &[(&str, &[u8])] = &[("tree/x.txt", b"MATCHx\n"), ("tree/z.txt", b"MATCHz\n")];
    let setup_files = |root: &Path| {
        symlink_at(root, "tree/xlink", "x.txt");
        symlink_at(root, "tree/brk", "nowhere");
    };
    diff_tree(
        "T-25",
        &[s("-r"), s("MATCH"), s("tree/xlink")],
        b"",
        files2,
        setup_files,
        noop,
    );
    diff_tree(
        "T-25b",
        &[s("-R"), s("MATCH"), s("tree/brk")],
        b"",
        files2,
        setup_files,
        noop,
    );
    // T-26：-d skip 于符号链接目录操作数（stat 跟随 → 目录 → 静默——H09）
    diff_tree(
        "T-26",
        &[s("-d"), s("skip"), s("MATCH"), s("tree/linked")],
        b"",
        files,
        setup_link,
        noop,
    );
}

#[test]
fn traversal_filters() {
    let files: &[(&str, &[u8])] = &[
        ("tree/a.c", b"MATCHa\n"),
        ("tree/b.h", b"MATCHb\n"),
        ("tree/src/c.c", b"MATCHc\n"),
        ("tree/src/d.txt", b"MATCHd\n"),
    ];
    // T-30：--include 仅放行 *.c（G01 实测：目录下降不被阻挡 → src/c.c 在）
    diff_tree(
        "T-30",
        &[s("-r"), s("--include=*.c"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    // T-31：exclude 优先于 include（G04 实测）
    diff_tree(
        "T-31",
        &[
            s("-r"),
            s("--include=*.c"),
            s("--exclude=a.c"),
            s("MATCH"),
            s("tree"),
        ],
        b"",
        files,
        noop,
        noop,
    );
    // T-32：--exclude-dir（G05/G19 实测：glob、作用于目录条目）
    diff_tree(
        "T-32",
        &[s("-r"), s("--exclude-dir=src"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    // T-33：--exclude-from（G12 实测：注释/空行是普通 glob；G32：无尾随
    // 换行的最后一段也是 glob）
    let setup_ef = |root: &Path| {
        std::fs::write(root.join("ex1"), b"*.h\n\n# comment\nsrc\n").unwrap();
        std::fs::write(root.join("ex2"), b"d.txt").unwrap();
    };
    diff_tree(
        "T-33",
        &[
            s("-r"),
            s("--exclude-from=ex1"),
            s("--exclude-from=ex2"),
            s("MATCH"),
            s("tree"),
        ],
        b"",
        files,
        setup_ef,
        noop,
    );
    // T-34：--exclude-from 缺失 → 诊断 + rc2 中止（G18 实测：不处理操作数）
    diff_tree(
        "T-34",
        &[s("-r"), s("--exclude-from=nofile"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    // T-35：过滤器作用于显式文件操作数（G06/G07/H60/H61 实测）
    diff_tree(
        "T-35",
        &[s("-r"), s("--include=*.c"), s("MATCH"), s("tree/b.h")],
        b"",
        files,
        noop,
        noop,
    );
    diff_tree(
        "T-35b",
        &[s("--exclude=a.c"), s("MATCH"), s("tree/a.c")],
        b"",
        files,
        noop,
        noop,
    );
    // T-36：exclude-dir 作用于目录操作数（H16/G08 实测：静默跳过，含缺省
    // Read 无 -r 时——不是 "Is a directory" 诊断）
    diff_tree(
        "T-36",
        &[s("-r"), s("--exclude-dir=tree"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    diff_tree(
        "T-36b",
        &[s("--exclude-dir=tree"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    // T-37：exclude/include 不作用于目录条目（H21/H41 实测：下降不被阻挡）
    diff_tree(
        "T-37",
        &[s("-r"), s("--exclude=src"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    // T-38：大小写敏感（G09 实测）
    diff_tree(
        "T-38",
        &[s("-r"), s("--include=*.C"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    // T-39：exclude-from 空文件 → 零 glob（无效果）
    let setup_empty = |root: &Path| {
        std::fs::write(root.join("ef"), b"").unwrap();
    };
    diff_tree(
        "T-39",
        &[s("-r"), s("--exclude-from=ef"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_empty,
        noop,
    );
    // T-39b：exclude-from 无执行权限 → 诊断 + rc2（G18 同路径）
    let setup_nx = |root: &Path| {
        std::fs::write(root.join("efx"), b"*.h\n").unwrap();
        std::fs::set_permissions(
            root.join("efx"),
            std::os::unix::fs::PermissionsExt::from_mode(0o000),
        )
        .unwrap();
    };
    let teardown_nx = |root: &Path| {
        std::fs::set_permissions(
            root.join("efx"),
            std::os::unix::fs::PermissionsExt::from_mode(0o644),
        )
        .unwrap();
    };
    diff_tree(
        "T-39b",
        &[s("-r"), s("--exclude-from=efx"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_nx,
        teardown_nx,
    );
}

#[test]
fn traversal_dir_actions() {
    let files: &[(&str, &[u8])] = &[("tree/a.txt", b"MATCH\n")];
    // T-40：缺省目录操作数 → "Is a directory" 诊断 + rc2（T10/H22 实测）
    diff_tree("T-40", &[s("MATCH"), s("tree")], b"", files, noop, noop);
    // T-41：-d skip → 静默跳过 rc1（H09/T08 实测）
    diff_tree(
        "T-41",
        &[s("-d"), s("skip"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    // T-42：-d recurse → 遍历 + 前缀（H71/H96 实测）
    diff_tree(
        "T-42",
        &[s("-d"), s("recurse"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    // T-43：directories 动作 = 后者优先（H91/H92/H93/H94 实测）
    diff_tree(
        "T-43",
        &[s("-d"), s("read"), s("-r"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    diff_tree(
        "T-43b",
        &[
            s("--recursive"),
            s("--directories=read"),
            s("MATCH"),
            s("tree"),
        ],
        b"",
        files,
        noop,
        noop,
    );
    diff_tree(
        "T-43c",
        &[s("-d"), s("skip"), s("-r"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    // T-44：-D 非法值 → `unknown devices method` rc2（H14/H57 实测）
    diff_tree(
        "T-44",
        &[s("-D"), s("bogus"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    // T-45：-d 非法值 → 富消息 rc1（T10b 实测）
    diff_tree(
        "T-45",
        &[s("-d"), s("bogus"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
    // T-46：FIFO——操作数 -D skip → 静默（H38/F05 实测）；树内 -R -D skip →
    // 静默（H13）；-r → 符号链接外非常规条目静默（H03）。
    // 注意：不得出现 -R 缺省 -D read 组合（fifo 无写者打开会阻塞——如实
    // 语义 H26，测试避免挂起）。
    let setup_fifo = |root: &Path| {
        mkfifo_at(root, "fifo2");
        mkfifo_at(root, "tree/fifo");
    };
    diff_tree(
        "T-46",
        &[s("-D"), s("skip"), s("MATCH"), s("fifo2")],
        b"",
        files,
        setup_fifo,
        noop,
    );
    diff_tree(
        "T-46b",
        &[s("-R"), s("-D"), s("skip"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_fifo,
        noop,
    );
    diff_tree(
        "T-46c",
        &[s("-r"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_fifo,
        noop,
    );
    // T-47：-D 不作用于常规文件操作数（H58）/目录遍历（H59/H62 登记：
    // -D skip + -r 树 → 常规文件仍处理）
    diff_tree(
        "T-47",
        &[s("-D"), s("skip"), s("MATCH"), s("tree/a.txt")],
        b"",
        files,
        noop,
        noop,
    );
    diff_tree(
        "T-47b",
        &[s("-D"), s("skip"), s("-r"), s("MATCH"), s("tree")],
        b"",
        files,
        noop,
        noop,
    );
}

#[test]
fn traversal_special_entries_and_permissions() {
    let files: &[(&str, &[u8])] = &[
        ("tree/a.txt", b"MATCHa\n"),
        ("tree/noperm/inside.txt", b"MATCHi\n"),
    ];
    // T-50：socket 树内条目——-R -D skip → 静默（H13 系）；-R 缺省 -D read
    // → 打开 ENXIO 诊断 + rc2（H13b 实测）。socket 文件在 bind 后保留。
    let setup_sock = |root: &Path| {
        let l = std::os::unix::net::UnixListener::bind(root.join("tree/sock")).unwrap();
        drop(l);
    };
    let teardown_sock = |root: &Path| {
        let _ = std::fs::remove_file(root.join("tree/sock"));
    };
    diff_tree(
        "T-50",
        &[s("-R"), s("-D"), s("skip"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_sock,
        teardown_sock,
    );
    diff_tree(
        "T-51",
        &[s("-R"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_sock,
        teardown_sock,
    );
    // T-52：不可读目录（chmod 000）→ 诊断 + rc2 + 继续处理其余（F01/H52
    // 实测）；T-53：-s 抑制诊断（错误状态贡献以参照为准——差分化验证）。
    let setup_perm = |root: &Path| {
        std::fs::set_permissions(
            root.join("tree/noperm"),
            std::os::unix::fs::PermissionsExt::from_mode(0o000),
        )
        .unwrap();
    };
    let teardown_perm = |root: &Path| {
        std::fs::set_permissions(
            root.join("tree/noperm"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
    };
    diff_tree(
        "T-52",
        &[s("-r"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_perm,
        teardown_perm,
    );
    diff_tree(
        "T-53",
        &[s("-rs"), s("MATCH"), s("tree")],
        b"",
        files,
        setup_perm,
        teardown_perm,
    );
}

/// 合并流捕获（D14 处置验证）：stdout/stderr 指向同一文件（两个 O_APPEND
/// 句柄——write 系统调用顺序追加，保留处理顺序），返回合并字节。
/// GNU 实测模型：诊断前刷新 stdout、stderr 无缓冲 → `2>&1` 合并序 =
/// 处理顺序（探测登记于 COMPATIBILITY「输出流顺序保持」）。
fn run_merged(prog: &Path, args: &[&[u8]], cwd: &Path, log: &Path) -> Vec<u8> {
    let f1 = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .unwrap_or_else(|e| panic!("open log {log:?}: {e}"));
    let f2 = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .unwrap_or_else(|e| panic!("open log {log:?}: {e}"));
    let mut child = Command::new(prog)
        .args(args.iter().map(|a| OsStr::from_bytes(a)))
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("TERM", "dumb")
        .stdin(Stdio::null())
        .stdout(Stdio::from(f1))
        .stderr(Stdio::from(f2))
        .spawn()
        .unwrap_or_else(|e| panic!("spawn {prog:?}: {e}"));
    let _ = child.wait();
    std::fs::read(log).unwrap_or_else(|e| panic!("read log {log:?}: {e}"))
}

#[test]
fn traversal_merged_stream_order() {
    // D14：遍历诊断与匹配行在合并捕获（2>&1 语义）中的顺序必须与参照一致
    // ——诊断前刷新 stdout（GNU 保序模型）。场景：-R 树含断链（诊断）、
    // 目录环（warning）、不可读目录（诊断）与匹配行交错。
    let files: &[(&str, &[u8])] = &[
        ("tree/a.txt", b"MATCHa\n"),
        ("tree/sub/y.txt", b"MATCHy\n"),
        ("tree/noperm/z.txt", b"MATCHz\n"),
    ];
    let setup = |root: &Path| {
        symlink_at(root, "tree/broken", "nowhere");
        symlink_at(root, "tree/sub/up", "..");
        std::fs::set_permissions(
            root.join("tree/noperm"),
            std::os::unix::fs::PermissionsExt::from_mode(0o000),
        )
        .unwrap();
    };
    let teardown = |root: &Path| {
        std::fs::set_permissions(
            root.join("tree/noperm"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
    };
    let tmp = TempDir::new("M14");
    for (name, content) in files {
        let p = tmp.0.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, content).unwrap();
    }
    setup(&tmp.0);
    let args: Vec<&[u8]> = vec![s("-R"), s("MATCH"), s("tree")];
    let log_ours = tmp.0.join("log-ours");
    let log_ref = tmp.0.join("log-ref");
    let ours = run_merged(Path::new(our_binary()), &args, &tmp.0, &log_ours);
    let refg = find_reference();
    let theirs = run_merged(&refg, &args, &tmp.0, &log_ref);
    teardown(&tmp.0);

    let our_n = normalize(&ours, Path::new(our_binary()));
    let their_n = normalize(&theirs, &refg);
    let ctx = format!("参照: {:?}\n本方: {:?}", theirs, ours);
    assert_eq!(our_n, their_n, "合并流顺序差异\n{ctx}");
}

/// 比较两次运行结果（程序名归一化 + stdout/stderr/退出状态逐字节）。
fn assert_runs_same(
    id: &str,
    args: &[&[u8]],
    stdin: &[u8],
    ours: &RunResult,
    theirs: &RunResult,
    refg: &Path,
) {
    let our_out = normalize(&ours.stdout, Path::new(our_binary()));
    let their_out = normalize(&theirs.stdout, refg);
    let our_err = normalize(&ours.stderr, Path::new(our_binary()));
    let their_err = normalize(&theirs.stderr, refg);
    let ctx = format!("用例 {id}: args={args:?} stdin={stdin:?}\n参照: {theirs:?}\n本方: {ours:?}");
    assert_eq!(our_out, their_out, "stdout 差异\n{ctx}");
    assert_eq!(our_err, their_err, "stderr 差异\n{ctx}");
    assert_eq!(ours.status, theirs.status, "退出状态差异\n{ctx}");
}

/// 字节名夹具变体（D13：非法 UTF-8 文件名/标签；files 名为原始字节）。
fn diff_case_b(id: &str, args: &[&[u8]], stdin: &[u8], files: &[(&[u8], &[u8])]) {
    let tmp = TempDir::new(id);
    for (name, content) in files {
        std::fs::write(tmp.0.join(OsStr::from_bytes(name)), content)
            .unwrap_or_else(|e| panic!("fixture {name:?}: {e}"));
    }
    let arg_refs: Vec<&[u8]> = args.to_vec();
    let ours = run_one(Path::new(our_binary()), &arg_refs, stdin, &tmp.0);
    let refg = find_reference();
    let theirs = run_one(&refg, &arg_refs, stdin, &tmp.0);
    assert_runs_same(id, &arg_refs, stdin, &ours, &theirs, &refg);
}

#[test]
fn non_utf8_diagnostic_names() {
    // D13 处置验证：GNU 诊断输出文件名/标签**原始字节**（含非法 UTF-8）；
    // 数据/前缀路径早已字节精确（format 层 write_all），本组固化诊断路径
    // （缺失/目录/二进制消息/标签/遍历权限）与 -s 抑制行为。
    let inv: &[u8] = b"inv\xff\xffalid";
    // N01：缺失操作数 → 诊断名原始字节
    diff_case_b("N01", &[s("MATCH"), inv], b"", &[]);
    // N02：命中行前缀（数据路径回归）
    diff_case_b("N02", &[s("MATCH"), inv], b"", &[(inv, b"MATCH\n")]);
    // N04：stdin 二进制消息 + 非法 --label（消息名=标签原始字节）
    diff_case_b("N04", &[s("--label"), inv, s("MATCH")], b"MATCH\0\n", &[]);
    // N05：二进制文件（非法名）缺省消息名原始字节
    diff_case_b(
        "N05",
        &[s("MATCH"), b"inv\xc3.bin"],
        b"",
        &[(b"inv\xc3.bin", b"MATCH\0x\n")],
    );
    // N08：-s 抑制诊断（rc 状态贡献与参照一致——T17 同型）
    diff_case_b("N08", &[s("-s"), s("MATCH"), inv], b"", &[]);
    // N06：目录操作数（非法名，缺省 Read）→ "Is a directory" 诊断原始字节
    {
        let tmp = TempDir::new("N06");
        std::fs::create_dir(tmp.0.join(OsStr::from_bytes(inv))).unwrap();
        let args: Vec<&[u8]> = vec![s("MATCH"), inv];
        let ours = run_one(Path::new(our_binary()), &args, b"", &tmp.0);
        let refg = find_reference();
        let theirs = run_one(&refg, &args, b"", &tmp.0);
        assert_runs_same("N06", &args, b"", &ours, &theirs, &refg);
    }
    // N07：-r 遍历非法名树——前缀行 + chmod 000 子目录诊断均原始字节
    {
        let tmp = TempDir::new("N07");
        let root = tmp.0.join(OsStr::from_bytes(b"inv\xffdir"));
        std::fs::create_dir(&root).unwrap();
        let f = root.join(OsStr::from_bytes(b"f\xc3.txt"));
        std::fs::write(&f, b"MATCH\n").unwrap();
        let np = root.join(OsStr::from_bytes(b"np\xff"));
        std::fs::create_dir(&np).unwrap();
        std::fs::write(np.join(OsStr::from_bytes(b"inner.txt")), b"MATCHi\n").unwrap();
        std::fs::set_permissions(&np, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
        let args: Vec<&[u8]> = vec![s("-r"), s("MATCH"), b"inv\xffdir"];
        let ours = run_one(Path::new(our_binary()), &args, b"", &tmp.0);
        let refg = find_reference();
        let theirs = run_one(&refg, &args, b"", &tmp.0);
        // 恢复权限供 TempDir 清理（比较后再恢复不影响结果）
        std::fs::set_permissions(&np, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        assert_runs_same("N07", &args, b"", &ours, &theirs, &refg);
    }
}

// ---------------------------------------------------------------------------
// M4-T1：-P PCRE2（GNU grep 3.11 实测模型；探测批次 probe2/3/4 + GNU shell
// 探针，登记于 docs/COMPATIBILITY「-P PCRE2 实测语义基线」）。参照 -P 用
// PCRE2 10.46（同机 libpcre2-8.so.0 → 错误文案同库同文，可逐字节断言）。
// ---------------------------------------------------------------------------

#[test]
fn pcre_semantics_cases() {
    // 基本 PCRE2 功能（GNU 实测：lookbehind/非贪婪/反向引用/\b 全支持）
    diff_case("P01", &[s("-P"), s(r"\d+")], b"abc123\n", &[]);
    diff_case("P02", &[s("-P"), s(r"(?<=a)bc")], b"abc\nzz\n", &[]);
    diff_case("P03", &[s("-P"), s("a+?")], b"aaa\n", &[]);
    diff_case("P03o", &[s("-Po"), s("a+?")], b"aaa\n", &[]); // 非贪婪区间 "a"
    diff_case("P04", &[s("-P"), s(r"(ab)\1")], b"abab\nab\n", &[]);
    diff_case("P05", &[s("-P"), s(r"\babc\b")], b"abc\nxabcx\n", &[]);
    // 左端优先（PCRE 原生）vs POSIX 最左最长（对照 -E）
    diff_case("P06", &[s("-Po"), s("a|ab")], b"ab\n", &[]); // -P → "a"
    diff_case("P06e", &[s("-Eo"), s("a|ab")], b"ab\n", &[]); // -E → "ab"
    // -x 覆盖语义（锚定回溯：GNU 实测 'a|ab' 于 "ab" → "ab"）
    diff_case("P07", &[s("-xP"), s("a|ab")], b"ab\n", &[]);
    diff_case("P07b", &[s("-xPo"), s("a|ab")], b"ab\n", &[]); // 覆盖区间发出
    diff_case("P07c", &[s("-xP"), s("a")], b"ab\n", &[]); // 不覆盖 → rc1
    diff_case("P07d", &[s("-xP"), s("ab")], b"xab\n", &[]);
    diff_case("P07e", &[s("-xvP"), s("a")], b"b\n", &[]); // -x -v 组合
    // -w 边界（引擎层边界检查，engine 无关）
    diff_case("P08", &[s("-wP"), s("foo")], b"afoo foo\n", &[]);
    diff_case("P08b", &[s("-wP"), s("foo")], b"_foo_\n", &[]); // rc1（_ 词字符）
    // -i（ASCII 折叠；UTF-8 Unicode 折叠无 UCP → 见 locale 组 U08）
    diff_case("P09", &[s("-iP"), s("abc")], b"ABC\n", &[]);
    // -v
    diff_case("P10", &[s("-vP"), s("b")], b"ab\nzz\n", &[]);
    // 空模式（GNU 实测：命中一切；-o 零宽不发但 rc0）
    diff_case("P11", &[s("-P"), s("")], b"x\ny\n", &[]);
    diff_case("P11b", &[s("-Pq"), s("")], b"x\n", &[]);
    diff_case("P11c", &[s("-Pc"), s("")], b"x\n", &[]); // "1"
    diff_case("P11d", &[s("-Po"), s("")], b"ab\n", &[]); // 无输出 rc0
    diff_case("P11e", &[s("-Po"), s("a*")], b"ab\n", &[]); // "a"（零宽位跳过）
    // $ 尾随换行规则（记录字节模型与 POSIX 路径一致）
    diff_case("P12", &[s("-P"), s("b$")], b"ab\n", &[]);
    // -b 偏移与 -E 一致（记录起始 + 区间起点）
    diff_case("P13", &[s("-boP"), s("b")], b"ab\ncd\n", &[]);
    diff_case("P13b", &[s("-boE"), s("b")], b"ab\ncd\n", &[]);
    // -o 多区间非重叠
    diff_case("P14", &[s("-Po"), s("a")], b"aba\n", &[]); // a\na
    // 动词/序列
    diff_case("P15", &[s("-P"), s("a\\Rb")], b"a\rb\n", &[]); // \R = 换行序列
    diff_case("P15b", &[s("-Po"), s(r"(ab)\g{1}")], b"abab\n", &[]);
    // 多模式 → 计数检查（GNU 文案逐字节；先于编译/正则错误）
    diff_case(
        "P16",
        &[s("-e"), s("a"), s("-e"), s("b"), s("-P")],
        b"a\n",
        &[],
    );
    diff_case("P16b", &[s("-P"), s("-e"), b"a\nb"], b"a\n", &[]); // 内联 LF 拆分
    diff_case(
        "P16c",
        &[s("-P"), s("-e"), s("["), s("-e"), s("b")],
        b"a\n",
        &[],
    );
    // 非法正则 → pcre2 原文（同库同文，rc2）
    diff_case("P17", &[s("-P"), s("(")], b"x\n", &[]);
    diff_case("P17b", &[s("-P"), s("[")], b"x\n", &[]);
    diff_case("P17c", &[s("-P"), s("a{2,1}")], b"x\n", &[]);
    diff_case("P17d", &[s("-xP"), s("(")], b"x\n", &[]);
    // 二进制消息 + -P + --label（消息名 = 标签原始字节）
    diff_case(
        "P18",
        &[s("--label"), s("L"), s("-P"), s("a")],
        b"a\0b\n",
        &[],
    );
    // -f 模式文件：单模式可行；多行 → 计数错；缺失 → -f 诊断先行；
    // 空文件（零模式）→ rc1（GNU 实测，与无模式语义一致）
    diff_case(
        "P19",
        &[s("-f"), s("pat"), s("-P")],
        b"a\n",
        &[("pat", b"a\n")],
    );
    diff_case(
        "P19b",
        &[s("-f"), s("pat"), s("-P")],
        b"a\n",
        &[("pat", b"a\nb\n")],
    );
    diff_case("P19c", &[s("-f"), s("nof"), s("-P")], b"a\n", &[]);
    diff_case(
        "P19d",
        &[s("-f"), s("zpat"), s("-P")],
        b"x\n",
        &[("zpat", b"")],
    );
    // 匹配器冲突（解析层，既有 E 组同型）
    diff_case("P20", &[s("-P"), s("-E"), s("x")], b"x\n", &[]);
    // NUL 内嵌模式（-f 字节语义；GNU 支持，D6 的 -P 路径）
    // 注：shell 夹具无法表达 NUL 模式文件——由 runner 单测覆盖
    // （PcreMatcher::new 含 NUL 模式编译 + 匹配）。
    // 遍历 + -P 组合（流式展开引擎无关）
    diff_tree(
        "P21",
        &[s("-rP"), s("\\d+")],
        b"",
        &[("tree/a.txt", b"x1\n"), ("tree/b.txt", b"zz\n")],
        noop,
        noop,
    );
}

/// locale 差分用例（run_one_locale 两侧同 locale）。
fn diff_case_locale(id: &str, locale: &str, args: &[&[u8]], stdin: &[u8]) {
    let tmp = TempDir::new(id);
    let arg_refs: Vec<&[u8]> = args.to_vec();
    let ours = run_one_locale(Path::new(our_binary()), &arg_refs, stdin, &tmp.0, locale);
    let refg = find_reference();
    let theirs = run_one_locale(&refg, &arg_refs, stdin, &tmp.0, locale);
    assert_runs_same(id, &arg_refs, stdin, &ours, &theirs, &refg);
}

/// 附加环境差分用例（M2-T12：GREP_COLORS/GREP_COLOR/TERM 注入；
/// 文件夹具 + stdin 同 diff_case）。
fn diff_case_env(
    id: &str,
    args: &[&[u8]],
    stdin: &[u8],
    files: &[(&str, &[u8])],
    extra: &[(&str, &str)],
) {
    let tmp = TempDir::new(id);
    for (name, content) in files {
        std::fs::write(tmp.0.join(name), content).unwrap_or_else(|e| panic!("fixture {name}: {e}"));
    }
    let arg_refs: Vec<&[u8]> = args.to_vec();
    let ours = run_one_env(
        Path::new(our_binary()),
        &arg_refs,
        stdin,
        &tmp.0,
        "C",
        extra,
    );
    let refg = find_reference();
    let theirs = run_one_env(&refg, &arg_refs, stdin, &tmp.0, "C", extra);
    assert_runs_same(id, &arg_refs, stdin, &ours, &theirs, &refg);
}

/// pty 差分用例（M2-T12 auto 模式）：两侧同经 `script -q -c CMD /dev/null`
/// 伪终端运行、合并捕获逐字节比较（pty `\r\n` 转换两侧一致）。rc 经命令
/// 尾附 `echo GREP_RC=$?` 比较（本机 script 不传播子进程 rc——实测恒 0；
/// 管道用例取管道尾 rc，两侧同型）。`cmd` 为 shell 命令模板（`{PROG}`
/// 占位程序路径，参数含 shell 元字符时自行加引号）。
/// 注意：pty 下 GNU stdout 行缓冲而本方 BufWriter——**混合 stdout/stderr
/// 用例禁入本组**（交织不定；交织语义由管道组覆盖）。script 不可用时
/// 软跳过（环境依赖工具，非参照依赖）。
fn diff_case_pty(id: &str, envs: &[&str], cmd: &str, files: &[(&str, &[u8])]) {
    let have_script = Command::new("script")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !have_script {
        eprintln!("pty 差分 {id}: script(1) 不可用——软跳过");
        return;
    }
    let tmp = TempDir::new(id);
    for (name, content) in files {
        std::fs::write(tmp.0.join(name), content).unwrap_or_else(|e| panic!("fixture {name}: {e}"));
    }
    let cmd_for = |prog: &str| -> String {
        let mut c = String::from("env");
        for e in envs {
            c.push(' ');
            c.push_str(e);
        }
        c.push(' ');
        c.push_str(&cmd.replace("{PROG}", &format!("'{}'", prog)));
        c.push_str(" ; echo GREP_RC=$?");
        c
    };
    let run_pty = |prog: &str| -> (Vec<u8>, Vec<u8>) {
        let mut child = Command::new("script")
            .args(["-q", "-c", &cmd_for(prog), "/dev/null"])
            .current_dir(&tmp.0)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("script spawn: {e}"));
        let mut out = Vec::new();
        child
            .stdout
            .take()
            .expect("piped")
            .read_to_end(&mut out)
            .expect("read script stdout");
        let mut serr = Vec::new();
        child
            .stderr
            .take()
            .expect("piped")
            .read_to_end(&mut serr)
            .expect("read script stderr");
        let _ = child.wait();
        (out, serr)
    };
    let (our_out, our_err) = run_pty(&our_binary().to_string_lossy());
    let refg = find_reference();
    let (their_out, their_err) = run_pty(&refg.to_string_lossy());
    let our_out = normalize(&our_out, Path::new(our_binary()));
    let their_out = normalize(&their_out, &refg);
    let ctx = format!(
        "pty 用例 {id}: envs={envs:?} cmd={cmd}\n参照: [{:?}]\n本方: [{:?}]",
        String::from_utf8_lossy(&their_out),
        String::from_utf8_lossy(&our_out)
    );
    assert_eq!(our_out, their_out, "pty stdout 差异\n{ctx}");
    assert!(
        our_err.is_empty() && their_err.is_empty(),
        "script 自身 stderr 非空\n{ctx}\nours=[{}] theirs=[{}]",
        String::from_utf8_lossy(&our_err),
        String::from_utf8_lossy(&their_err)
    );
}

#[test]
fn pcre_utf8_locale_cases() {
    // M4-T1：UTF 模式随生效 locale codeset（GNU 实测：en_US.utf8/C.utf8 →
    // UTF-8；C/POSIX → 字节模式）。UCP 恒不置位（\w 不匹配 é——与 GNU 一致）。
    // U01/U01c：'.' 于 é——UTF-8 locale 字符匹配（2 字节），C locale 字节匹配
    diff_case_locale("U01", "en_US.utf8", &[s("-P"), s(".")], b"\xc3\xa9\n");
    diff_case_locale("U01o", "en_US.utf8", &[s("-Po"), s(".")], b"\xc3\xa9\n");
    diff_case_locale("U01c", "C", &[s("-Po"), s(".")], b"\xc3\xa9\n"); // c3/a9 两区间
    diff_case_locale("U01u", "C.utf8", &[s("-Po"), s(".")], b"\xc3\xa9\n");
    // U02：\w+ 于 é——UTF 模式但无 UCP → 不匹配（GNU 实测 rc1）
    diff_case_locale("U02", "en_US.utf8", &[s("-P"), s(r"\w+")], b"\xc3\xa9\n");
    // U03：\p{L}+ 于 é——Unicode 属性表（UTF 模式即可）
    diff_case_locale(
        "U03",
        "en_US.utf8",
        &[s("-Po"), s(r"\p{L}+")],
        b"\xc3\xa9\n",
    );
    // U04：非法 UTF-8 主语 → PCRE2 负 rc → 本方按无匹配（rc1 静默）——与
    // GNU 一致（GNU 对「无单 token 命中」的非法记录同样 rc1 静默）。
    diff_case_locale("U04", "en_US.utf8", &[s("-P"), s(".")], b"\xff\xfe\n");
    // D15（已处置，M4-T2）：非法编码记录在 UTF-8 locale 下的 GNU 行为
    // 已实测锁定——单 token 模式（'a'/'.'/[ab]/\w）经快速路径命中
    // （行模式抑制+消息+rc0、-c 计数），-o 经分段/惰性跳过产出区间；
    // 本方 glibc 路径与 GNU 全矩阵一致（probeL1–L5 + U70–U88 差分），
    // -P 路径 GNU ≡ 本方（PCRE2 负 rc → rc1 静默，两侧一致）。
    // 探测数据与机制分析见 COMPATIBILITY「locale 与 Unicode 实测语义基线」。
    // U05：\X 扩展簇（UTF 模式）
    diff_case_locale("U05", "en_US.utf8", &[s("-Po"), s(r"\X")], b"\xc3\xa9\n");
    // U06：\b 与无 UCP 词构成（é 非词字符 → \bx 命中）
    diff_case_locale("U06", "en_US.utf8", &[s("-Po"), s(r"\bx")], b"\xc3\xa9x\n");
    // U07：ASCII 折叠正常
    diff_case_locale("U07", "en_US.utf8", &[s("-iP"), s("abc")], b"ABC\n");
    // U08：非 ASCII 折叠——两侧一致 rc0：PCRE2 CASELESS+UTF（无 UCP）仍对
    // é~É 做 Unicode 大小写折叠；属性类（\w）仍 ASCII-only（U02 实测）。
    // （旧注「无 UCP → GNU 实测 rc1」系早期探针夹具字节错误所致误判，
    // probeL3 复核纠正。）
    diff_case_locale("U08", "en_US.utf8", &[s("-iP"), b"\xc3\xa9"], b"\xc3\x89\n");
    // U09：C locale 对照（字节模式：'.' 匹配单字节 c3）
    diff_case_locale("U09", "C", &[s("-P"), s(".")], b"\xc3\xa9\n");
}

// ---------------------------------------------------------------------------
// M4-T5/D9 批：stage-1 错误文案对齐 + BRE 归一化语义。GNU 实测
// probe10–13 + lib/regcomp.c 文案表逐码核对（glibc regerror 与 GNU
// bundled 表 0–16 字节一致）：
// - 裸 `{prog}: {msg}`（包装移除）；
// - 全部错误按模式序发射后 exit(2)（stage-1 错误 → stage-2 警告/too-big
//   全不发；-s/-q 不抑制）；
// - -f 来源 `{文件}:{行号}: ` 前缀（行号 = 文件内 1 基；`-f -` → `-`；
//   去重保留首现及其 origin——内联首现时文件行保留原行号，实测）；
// - -P 错误无前缀（pcre2 原文，实测）；
// - BRE F1 段首 `\{` → 字面量 `{`；F2 连续重复 → `\(`…`\)` 包裹（GNU 清除
//   RE_CONTEXT_INVALID_DUP、glibc 保留 → BADRPT 分叉消除）；F3 深度 0
//   `\)` → "Unmatched ) or \)"（glibc EPAREN 文案修正）。

#[test]
fn regex_error_message_cases() {
    let zzz: &[u8] = b"zzz\n";
    let fa: &[u8] = b"a\n";
    let fa6: &[u8] = b"aaaaaa\n";
    let fbrace: &[u8] = b"{2}\n";
    let fhat: &[u8] = b"^x\n";
    let fab: &[u8] = b"ab\n";
    let fbad3: &[u8] = b"a(\nb(\nc(\n";
    let fbad2: &[u8] = b"x\na(\n";
    let fbadg: &[u8] = b"a\\\nb\\\n";

    // ERE 文案矩阵（裸消息；glibc 逐码与 GNU bundled 表一致）
    diff_case("RX01", &[b"-E", b"[", b"f"], b"", &[("f", zzz)]); // BADPAT
    diff_case("RX02", &[b"-E", b"[a", b"f"], b"", &[("f", zzz)]); // EBRACK
    diff_case("RX03", &[b"-E", b"[z-a]", b"f"], b"", &[("f", zzz)]); // EBRANGE
    diff_case("RX04", &[b"-E", b"[[:foo:]]", b"f"], b"", &[("f", zzz)]); // 类名
    diff_case("RX05", &[b"-E", b"(", b"f"], b"", &[("f", zzz)]); // EPAREN
    diff_case("RX06", &[b"-E", b"a(", b"f"], b"", &[("f", zzz)]);
    diff_case("RX07", &[b"-E", b"\\", b"f"], b"", &[("f", zzz)]); // EESCAPE
    diff_case("RX08", &[b"-E", b"a\\", b"f"], b"", &[("f", zzz)]);
    diff_case("RX09", &[b"-E", b"\\1", b"f"], b"", &[("f", zzz)]); // BADREF
    diff_case("RX10", &[b"-E", b"a{}", b"f"], b"", &[("f", zzz)]); // 区间内容
    diff_case("RX11", &[b"-E", b"a{2,1}", b"f"], b"", &[("f", zzz)]);
    diff_case("RX12", &[b"-E", b"a{32768}", b"f"], b"", &[("f", zzz)]); // ESIZE
    diff_case("RX13", &[b"-E", b"a{2,3,4}", b"f"], b"", &[("f", zzz)]);
    diff_case("RX14", &[b"-E", b"a{2,32768}", b"f"], b"", &[("f", zzz)]);

    // BRE 文案矩阵（含 F3 修正族）
    diff_case("RX15", &[b"-G", b"a\\", b"f"], b"", &[("f", zzz)]);
    diff_case("RX16", &[b"-G", b"\\)", b"f"], b"", &[("f", zzz)]); // F3 → ERPAREN
    diff_case("RX17", &[b"-G", b"a\\)", b"f"], b"", &[("f", zzz)]);
    diff_case("RX18", &[b"-G", b"\\(a", b"f"], b"", &[("f", zzz)]); // EPAREN 保持
    diff_case("RX19", &[b"-G", b"a\\)\\(", b"f"], b"", &[("f", zzz)]);
    diff_case("RX20", &[b"-G", b"[a", b"f"], b"", &[("f", zzz)]);
    diff_case("RX21", &[b"-G", b"a\\{2,1\\}", b"f"], b"", &[("f", zzz)]); // BADBR
    diff_case("RX22", &[b"-G", b"a\\{2x\\}", b"f"], b"", &[("f", zzz)]);
    diff_case("RX23", &[b"-G", b"\\(a\\)\\(", b"f"], b"", &[("f", zzz)]); // 未闭合组

    // F1 段首 `\{` 字面量化（GNU fallthrough 字面、无警告）
    diff_case(
        "RX24",
        &[b"-G", b"\\{2\\}", b"fbrace"],
        b"",
        &[("fbrace", fbrace)],
    ); // rc0 字面 {2}
    diff_case("RX25", &[b"-G", b"\\{2,1\\}", b"f"], b"", &[("f", zzz)]); // 字面 → rc1
    diff_case("RX26", &[b"-G", b"\\{2", b"f"], b"", &[("f", zzz)]);
    diff_case(
        "RX27",
        &[b"-G", b"^^\\{2\\}", b"fhat"],
        b"",
        &[("fhat", fhat)],
    ); // 第二个 ^ 字面量

    // F2 连续重复包裹（GNU 嵌套语义保持）
    diff_case("RX28", &[b"-G", b"a**", b"fa"], b"", &[("fa", fa)]); // ≡ a* → rc0
    diff_case(
        "RX29",
        &[b"-G", b"a\\{2\\}\\{3\\}", b"fa6"],
        b"",
        &[("fa6", fa6)],
    ); // ≡ a{6}
    diff_case("RX30", &[b"-G", b"a\\{2\\}*", b"fa6"], b"", &[("fa6", fa6)]); // (a{2})*
    diff_case("RX31", &[b"-G", b"a\\?\\{2\\}", b"fa"], b"", &[("fa", fa)]); // (a?){2}
    diff_case("RX32", &[b"-G", b"a\\+*", b"fa"], b"", &[("fa", fa)]); // (a+)*
    diff_case(
        "RX33",
        &[b"-G", b"\\(ab\\)**", b"fab"],
        b"",
        &[("fab", fab)],
    );
    diff_case("RX34", &[b"-G", b"[ab]**", b"fab"], b"", &[("fab", fab)]);

    // 全部错误按序发射 + 警告/too-big 抑制 + -s/-q 不抑制
    diff_case(
        "RX40",
        &[b"-E", b"-e", b"a(", b"-e", b"b[", b"-e", b"c\\", b"f"],
        b"",
        &[("f", zzz)],
    );
    diff_case(
        "RX41",
        &[b"-E", b"-e", b"{2}", b"-e", b"a(", b"f"],
        b"",
        &[("f", zzz)],
    );
    diff_case(
        "RX42",
        &[b"-E", b"-e", b"a(", b"-e", b"{2}", b"f"],
        b"",
        &[("f", zzz)],
    );
    diff_case(
        "RX43",
        &[b"-E", b"-e", b"{32768}", b"-e", b"a(", b"f"],
        b"",
        &[("f", zzz)],
    );
    diff_case(
        "RX44",
        &[b"-E", b"-s", b"-e", b"a(", b"f"],
        b"",
        &[("f", zzz)],
    );
    diff_case(
        "RX45",
        &[b"-E", b"-q", b"-e", b"a(", b"f"],
        b"",
        &[("f", zzz)],
    );

    // -f 前缀（行号 = 文件内 1 基；去重保留首现及其 origin）
    diff_case(
        "RX50",
        &[b"-E", b"-f", b"fbad3", b"f"],
        b"",
        &[("f", zzz), ("fbad3", fbad3)],
    );
    diff_case("RX51", &[b"-E", b"-f", b"-", b"f"], b"a(\n", &[("f", zzz)]); // `-:1:`
    diff_case(
        "RX52",
        &[b"-E", b"-f", b"fbad2", b"f"],
        b"",
        &[("f", zzz), ("fbad2", fbad2)],
    ); // 仅 :2:
    diff_case(
        "RX53",
        &[b"-E", b"-e", b"a(", b"-f", b"fbad3", b"f"],
        b"",
        &[("f", zzz), ("fbad3", fbad3)],
    ); // 裸 + :2: + :3:（内联首现去重）
    diff_case(
        "RX54",
        &[b"-E", b"-f", b"fbad3", b"-e", b"a(", b"f"],
        b"",
        &[("f", zzz), ("fbad3", fbad3)],
    ); // :1: :2: :3:（内联去重）
    diff_case(
        "RX55",
        &[b"-G", b"-f", b"fbadg", b"f"],
        b"",
        &[("f", zzz), ("fbadg", fbadg)],
    ); // BRE EESCAPE 前缀

    // -P 错误无前缀（pcre2 原文——实测）
    diff_case(
        "RX60",
        &[b"-P", b"-f", b"fpcre", b"f"],
        b"",
        &[("f", zzz), ("fpcre", b"x(\n")],
    );
    diff_case("RX61", &[b"-P", b"-e", b"x(", b"f"], b"", &[("f", zzz)]);
}

// ---------------------------------------------------------------------------
// M4-T2：locale 与 Unicode 语义（GNU grep 3.11 en_US.utf8/C.utf8/C 实测；
// probeL1–L5 约 155 点 + 本轮补测全部锁定，机制分析见 COMPATIBILITY
// 「locale 与 Unicode 实测语义基线」）：
// - 折叠：正则路径 glibc REG_ICASE ≡ GNU counterpart 集（uc/lc/lonesome）；
//   固定串路径 GNU chars 模式 ≡ 本方 Chars 模式（fold_set 同算法）；
// - -w：词构成 = iswalnum + '_'（无效字节非词）；零宽候选须字符边界对齐；
// - D15：编码错误行抑制 + EOF `{prog}: (standard input): binary file matches`
//   （C locale 不检查；-c/-o/-l/-q/-I/-a/-m 各路径时机与输出锁定）；
// - 字符类/区间：glibc ≡ GNU（含 [a-é] 多字节端点区间的两端一致性）。

#[test]
fn locale_unicode_cases() {
    // —— 折叠：正则路径（-i）——
    diff_case_locale("U10", "en_US.utf8", &[s("-i"), b"\xc3\xa9"], b"\xc3\x89\n"); // é~É
    diff_case_locale("U11", "en_US.utf8", &[s("-i"), b"\xc3\x89"], b"\xc3\xa9\n"); // É~é
    diff_case_locale("U12", "en_US.utf8", &[s("-i"), b"\xc4\xb1"], b"i\n"); // ı~i
    diff_case_locale("U13", "en_US.utf8", &[s("-i"), b"i"], b"\xc4\xb1\n"); // i~ı
    diff_case_locale("U14", "en_US.utf8", &[s("-i"), b"\xc5\xbf"], b"s\n"); // ſ~s
    diff_case_locale("U15", "en_US.utf8", &[s("-i"), b"\xc2\xb5"], b"\xce\x9c\n"); // µ~Μ
    diff_case_locale("U16", "en_US.utf8", &[s("-i"), b"\xc2\xb5"], b"\xce\xbc\n"); // µ~μ
    diff_case_locale("U17", "en_US.utf8", &[s("-i"), b"\xcf\x82"], b"\xcf\x83\n"); // ς~σ
    diff_case_locale("U18", "en_US.utf8", &[s("-i"), b"\xc4\xb0"], b"i\n"); // İ≁i（折叠不对称）
    diff_case_locale("U19", "en_US.utf8", &[s("-i"), b"\xe2\x84\xaa"], b"k\n"); // K(kelvin)≁k
    diff_case_locale("U20", "en_US.utf8", &[s("-i"), b"\xc3\x9f"], b"s\n"); // ß≁s（ß≁ss）
    diff_case_locale("U21", "C.utf8", &[s("-i"), b"\xc3\xa9"], b"\xc3\x89\n"); // C.utf8 折叠一致
    // —— 折叠：固定串路径（-iF）——
    diff_case_locale("U30", "en_US.utf8", &[s("-iF"), b"\xc3\xa9"], b"\xc3\x89\n");
    diff_case_locale("U31", "en_US.utf8", &[s("-iF"), b"\xc3\x89"], b"\xc3\xa9\n");
    diff_case_locale("U32", "en_US.utf8", &[s("-iF"), b"\xc4\xb1"], b"i\n");
    diff_case_locale("U33", "en_US.utf8", &[s("-iF"), b"\xc5\xbf"], b"s\n");
    diff_case_locale("U34", "en_US.utf8", &[s("-iF"), b"\xc2\xb5"], b"\xce\x9c\n");
    diff_case_locale("U35", "en_US.utf8", &[s("-iF"), b"\xcf\x82"], b"\xcf\x83\n");
    diff_case_locale("U36", "en_US.utf8", &[s("-iF"), b"\xc4\xb0"], b"i\n"); // İ≁i
    diff_case_locale("U37", "en_US.utf8", &[s("-iF"), b"\xe2\x84\xaa"], b"k\n");
    diff_case_locale("U38", "en_US.utf8", &[s("-iF"), b"\xc3\x9f"], b"s\n"); // ß≁ss
    diff_case_locale("U39", "C.utf8", &[s("-iF"), b"\xc3\xa9"], b"\xc3\x89\n");
    diff_case_locale("U40", "en_US.utf8", &[s("-iF"), b"aB"], b"AB\n"); // ASCII 基线
    diff_case_locale("U41", "C", &[s("-iF"), b"\xc3\xa9"], b"\xc3\x89\n"); // C：字节比较不折叠
    // —— -w 词构成 ——
    diff_case_locale(
        "U50",
        "en_US.utf8",
        &[s("-w"), b"\xc3\xa9"],
        b"\xc3\xa9\xc3\xa9\n",
    ); // éé rc1
    diff_case_locale(
        "U51",
        "en_US.utf8",
        &[s("-w"), b"\xc3\xa9"],
        b" a \xc3\xa9 b\n",
    ); // 空格界 rc0
    diff_case_locale(
        "U52",
        "en_US.utf8",
        &[s("-w"), b"\xe4\xb8\xad"],
        b"\xe4\xb8\xad\xe4\xb8\xad\n",
    ); // 中中 rc1
    diff_case_locale(
        "U53",
        "en_US.utf8",
        &[s("-w"), b"\xc2\xb2"],
        b"\xc2\xb2\xc2\xb2\n",
    ); // ²² rc0（² 非词）
    diff_case_locale(
        "U54",
        "en_US.utf8",
        &[s("-w"), b"\xc2\xb5"],
        b"\xc2\xb5\xc2\xb5\n",
    ); // µµ rc1
    diff_case_locale(
        "U55",
        "en_US.utf8",
        &[s("-w"), b"\xc3\x9f"],
        b"\xc3\x9f\xc3\x9f\n",
    ); // ßß rc1
    diff_case_locale("U56", "en_US.utf8", &[s("-w"), b"x"], b"\xffx\n"); // 无效字节=非词界 → 命中+D15 消息
    diff_case_locale("U57", "en_US.utf8", &[s("-w"), b""], b"\xc2\xb2\n"); // 零宽@有效边界 rc0
    diff_case_locale("U58", "en_US.utf8", &[s("-w"), b""], b"\xe4\xb8\xad\n"); // 零宽@字符边界 rc1
    diff_case_locale("U59", "en_US.utf8", &[s("-w"), b""], b"a\n"); // ASCII 零宽 rc1
    diff_case_locale("U60", "C", &[s("-w"), b"\xc3\xa9"], b"\xc3\xa9\n"); // C：字节非词 → rc0
    diff_case_locale(
        "U61",
        "C.utf8",
        &[s("-w"), b"\xc3\xa9"],
        b"\xc3\xa9\xc3\xa9\n",
    ); // C.utf8 éé rc1
    // —— D15 编码错误抑制+消息 ——
    diff_case_locale("U70", "en_US.utf8", &[s("-E"), b"x"], b"x\xff\n"); // 抑制+消息 rc0
    diff_case_locale("U71", "C.utf8", &[s("-E"), b"x"], b"x\xff\n");
    diff_case_locale("U72", "C", &[s("-E"), b"x"], b"x\xff\n"); // C：原样输出无消息
    diff_case_locale("U73", "en_US.utf8", &[s("-E"), b"x"], b"x\xff\nz\n"); // 好坏行交错：仅消息
    diff_case_locale("U74", "en_US.utf8", &[s("-c"), s("-E"), b"x"], b"x\xff\n"); // 计数 1 无消息
    diff_case_locale("U75", "en_US.utf8", &[s("-o"), s("-E"), b"x"], b"x\xff\n"); // 有效区间输出无消息
    diff_case_locale(
        "U76",
        "en_US.utf8",
        &[s("-F"), s("-o"), b"x\xff"],
        b"x\xff\n",
    ); // 坏区间 → 抑制+消息
    diff_case_locale(
        "U77",
        "en_US.utf8",
        &[s("-C1"), s("-H"), s("-e"), s("good")],
        b"good\nx\xff\nmore\n",
    ); // 坏 trailing 抑制
    diff_case_locale(
        "U78",
        "en_US.utf8",
        &[s("-C1"), s("-H"), s("-e"), s("good")],
        b"good\nq\xff\nq2\ngood2\n",
    ); // 坏 trailing 截断 + used 分隔符 + 下一组
    diff_case_locale(
        "U79",
        "en_US.utf8",
        &[s("-v"), s("-e"), b"y"],
        b"x\xff\ny\n",
    ); // -v 抑制+消息
    diff_case_locale("U80", "en_US.utf8", &[s("-a"), s("-E"), b"x"], b"x\xff\n"); // -a：不检查
    diff_case_locale("U81", "en_US.utf8", &[s("-q"), s("-E"), b"x"], b"x\xff\n"); // -q：静默 rc0
    diff_case_locale("U82", "en_US.utf8", &[s("-l"), s("-E"), b"x"], b"x\xff\n"); // -l：名字无消息
    diff_case_locale("U83", "en_US.utf8", &[s("-E"), b"z"], b"x\xff\n"); // 无候选 → rc1 静默
    diff_case_locale("U84", "en_US.utf8", &[s("-I"), s("-E"), b"x"], b"x\xff\n"); // -I：rc0 静默无消息
    diff_case_locale("U85", "en_US.utf8", &[s("-m1"), s("-E"), b"x"], b"x\xff\n"); // -m1：消息 rc0
    diff_case_locale("U86", "en_US.utf8", &[s("-E"), b"x"], b"x\xc3\n"); // 行尾截断序列 → 抑制+消息
    diff_case_locale(
        "U87",
        "en_US.utf8",
        &[s("-o"), s("-E"), b"a|b"],
        b"a\xffb\n",
    ); // 有效区间 a+b 输出
    diff_case_locale("U88", "en_US.utf8", &[s("-E"), b"a"], b"a\xffb\n"); // 命中+抑制+消息
    // —— 字符类/区间（glibc ≡ GNU）——
    diff_case_locale(
        "U90",
        "en_US.utf8",
        &[s("-E"), b"[[:alnum:]]"],
        b"\xe4\xb8\xad\n",
    ); // 中∈alnum
    diff_case_locale(
        "U91",
        "en_US.utf8",
        &[s("-E"), b"[[:alnum:]]"],
        b"\xc2\xb2\n",
    ); // ²∉alnum
    diff_case_locale("U92", "en_US.utf8", &[s("-E"), b"[.ch.]"], b"ch\n"); // 排序元素
    diff_case_locale("U93", "en_US.utf8", &[s("-E"), b"[a-\xc3\xa9]"], b"a\n"); // 区间端点命中
    diff_case_locale("U94", "en_US.utf8", &[s("-E"), b"[a-\xc3\xa9]"], b"z\n"); // 区间怪癖两侧一致 rc1
}

// ---------------------------------------------------------------------------
// M2-T12：--color 效果（GNU grep 3.11 实测；probeC1–C3 约 70 点锁定，机制
// 基线见 docs/COMPATIBILITY.md「color 输出实测语义基线」）。
// 管道侧：--color=always 体/头/上下文、GREP_COLORS 语法与 legacy 警告、
// WHEN 别名、-o/-z/-c/-l/-T 宽度、D15/NUL 交互、-f 时序（die 先于 help）。
// pty 侧：auto 模式矩阵（diff_case_pty）。非法值帮助文本差异（D10）不入
// 字节差分——args 单测断言结构（帮助 + rc0）。
// ---------------------------------------------------------------------------

#[test]
fn color_always_cases() {
    // —— 基本体（C1/C2/C3：默认 ms=01;31、sl="" 无行色）——
    diff_case("CO01", &[b"--color=always", b"a"], b"a\n", &[]);
    diff_case("CO02", &[b"--color=always", b"b"], b"abc\n", &[]);
    diff_case("CO03", &[b"--color=always", b"a"], b"aba\n", &[]);
    // —— 头组件（C4/C6/C49 形态；-H 强制前缀——单输入也发名）——
    diff_case("CO04", &[b"--color=always", b"-n", b"a"], b"a\n", &[]);
    diff_case("CO05", &[b"--color=always", b"-b", b"b"], b"abc\n", &[]);
    diff_case("CO06", &[b"--color=always", b"-H", b"a"], b"a\n", &[]);
    // —— 上下文与组分隔（C7/C70：se 色 '--'；间隙夹具）——
    diff_case(
        "CO07",
        &[b"--color=always", b"-C1", b"a"],
        b"a\nx\nb\n",
        &[],
    );
    diff_case(
        "CO08",
        &[b"--color=always", b"-C1", b"a"],
        b"a\nx\nz\nz2\na\n",
        &[],
    );
    diff_case(
        "CO09",
        &[b"--color=always", b"--group-separator=@@@", b"-C1", b"a"],
        b"a\nx\nz\nz2\na\n",
        &[],
    );
    // —— WHEN 别名（C31–C38；管道 → auto 系恒不着色）——
    diff_case("CO37", &[b"--color=ALWAYS", b"a"], b"a\n", &[]);
    diff_case("CO38", &[b"--color=yes", b"a"], b"a\n", &[]);
    diff_case("CO39", &[b"--color=force", b"a"], b"a\n", &[]);
    diff_case("CO40", &[b"--color=no", b"a"], b"a\n", &[]);
    diff_case("CO41", &[b"--color=none", b"a"], b"a\n", &[]);
    diff_case("CO42", &[b"--color=tty", b"a"], b"a\n", &[]);
    diff_case("CO43", &[b"--color=if-tty", b"a"], b"a\n", &[]);
    diff_case("CO44", &[b"--color", b"a"], b"a\n", &[]);
    // —— -o / -z / -m / 多模式 / -x / -w ——
    diff_case("CO45", &[b"--color=always", b"-o", b"b"], b"abc\n", &[]);
    diff_case(
        "CO46",
        &[b"--color=always", b"-o", b"-n", b"b"],
        b"abc\n",
        &[],
    );
    diff_case("CO47", &[b"--color=always", b"-o", b"a"], b"aba\n", &[]);
    diff_case(
        "CO48",
        &[b"--color=always", b"-z", b"-n", b"a"],
        b"a\0b\n",
        &[],
    );
    diff_case("CO49", &[b"--color=always", b"-m1", b"a"], b"a\nb\n", &[]);
    diff_case(
        "CO50",
        &[b"--color=always", b"-e", b"a", b"-e", b"b"],
        b"ab\n",
        &[],
    );
    diff_case(
        "CO51",
        &[b"--color=always", b"-x", b"axa"],
        b"axa\n",
        &[("f1", b"axa\n")],
    );
    diff_case(
        "CO52",
        &[b"--color=always", b"-w", b"axa"],
        b"axa\n",
        &[("f1", b"axa\n")],
    );
    // —— D15/NUL 交互（C83–C85/C90/C110–C113/C119）——
    diff_case(
        "CO53",
        &[b"--color=always", b"-a", b"-E", b"x"],
        b"x\xff\n",
        &[],
    );
    diff_case("CO54", &[b"--color=always", b"-E", b"x"], b"x\xff\n", &[]);
    diff_case(
        "CO55",
        &[b"--color=always", b"-o", b"-E", b"x"],
        b"x\xff\n",
        &[],
    );
    diff_case(
        "CO56",
        &[b"--color=always", b"-e", b"x"],
        b"",
        &[("nul1", b"a\0x\n")],
    );
    diff_case(
        "CO57",
        &[b"--color=always", b"-a", b"-e", b"x"],
        b"",
        &[("nul1", b"a\0x\n")],
    );
    diff_case(
        "CO58",
        &[b"--color=always", b"-o", b"-e", b"x"],
        b"",
        &[("nul1", b"a\0x\n")],
    );
    diff_case(
        "CO59",
        &[b"--color=always", b"-z", b"-n", b"-e", b"b"],
        b"",
        &[("nul2", b"a\0b\0")],
    );
    diff_case(
        "CO60",
        &[b"--color=always", b"-C1", b"-e", b"good"],
        b"",
        &[("bad1", b"good\nx\xff\nmore\n")],
    );
    diff_case(
        "CO61",
        &[
            b"--color=always",
            b"--binary-files=text",
            b"-o",
            b"-e",
            b"x",
        ],
        b"",
        &[("nul1", b"a\0x\n")],
    );
    // —— -c/-l/-q/-Z 形态（C50–C57）——
    diff_case(
        "CO62",
        &[b"--color=always", b"-c", b"a"],
        b"",
        &[("f1", b"a\n"), ("f2", b"b\n")],
    );
    diff_case(
        "CO63",
        &[b"--color=always", b"-l", b"a"],
        b"",
        &[("f1", b"a\n"), ("f2", b"b\n")],
    );
    diff_case(
        "CO64",
        &[b"--color=always", b"-q", b"a"],
        b"",
        &[("f1", b"a\n")],
    );
    diff_case(
        "CO65",
        &[b"--color=always", b"-Z", b"-H", b"a"],
        b"",
        &[("f1", b"a\n")],
    );
    diff_case(
        "CO66",
        &[b"--color=always", b"-Z", b"-c", b"a"],
        b"",
        &[("f1", b"a\n")],
    );
    diff_case(
        "CO67",
        &[b"--color=always", b"-H", b"-o", b"a"],
        b"axa\n",
        &[],
    );
    // —— 无尾换行 tail 边界（GNU 读取层补 eol；C-probe 实测）——
    diff_case_env(
        "CO68",
        &[b"--color=always", b"-e", b"abc"],
        b"abc",
        &[],
        &[("GREP_COLORS", "sl=01;32")],
    );
    // —— CRLF tail 排除 \r（GNU eol_size 语义）——
    diff_case_env(
        "CO69",
        &[b"--color=always", b"-e", b"ab"],
        b"ab\r\n",
        &[],
        &[("GREP_COLORS", "sl=01;32")],
    );
    // —— -T 宽度（C46/C81/C82/C115：管道 → 19 位；常规文件 → 位数）——
    diff_case("CO70", &[b"--color=always", b"-Tn", b"b"], b"abc\n", &[]);
    diff_case("CO71", &[b"--color=always", b"-Tb", b"b"], b"abc\n", &[]);
    diff_case("CO72", &[b"--color=always", b"-Tn", b""], b"\nx\n", &[]); // 空行匹配：GNU len!=0 → 无 tab
    diff_case(
        "CO73",
        &[b"--color=always", b"-nT", b"a"],
        b"",
        &[("big", b"abc\nzzz")], // st_size=7 → width=digits(8)=1
    );
}

#[test]
fn color_env_cases() {
    // —— GREP_COLORS 语法矩阵（C10–C27/C91/C92/C116/C117）——
    let sl = ("GREP_COLORS", "sl=01;32");
    diff_case_env(
        "CO10",
        &[b"--color=always", b"-C1", b"a"],
        b"a\nx\n",
        &[],
        &[sl],
    );
    diff_case_env(
        "CO11",
        &[b"--color=always", b"-v", b"-C1", b"-e", b"a"],
        b"y\na\nz\n",
        &[],
        &[("GREP_COLORS", "sl=32:cx=34:mc=33")],
    );
    diff_case_env(
        "CO12",
        &[b"--color=always", b"-v", b"-C1", b"-e", b"a"],
        b"y\na\nz\n",
        &[],
        &[("GREP_COLORS", "sl=32")],
    );
    diff_case_env(
        "CO13",
        &[b"--color=always", b"-v", b"a"],
        b"a\ny\n",
        &[],
        &[("GREP_COLORS", "rv:sl=01;32:cx=01;34")],
    );
    diff_case_env(
        "CO14",
        &[b"--color=always", b"-v", b"a"],
        b"a\ny\n",
        &[],
        &[("GREP_COLORS", "sl=01;32:cx=01;34")],
    );
    diff_case_env("CO15", &[b"--color=always", b""], b"abc\n", &[], &[sl]);
    diff_case_env(
        "CO16",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLORS", "ne:ms=31")],
    );
    diff_case_env(
        "CO17",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLORS", "ms=")],
    );
    diff_case_env(
        "CO18",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLORS", "xx=31:ms=32")],
    );
    diff_case_env(
        "CO19",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLORS", "ms=31:x")],
    );
    diff_case_env(
        "CO20",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLORS", "=31")],
    );
    diff_case_env(
        "CO21",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLORS", "ms=31=2")],
    );
    diff_case_env(
        "CO22",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLORS", "ms=3a")],
    );
    diff_case_env(
        "CO23",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLORS", "")],
    );
    diff_case_env(
        "CO24",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLORS", "ms=;")],
    );
    diff_case_env(
        "CO25",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLORS", ":ms=31")],
    );
    diff_case_env(
        "CO26",
        &[b"--color=always", b"-C1", b"a"],
        b"a\nx\n",
        &[],
        &[("GREP_COLORS", "mt=32:ms=33")],
    );
    diff_case_env(
        "CO27",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLORS", "ne")],
    );
    // —— legacy GREP_COLOR 与弃用警告（C27–C30/C76–C80）——
    diff_case_env(
        "CO28",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLOR", "01;32")],
    );
    diff_case_env(
        "CO29",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLOR", "x")],
    );
    diff_case_env(
        "CO30",
        &[b"--color=always", b"-n", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLOR", "01;32"), ("GREP_COLORS", "fn=33")],
    );
    diff_case_env(
        "CO31",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLOR", "01;32"), ("GREP_COLORS", "mt=33")],
    );
    diff_case_env(
        "CO32",
        &[b"--color=always", b"-s", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLOR", "01;32")],
    );
    diff_case_env(
        "CO33",
        &[b"--color=never", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLOR", "01;32")],
    );
    diff_case_env(
        "CO34",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLOR", ";")],
    );
    diff_case_env(
        "CO35",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLOR", "01;31;")],
    );
    diff_case_env(
        "CO36",
        &[b"--color=always", b"a"],
        b"a\n",
        &[],
        &[("GREP_COLOR", "12")],
    );
    // —— 警告与 -f die 的时序/抑制（GNU：die 先于 help；警告 -s 不抑制）——
    diff_case("CO74", &[b"-f", b"zzz-nofile-xyz", b"--help"], b"", &[]); // 两侧 rc2 + die 消息（先于 help）
    diff_case("CO75", &[b"-sf", b"zzz-nofile-xyz2", b"x"], b"", &[]); // -s 不抑制 die
}

#[test]
fn color_pty_auto_cases() {
    let f: [(&str, &[u8]); 1] = [("f1", b"a\nx\n")];
    // C93：TERM=xterm + tty + auto → 着色
    diff_case_pty("PTY01", &["TERM=xterm"], "{PROG} --color=auto a f1", &f);
    // C94：TERM=dumb → 不着色
    diff_case_pty("PTY02", &["TERM=dumb"], "{PROG} --color=auto a f1", &f);
    // C95：TERM 未设 → 不着色（should_colorize 需 TERM 非 NULL）
    diff_case_pty("PTY03", &["-u", "TERM"], "{PROG} --color=auto a f1", &f);
    // C96：TERM 空串 → 着色（≠ "dumb"）
    diff_case_pty("PTY04", &["TERM="], "{PROG} --color=auto a f1", &f);
    // C97：--color 无值（=auto）+ tty → 着色
    diff_case_pty("PTY05", &["TERM=xterm"], "{PROG} --color a f1", &f);
    // C98：never → 不着色
    diff_case_pty("PTY06", &["TERM=xterm"], "{PROG} --color=never a f1", &f);
    // C99：pty 内管道（grep stdout 非 tty）→ 不着色
    diff_case_pty(
        "PTY07",
        &["TERM=xterm"],
        "{PROG} --color=auto a f1 | cat",
        &f,
    );
    // C100：TERM=dutch（仅 dumb 特殊）→ 着色
    diff_case_pty("PTY08", &["TERM=dutch"], "{PROG} --color=auto a f1", &f);
    // C101：always + dumb + tty → 着色（always 忽略 tty/TERM）
    diff_case_pty("PTY09", &["TERM=dumb"], "{PROG} --color=always a f1", &f);
    // C102：-q + tty → 无输出（possibly_tty=false；out_quiet）
    diff_case_pty("PTY10", &["TERM=xterm"], "{PROG} --color=auto -q a f1", &f);
    // -q 早退与 possibly_tty：exit_on_match → auto 恒关（无输出可观测，
    // 仅 rc）；always 形态下 -q 仍静默
    diff_case_pty(
        "PTY11",
        &["TERM=xterm"],
        "{PROG} --color=always -q a f1",
        &f,
    );
}

// ---------------------------------------------------------------------------
// M4-T4/D16：断言量化族（未分组 `\b`/`\B` + `*`/`?`/`+`/`{...}`）
//
// GNU grep 3.11 引擎按 locale 分叉（实测锁定，probeL8/ctest）：
// - C locale：自有 DFA（树语义）——`{1}` 展开空 ≡ 裸断言、`*`/`?` ≡ ε
//   移除、`{0}` ≡ ε 移除（解析期 LIMWORD 离树 → 双端同走自有 DFA）。
// - UTF-8/多字节 locale：LIMWORD 在树 → dfasupported=false → glibc 回退
//   （RE_SYNTAX_EGREP）——`*?+` ≡ required 断言、有效区间恒死、溢出
//   dfaerror 小写。
// grep-rs 对齐 glibc/多字节语义。本组差分用例分两批：
// - C locale（diff_case）：双引擎一致 + 自有 DFA 一致形态；
// - en_US.utf8（diff_case_locale）：分叉形态（grep-rs == GNU-UTF8 目标）。
// 分叉且双端不一致的形态（`x\b{}` vs "x{}"、`x\b{2x}` vs "x{2x}" 等
// GNU-C 字面量 / GNU-UTF8 dead）不做差分——登记于 COMPATIBILITY D16。
// ---------------------------------------------------------------------------

#[test]
fn ere_assert_quant_cases() {
    // —— C locale：双引擎/自有 DFA 一致形态 ——
    // {0}/{0,0} ≡ ε 移除（解析期断言消失 → 选择 ≡ 裸 x）
    diff_case("AQ01", &[b"-E", b"-e", b"x\\b{0}"], b"xy\nx\nz\n", &[]);
    diff_case("AQ02", &[b"-E", b"-e", b"x\\B{0,0}"], b"xy\nz\n", &[]);
    // `+` → required 断言（双端一致：C 自有 DFA 与 glibc 回退同语义）
    diff_case("AQ03", &[b"-E", b"-e", b"x\\b+"], b"xy\n", &[]); // rc1
    diff_case("AQ04", &[b"-E", b"-e", b"x\\b+"], b"x\n", &[]); // rc0
    diff_case("AQ05", &[b"-E", b"-e", b"x\\B+"], b"x\n", &[]); // rc1（\B EOL 失败）
    diff_case("AQ06", &[b"-E", b"-e", b"x\\B+"], b"xy\n", &[]); // rc0
    // 无效形态字面量化（`\b` 前缀翻转 `{}` 命运：裸 x{} 为 rc2 错误）
    diff_case("AQ07", &[b"-E", b"-e", b"x\\b{}"], b"x\n", &[]); // rc1（字面 {}）
    diff_case("AQ08", &[b"-E", b"-e", b"x\\b{}"], b"x{}\n", &[]); // rc0（C 字面量）
    // 溢出：dfaerror 小写消息（断言后与裸 ESIZE 大写不同源）
    diff_case("AQ09", &[b"-E", b"-e", b"x\\b{99999999999}"], b"x\n", &[]);
    // 前导警告（\b/\B 不清 laststart）：`*` at start + ε ≡ 选择一切
    diff_case("AQ10", &[b"-E", b"-e", b"\\b*"], b"x\n", &[]);
    diff_case("AQ11", &[b"-E", b"-e", b"\\b{0}"], b"x\n", &[]); // {...} at start + ε
    // 分组形态（glibc 接受、双端 + 本实现一致）
    diff_case("AQ12", &[b"-E", b"-e", b"x(\\b){1}"], b"x\nxy\n", &[]); // rc0 "x"
    diff_case("AQ13", &[b"-E", b"-e", b"x(\\b)*"], b"xy\n", &[]); // ≡ ε → rc0
    // 前导无效区间：字面量化（双端一致 rc0）
    diff_case("AQ14", &[b"-E", b"-e", b"x\\b{2,1}"], b"x{2,1}\n", &[]);
    diff_case("AQ15", &[b"-E", b"-e", b"\\b{2,1}"], b"x{2,1}\n", &[]);
}

#[test]
fn ere_assert_quant_utf8_cases() {
    // —— en_US.utf8：分叉形态（grep-rs 对齐 GNU-UTF8/glibc 回退目标）——
    // `*`/`?` → required 断言（GNU-C ≡ ε 分叉，不在 C 组差分）
    diff_case_locale("AQ20", "en_US.utf8", &[s("-E"), s("x\\b*")], b"xy\n"); // rc1
    diff_case_locale("AQ21", "en_US.utf8", &[s("-E"), s("x\\b?")], b"xy\n"); // rc1
    diff_case_locale("AQ22", "en_US.utf8", &[s("-E"), s("x\\B*")], b"x\n"); // rc1
    // 有效区间 → 死（glibc 恒不匹配）
    diff_case_locale("AQ23", "en_US.utf8", &[s("-E"), s("x\\b{1}")], b"x\n");
    diff_case_locale("AQ24", "en_US.utf8", &[s("-E"), s("x\\b{0,1}")], b"xy\n");
    diff_case_locale("AQ25", "en_US.utf8", &[s("-E"), s("x\\B{1}")], b"xy\n");
    // 前导死 + 警告
    diff_case_locale("AQ26", "en_US.utf8", &[s("-E"), s("\\b{1}")], b"x\n");
    // 死模式族行为：-v 反转选中一切、-c 计 0、多模式 dead+live
    diff_case_locale("AQ27", "en_US.utf8", &[s("-vc"), s("x\\b{1}")], b"x\ny\n"); // 2 rc0
    diff_case_locale("AQ28", "en_US.utf8", &[s("-c"), s("x\\b{1}")], b"x\n"); // 0 rc1
    diff_case_locale(
        "AQ29",
        "en_US.utf8",
        &[s("-e"), s("\\b{1}"), s("-e"), s("y")],
        b"z\ny\n",
    ); // 仅 "y" rc0
    // 死片段在分组/类内不破坏编译
    diff_case_locale("AQ30", "en_US.utf8", &[s("-E"), s("x(\\b{1})y")], b"xy\n");
}

// ---------------------------------------------------------------------------
// M4-T4：超长记录差分（probeL6 17/17 等价核对映射——100KB/1MB 行、头/中/尾
// 命中、-n/-b/-o/-v/-c、上下文窗口、无尾换行、CRLF、-m、多模式、D15 字节）。
// 记录经 stdin 传入（单记录多记录混合）；LC_ALL=C（缺省 run_one）。
// ---------------------------------------------------------------------------

#[test]
fn long_record_cases() {
    // 100KB 行：头部命中（全行输出）
    let mut r100k = b"NEEDLE".to_vec();
    r100k.extend_from_slice(&b"a".repeat(100_000 - r100k.len() - 1));
    r100k.push(b'\n');
    diff_case("LR01", &[b"-E", b"-e", b"NEEDLE"], &r100k, &[]);
    // -o：100KB 行上的区间输出
    diff_case("LR02", &[b"-E", b"-o", b"-e", b"NEEDLE"], &r100k, &[]);
    // 1MB 行：中部命中 + -n -b 前缀
    let mut r1m = b"x".repeat(500_000);
    r1m.extend_from_slice(b"MID");
    r1m.extend_from_slice(&b"y".repeat(1_000_000 - r1m.len() - 1));
    r1m.push(b'\n');
    diff_case("LR03", &[b"-E", b"-n", b"-b", b"-e", b"MID"], &r1m, &[]);
    // -v：命中记录反转 → 无输出 rc1
    diff_case("LR04", &[b"-E", b"-v", b"-e", b"NEEDLE"], &r100k, &[]);
    // 无尾换行 200KB：输出不加换行
    let mut r200k = b"z".repeat(200_000 - 3);
    r200k.extend_from_slice(b"END");
    diff_case("LR05", &[b"-E", b"-e", b"END"], &r200k, &[]);
    // CRLF 长行：\r 在内容尾（tail/eol 边界）
    let mut rcrlf = b"c".repeat(50_000);
    rcrlf.extend_from_slice(b"needle\r");
    rcrlf.push(b'\n');
    diff_case("LR06", &[b"-E", b"-e", b"needle"], &rcrlf, &[]);
    diff_case("LR06o", &[b"-E", b"-o", b"-e", b"needle"], &rcrlf, &[]);
    // -C1 上下文：长行窗口 + 组分隔
    let mut ctx = b"h".repeat(1_000);
    ctx.push(b'\n');
    ctx.extend_from_slice(b"MID-line\n");
    ctx.extend_from_slice(&b"t".repeat(1_000));
    ctx.push(b'\n');
    diff_case("LR07", &[b"-E", b"-C", b"1", b"-e", b"MID"], &ctx, &[]);
    // -m1：达限早停（后续命中记录不输出）
    let mut mm = b"one\n".to_vec();
    mm.extend_from_slice(b"MID-two\n");
    mm.extend_from_slice(b"MID-three\n");
    diff_case("LR08", &[b"-E", b"-m", b"1", b"-e", b"MID"], &mm, &[]);
    // C locale 非法字节长行（无编码检查——全行输出）
    let mut rbad = vec![0xffu8];
    rbad.extend_from_slice(&b"q".repeat(50_000));
    rbad.push(b'\n');
    diff_case("LR09", &[b"-E", b"-e", b"q"], &rbad, &[]);
    // 多模式长记录（命中一次输出）
    diff_case(
        "LR10",
        &[b"-E", b"-e", b"NEEDLE", b"-e", b"OTHER"],
        &r100k,
        &[],
    );
    // -c 计数长记录
    diff_case("LR11", &[b"-E", b"-c", b"-e", b"MID"], &r1m, &[]);
}

// ---------------------------------------------------------------------------
// M4-T4：固定种子模糊差分（ROADMAP 验收：用例数增长、种子固定、最小失败转回归）
//
// 设计：
// - splitmix64 手写 PRNG（无外部依赖）；种子缺省 0x20261223（固定），环境变量
//   GREP_RS_FUZZ_SEED（十六进制）覆盖；用例数缺省 150，GREP_RS_FUZZ_CASES 覆盖
//   （用例数增长）；GREP_RS_FUZZ_ONLY=<idx> 单例重跑（最小失败复现入口）。
// - locale：en_US.utf8（grep-rs 对齐目标 = GNU 多字节/glibc 回退语义；
//   C-locale 自有 DFA 分叉已登记 D16/基线节 15，不入模糊）。
// - 生成器约束（规避已登记分叉形态，保证「两端必须一致」的模糊纯度）：
//   1. 区间恒有效（池内固定小值形态）——无效形态（`{}`/`{2x}`/`{n>m}`/未闭合）
//      与断言后无效组合已由 AQ 组/单测覆盖；
//   2. 首 token 非量词/`)`/`|`（前导操作符警告族 B 组已覆盖）；
//   3. 含 -o 时（-b 单独实测安全、-o 独有分叉——GNU -o/-b 区间恒走
//      stage-1 glibc raw，本方归一化后区间在退化形态上分叉，D16(2) 类）：
//      锚后不随量词/区间；**es 段首位置不随区间**（分支首 `|{0,2}`/开组后
//      `({2}`/剥算子后 `*{0,2}` → 本方 `()` 退化 vs glibc raw 字面量——
//      fuzz idx=27/195/381 实测）；断言后区间豁免（dead≡dead 一致）但
//      `{0}` 仍排除（D16(3)）；算子后不随区间（`x*{2}` 未锁角）；
//   4. 模式旗标互斥：-o 不与 -v/-x/-w/-c 同用（-v -o 等已知未锁形态）；
//      -x/-w 不入池（M01/M11/U 组已覆盖）；-vc 允许（AQ27 已验）。
//   5. **回退触发器排除（D16(5)，fuzz idx=44 发现）**：GNU dfasupported=false
//      → glibc 回退按合并串判定（RE_SYNTAX_EGREP + RE_NEWLINE_ALT）——与
//      本方自有 DFA 风格归一化在退化形态上分叉（前导 `{0,2}` 分支首 `()`
//      ≡ 选择一切 vs glibc raw 字面量；实测 UTF-8 `A|[a-c]|{0,2}` 于 "d"
//      GNU rc1/本方 rc0）。触发面（多字节 locale）：区间式 `[x-y]`、反
//      `[^...]`、`\b`/`\B`/`\<`/`\>`、后向引用（任意 locale）；枚举
//      `[abc]`/POSIX 命名类不触发（-i 亦不改变——实测）。生成器排除
//      `\b`/`\B` 与含内容类，类池仅留 POSIX 命名（不触发、保留覆盖）。
// - 失败工作流：mismatch → panic 携带 seed/idx/模式/记录/args 完整复现信息 →
//   GREP_RS_FUZZ_SEED/GREP_RS_FUZZ_ONLY 重跑 → 手工最小化 → 转 AQ 式回归用例。
// ---------------------------------------------------------------------------

/// splitmix64（公共域算法）——确定性序列，跨平台一致。
struct FuzzRng(u64);

impl FuzzRng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

const FUZZ_SEED_DEFAULT: u64 = 0x2026_1223;

fn fuzz_seed() -> u64 {
    std::env::var("GREP_RS_FUZZ_SEED")
        .ok()
        .and_then(|v| u64::from_str_radix(v.trim(), 16).ok())
        .unwrap_or(FUZZ_SEED_DEFAULT)
}

/// 模式生成：token ∈ {字面量, `.`, 操作符, 区间, 锚, 断言, 组, 交替, 字符类}。
/// `o_mode`（参数含 -o）施加约束 2/3（见组头注释）。返回字节模式（组闭合）。
fn gen_pattern(rng: &mut FuzzRng, o_mode: bool) -> Vec<u8> {
    const AL: &[u8] = b"abcdefABCDEF0123";
    // D16(5) 触发面（源码 dfa.c:1020/1093/1156 + 判别矩阵实测，-i 同）：
    // 触发 = 非 digit 命名类（alpha/space/…→ known_bracket_exp=false →
    // BACKREF）、非数字区间（`[a-c]`）、反 `[^...]`（MBCSET）、多字节字符
    // 入类、`\b`/`\B`/`\<`/`\>`（LIMWORD 族）、后向引用；不触发 =
    // `[[:digit:]]`（唯一 single_byte_only）、数字区间 `[0-9]`/`[0-4]`、
    // ASCII 枚举 `[abc]`（-i 折叠亦 setbit_wc 入 ccl）。类池仅留不触发形态；
    // 其余类/断言由 AQ/B/U 组覆盖。
    const CLS: &[&[u8]] = &[b"[[:digit:]]", b"[0-9]", b"[abc]", b"[XYZ]", b"[0147]"];
    const IVS: &[&[u8]] = &[
        b"{1}", b"{2}", b"{3}", b"{1,2}", b"{1,3}", b"{2,3}", b"{1,}", b"{2,}", b"{0,1}", b"{0,2}",
        b"{,2}", b"{,3}", b"{0}",
    ];
    let mut out: Vec<u8> = Vec::new();
    let n_toks = 1 + rng.below(10);
    let mut depth: i32 = 0;
    // 末位 token 语义标记：b'n'=锚、b'w'=断言、b'a'=原子（字面量/类/点/组闭）、
    // 其他 = 非原子（操作符/区间/开组/交替——量词可随）
    let mut last: u8 = 0;
    // es 段首跟踪（镜像 normalize_ere）：模式首/`(`/`|`/锚/断言/被剥 es
    // 算子置真；原子/类/点/`)`/推送算子/区间消费置假——o_mode 过滤规则用
    let mut es_g = true;
    for _ in 0..n_toks {
        let r = rng.below(1000);
        let mut cat = if r < 380 {
            0 // 字面量
        } else if r < 430 {
            1 // .
        } else if r < 530 {
            2 // * + ?
        } else if r < 640 {
            3 // {...}
        } else if r < 710 {
            4 // ^ $
        } else if r < 800 {
            5 // \b \B
        } else if r < 860 {
            6 // (
        } else if r < 900 {
            7 // )
        } else if r < 950 {
            8 // |
        } else {
            9 // [...]
        };
        // 约束过滤（重掷 → 字面量）
        let mut roll = false;
        if out.is_empty() && matches!(cat, 2 | 3 | 7 | 8) {
            roll = true; // 首 token 非量词/`)`/`|`
        }
        if cat == 5 {
            roll = true; // D16(5)：`\b`/`\B`（LIMWORD 族）触发回退——整体排除
        }
        if o_mode && es_g && cat == 3 && last != b'w' {
            // D16(2)：es 段首区间（分支首/开组后/剥算子后）→ 本方 `()` 退化
            // vs glibc raw 字面量——`-o` 区间分叉；断言后豁免（dead≡dead）
            roll = true;
        }
        if o_mode && last == b'q' && cat == 3 {
            roll = true; // 算子后区间（`x*{2}` 未锁角）
        }
        if matches!(cat, 2 | 3) && last == b'n' && o_mode {
            roll = true; // D16(2)：锚后不随量词（-o）
        }
        if roll {
            cat = 0;
        }
        match cat {
            0 => {
                out.push(AL[rng.below(AL.len())]);
                last = b'a';
                es_g = false;
            }
            1 => {
                out.push(b'.');
                last = b'a';
                es_g = false;
            }
            2 => {
                out.push(b"*+?"[rng.below(3)]);
                last = b'q';
                // es_g 不变：es 真 → 算子被剥（es 延续）；es 假 → 推送（es 已假）
            }
            3 => {
                // 区间池；D16(3)：断言后 + -o → 排除 `{0}`（ε 移除零区间 quirk）
                let mut pool = IVS;
                if o_mode && last == b'w' {
                    pool = &[
                        b"{1}", b"{2}", b"{3}", b"{1,2}", b"{1,3}", b"{2,3}", b"{1,}", b"{2,}",
                        b"{0,1}", b"{0,2}", b"{,2}", b"{,3}",
                    ];
                }
                out.extend_from_slice(pool[rng.below(pool.len())]);
                last = b'q';
                es_g = false; // 区间消费（余部按原子流动）
            }
            4 => {
                out.push(b"^$"[rng.below(2)]);
                last = b'n';
                es_g = true;
            }
            5 => {
                out.push(b'\\');
                out.push(b"bB"[rng.below(2)]);
                last = b'w';
                es_g = true;
            }
            6 => {
                out.push(b'(');
                depth += 1;
                last = 0;
                es_g = true;
            }
            7 => {
                if depth > 0 {
                    out.push(b')');
                    depth -= 1;
                    last = b'a';
                    es_g = false;
                } else {
                    out.push(AL[rng.below(AL.len())]);
                    last = b'a';
                    es_g = false;
                }
            }
            8 => {
                out.push(b'|');
                last = 0;
                es_g = true;
            }
            _ => {
                out.extend_from_slice(CLS[rng.below(CLS.len())]);
                last = b'a';
                es_g = false;
            }
        }
    }
    while depth > 0 {
        out.push(b')');
        depth -= 1;
    }
    out
}

/// 记录生成：1–3 条、每条 0–40 字符（同一字面字母表，含空格）；合成数据。
fn gen_records(rng: &mut FuzzRng) -> Vec<u8> {
    const AL: &[u8] = b"abcdefABCDEF0123 ";
    let n = 1 + rng.below(3);
    let mut buf = Vec::new();
    for _ in 0..n {
        let len = rng.below(41);
        for _ in 0..len {
            buf.push(AL[rng.below(AL.len())]);
        }
        buf.push(b'\n');
    }
    buf
}

/// 参数生成（约束 4：模式旗标互斥、-x/-w 不入池）。
fn gen_args(rng: &mut FuzzRng, pats: &[&[u8]], o_mode: bool) -> Vec<Vec<u8>> {
    let mut args: Vec<Vec<u8>> = vec![b"-E".to_vec()];
    if rng.below(100) < 30 {
        args.push(b"-n".to_vec());
    }
    if rng.below(100) < 20 {
        args.push(b"-b".to_vec());
    }
    if rng.below(100) < 25 {
        args.push(b"-i".to_vec());
    }
    if rng.below(100) < 25 {
        args.push(b"-m".to_vec());
        args.push(format!("{}", 1 + rng.below(3)).into_bytes());
    }
    if o_mode {
        args.push(b"-o".to_vec());
    } else {
        let mode = rng.below(100);
        if mode < 15 {
            args.push(b"-c".to_vec());
        } else if mode < 30 {
            args.push(b"-v".to_vec());
        } else if mode < 35 {
            args.push(b"-vc".to_vec());
        }
    }
    for p in pats {
        args.push(b"-e".to_vec());
        args.push(p.to_vec());
    }
    args
}

#[test]
fn fuzz_differential_cases() {
    let seed = fuzz_seed();
    let only = std::env::var("GREP_RS_FUZZ_ONLY")
        .ok()
        .and_then(|v| v.parse::<usize>().ok());
    let n = std::env::var("GREP_RS_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(150);
    let mut rng = FuzzRng::new(seed);
    let cwd = std::env::temp_dir();
    let refg = find_reference();
    for idx in 0..n {
        // 生成序列确定性：先全量生成再按 ONLY 跳过（复现运行一致）
        let o_mode = rng.below(100) < 40;
        let pat1 = gen_pattern(&mut rng, o_mode);
        let pat2 = if rng.below(100) < 30 {
            Some(gen_pattern(&mut rng, o_mode))
        } else {
            None
        };
        let recs = gen_records(&mut rng);
        let pats: &[&[u8]] = match &pat2 {
            Some(p2) => &[pat1.as_slice(), p2.as_slice()],
            None => &[pat1.as_slice()],
        };
        let args = gen_args(&mut rng, pats, o_mode);
        if only == Some(idx) || only.is_none() {
            let arg_refs: Vec<&[u8]> = args.iter().map(|a| a.as_slice()).collect();
            let ours = run_one_locale(
                Path::new(our_binary()),
                &arg_refs,
                &recs,
                &cwd,
                "en_US.utf8",
            );
            let theirs = run_one_locale(&refg, &arg_refs, &recs, &cwd, "en_US.utf8");
            let ctx = format!(
                "模糊差分失配：seed={seed:#x} idx={idx}\n复现：GREP_RS_FUZZ_SEED={seed:x} \
                 GREP_RS_FUZZ_ONLY={idx} cargo test --locked --test differential \
                 fuzz_differential_cases -- --nocapture\npat1={pat1:?} pat2={pat2:?}\n\
                 args={args:?}\nrecords={recs:?}\n参照: {theirs:?}\n本方: {ours:?}"
            );
            let our_out = normalize(&ours.stdout, Path::new(our_binary()));
            let their_out = normalize(&theirs.stdout, &refg);
            let our_err = normalize(&ours.stderr, Path::new(our_binary()));
            let their_err = normalize(&theirs.stderr, &refg);
            assert_eq!(our_out, their_out, "stdout 差异\n{ctx}");
            assert_eq!(our_err, their_err, "stderr 差异\n{ctx}");
            assert_eq!(ours.status, theirs.status, "退出状态差异\n{ctx}");
        }
    }
}
