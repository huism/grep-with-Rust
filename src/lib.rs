//! grep-rs 库层：参数解析、模式编译、记录读取、筛选、上下文、输出与退出状态。
//!
//! CLI 层（`main.rs`）保持简短；本层注入读写器以便独立测试
//! （GREP_PROMPT.md 第 4 节）。生产路径不使用 `unwrap()`/`expect()`；
//! 错误统一转换为诊断消息与退出码。
//!
//! 模块划分：
//! - `args`：GNU getopt 兼容解析（实测语义基线见 docs/COMPATIBILITY.md）；
//! - `engine`：模式匹配（POSIX regex 垫片 + 固定串），选择与区间分离；
//! - `input`：记录读取（字节级、CRLF/NUL/末行无换行语义）；
//! - `binary`：二进制文件检测（窗口预扫描 + 首读回放，M3-T3）；
//! - `traverse`：流式目录遍历展开（-r/-R/-d/-D 与过滤器，M3-T1/T2）；
//! - `context`：上下文状态机（-A/-B/-C、组分隔、-m 交互）；
//! - `format`：前缀/分隔符/-T/-Z 输出格式；
//! - `runner`：搜索编排与退出状态聚合。

pub mod args;
pub mod binary;
pub mod color;
pub mod context;
pub mod engine;
pub mod format;
pub mod input;
pub mod runner;
pub mod traverse;
pub mod uni;

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;

/// 程序入口：返回进程退出码。
///
/// `prog` 为 argv[0]（GNU grep 实测：诊断前缀用完整 argv[0]，Usage 行用
/// basename）；`args` 为其余参数（按字节保留）。
pub fn run(
    prog: OsString,
    args: Vec<OsString>,
    stdin: impl Read,
    stdout: impl Write,
    mut stderr: impl Write,
) -> i32 {
    // 与 GNU grep 一致：从环境变量初始化 locale（setlocale(LC_ALL, "")）。
    // 必须先于任何 regcomp/regexec：影响字符类、折叠与多字节语义。
    // 失败时 libc 保持 "C" locale，行为退化为字节语义（可接受）。
    // **单元构建（cfg(test)）跳过 setlocale**：测试进程恒 C locale——套件
    // 断言依赖此前提（args quote_locale ASCII 引号、uni「单元进程未
    // setlocale」）；并行污染曾使 run_str 系测试按 LANG 改进程 locale，
    // 并发文案断言随机看到 ' ' 引号（CI run #5/#6 macos-15-intel lib
    // 失败根因——本地 16 核时序恒赢竞态、runner 时序翻转）。生产与
    // 集成测试构建（cfg(test) 关）行为不变。
    // SAFETY: 单线程启动阶段调用；空字符串指针为静态合法指针。
    #[cfg(not(test))]
    unsafe {
        libc::setlocale(libc::LC_ALL, c"".as_ptr());
    }
    let prog_str = prog.to_string_lossy().into_owned();
    let base = basename(&prog_str);
    // 实测：POSIXLY_CORRECT 存在（任意值，含空）即停止选项排列
    let posixly_correct = std::env::var_os("POSIXLY_CORRECT").is_some();
    match args::parse(&args, posixly_correct) {
        Ok(s) => {
            // GNU 实测：解析期警告（-u 遗留选项等）先于其余输出处置
            if !s.warnings.is_empty() {
                let mut err = std::io::BufWriter::new(&mut stderr);
                for w in &s.warnings {
                    let _ = writeln!(err, "{prog_str}: {w}");
                }
                let _ = err.flush();
            }
            if s.help {
                let mut out = std::io::BufWriter::new(stdout);
                let _ = write!(out, "{}", help_text(base));
                let _ = out.flush();
                return 0;
            }
            if s.version {
                let mut out = std::io::BufWriter::new(stdout);
                let _ = write!(out, "{}", version_text());
                let _ = out.flush();
                return 0;
            }
            runner::run(&s, &prog_str, stdin, stdout, stderr)
        }
        Err(e) => {
            let mut err = std::io::BufWriter::new(stderr);
            // 警告先于错误消息（GNU：getopt 序内已发出）
            for w in &e.warnings {
                let _ = writeln!(err, "{prog_str}: {w}");
            }
            match &e.raw {
                // 原始字节消息（D13 原则：非 UTF-8 路径诊断字节精确）
                Some(raw) => {
                    let _ = err.write_all(prog_str.as_bytes());
                    let _ = err.write_all(b": ");
                    let _ = err.write_all(raw);
                    let _ = err.write_all(b"\n");
                }
                None => {
                    if !e.message.is_empty() {
                        let _ = writeln!(err, "{prog_str}: {}", e.message);
                    }
                }
            }
            if e.usage {
                let _ = writeln!(err, "Usage: {base} [OPTION]... PATTERNS [FILE]...");
                let _ = writeln!(err, "Try '{base} --help' for more information.");
            }
            let _ = err.flush();
            e.code
        }
    }
}

/// Usage 行的程序名：basename(argv[0])（实测 pgrep-x 副本 → "pgrep-x"）。
fn basename(prog: &str) -> &str {
    Path::new(prog)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(prog)
}

/// 帮助文本：如实报告已实现功能与本项目身份（不冒充 GNU/Apple 软件）。
fn help_text(base: &str) -> String {
    format!(
        "Usage: {base} [OPTION]... PATTERNS [FILE]...\n\
Search for PATTERNS in each FILE. With no FILE, read standard input.\n\
\n\
{base} is a Rust re-implementation of grep. It is not GNU software and is\n\
not affiliated with the GNU Project or Apple. Behavior targets: GNU grep\n\
3.11 on Linux; Apple /usr/bin/grep on macOS (unverified).\n\
\n\
Implemented options (subset of GNU grep):\n\
  Pattern selection: -E -F -G -P -e PAT -f FILE -i -v -w -x -z\n\
  Miscellaneous:     -s -U (legacy no-op) -V --version --help\n\
  Output control:    -m NUM -b -n --line-buffered -H -h --label=LABEL -o\n\
                     -q -c -l -L -T -Z --color[=WHEN]\n\
  Context control:   -B NUM -A NUM -C NUM -NUM --group-separator=SEP\n\
                     --no-group-separator\n\
  Traversal:         -r -R -d ACTION -D ACTION --include --exclude\n\
                     --exclude-from --exclude-dir\n\
  Binary detection:  -a -I --binary-files=TYPE\n\
\n\
Notes: -P requires libpcre2-8 at run time (dynamic loading; a clear error\n\
is reported when it is missing). --color honors GREP_COLORS and the legacy\n\
GREP_COLOR. See docs/COMPATIBILITY.md for the full status matrix.\n\
\n\
Exit status: 0 if any line is selected, 1 otherwise; 2 if any error occurs\n\
(and -q did not exit early on a match).\n"
    )
}

fn version_text() -> String {
    format!(
        "{} {}\n\
Rust re-implementation of grep (behavior target: GNU grep 3.11 on Linux).\n\
This is not GNU software; it comes with NO WARRANTY, to the extent\n\
permitted by applicable law.\n",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn run_str(args: &[&str], stdin: &[u8]) -> (Vec<u8>, Vec<u8>, i32) {
        let argv: Vec<OsString> = args.iter().map(OsString::from).collect();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run(
            OsString::from("grep-rs"),
            argv,
            Cursor::new(stdin),
            &mut out,
            &mut err,
        );
        (out, err, code)
    }

    #[test]
    fn lib_t01_hit() {
        let (out, err, code) = run_str(&["hit"], b"miss\nhit\n");
        assert_eq!(out, b"hit\n");
        assert_eq!(err, b"");
        assert_eq!(code, 0);
    }

    #[test]
    fn lib_t02_miss() {
        let (out, _err, code) = run_str(&["hit"], b"miss\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
    }

    #[test]
    fn help_and_version_are_honest() {
        let (out, _, code) = run_str(&["--help"], b"");
        assert_eq!(code, 0);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("not GNU software"));
        assert!(text.contains("Usage: grep-rs"));
        let (out, _, code) = run_str(&["--version"], b"");
        assert_eq!(code, 0);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("grep-rs"));
    }

    #[test]
    fn usage_error_uses_basename() {
        let (_out, err, code) = run_str(&["--bogus"], b"");
        assert_eq!(code, 2);
        let text = String::from_utf8(err).unwrap();
        assert!(text.contains("unrecognized option '--bogus'"), "{text}");
        assert!(text.contains("Usage: grep-rs [OPTION]..."), "{text}");
    }
}
