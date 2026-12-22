//! 文档示例冒烟测试（M5-T2，GREP_PROMPT 第 8 节「文档示例纳入冒烟测试」）。
//!
//! 解析 README.md 中 ```sh smoke 围栏块并逐条执行：
//! - `fixture: <sh>` 行：块起始时在隔离临时目录经 `sh -c` 生成合成数据；
//! - `$ <cmd>` 行：命令（首个 `grep-rs` 记号替换为待测二进制绝对路径）；
//! - `#> <text>` 行：期望 stdout（按序、逐字节）；
//! - `#> rc=<n>` 行：期望退出码（每个 `$` 命令必须有且仅以其收尾）。
//!
//! 环境隔离与 tests/cli.rs 一致：LC_ALL=C、TERM=dumb、清除 GREP_OPTIONS；
//! stdin 置 null（示例内的 `<` 重定向由 sh 处理）。stderr 不断言
//! （示例均为无错误路径）。临时目录用毕即删（仅本测试自建于 temp_dir）。
//!
//! 手册页 man/grep-rs.1 的 EXAMPLES 与 README 示例同源——修改任一侧须
//! 同步另一侧并复跑本测试（约定见 CONTRIBUTING.md）。

use std::path::PathBuf;
use std::process::{Command, Stdio};

/// 单个 `$` 命令用例：命令原文 + 期望 stdout（含尾换行）+ 期望退出码。
struct Case {
    line: usize,
    cmd: String,
    expect_out: Vec<u8>,
    expect_rc: Option<i32>,
}

/// 解析一个 ```sh smoke 块：返回（fixture 命令序列, 用例列表）。
fn parse_block(lines: &[(&str, usize)], block: usize) -> (Vec<String>, Vec<Case>) {
    let mut fixtures: Vec<String> = Vec::new();
    let mut cases: Vec<Case> = Vec::new();
    let mut cur: Option<Case> = None;
    for &(line, no) in lines {
        if let Some(rest) = line.strip_prefix("fixture: ") {
            assert!(
                cur.is_none(),
                "块 {block} 第 {no} 行：fixture 必须位于任何 $ 命令之前"
            );
            fixtures.push(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("$ ") {
            assert!(
                cur.is_none(),
                "块 {block} 第 {no} 行：上一用例缺少 `#> rc=` 收尾"
            );
            cur = Some(Case {
                line: no,
                cmd: rest.to_string(),
                expect_out: Vec::new(),
                expect_rc: None,
            });
        } else if let Some(rest) = line.strip_prefix("#> rc=") {
            let mut c = cur.take().expect("rc 行必须在 $ 命令之后");
            c.expect_rc = Some(
                rest.trim()
                    .parse()
                    .unwrap_or_else(|_| panic!("块 {block} 第 {no} 行：rc 值非法")),
            );
            cases.push(c);
        } else if let Some(rest) = line.strip_prefix("#> ") {
            let c = cur.as_mut().expect("#> 行必须在 $ 命令之后");
            c.expect_out.extend_from_slice(rest.as_bytes());
            c.expect_out.push(b'\n');
        }
        // 其余行（空行、`#` 注释、说明文字）忽略。
    }
    assert!(
        cur.is_none(),
        "块 {block} 收尾：最后一个 $ 命令缺少 `#> rc=`"
    );
    assert!(
        !cases.is_empty(),
        "块 {block}：没有任何可执行用例（$ 行缺失）"
    );
    (fixtures, cases)
}

/// 收集 README 中全部 ```sh smoke 块（块内行 + 起始行号）。
fn smoke_blocks(readme: &str) -> Vec<(usize, Vec<(&str, usize)>)> {
    let mut blocks: Vec<(usize, Vec<(&str, usize)>)> = Vec::new();
    let mut in_block = false;
    let mut start = 0usize;
    let mut buf: Vec<(&str, usize)> = Vec::new();
    for (no0, line) in readme.lines().enumerate() {
        let no = no0 + 1;
        let t = line.trim_end();
        if in_block {
            if t == "```" {
                blocks.push((start, std::mem::take(&mut buf)));
                in_block = false;
            } else {
                buf.push((t, no));
            }
        } else if t.trim_start().starts_with("```sh smoke") {
            in_block = true;
            start = no;
            buf = Vec::new();
        }
    }
    assert!(!in_block, "README：```sh smoke 围栏未闭合");
    blocks
}

/// sh 单引号安全包裹（二进制路径不含单引号；防御性转义）。
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[test]
fn readme_smoke_examples() {
    let readme_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("README.md");
    let readme = std::fs::read_to_string(&readme_path)
        .unwrap_or_else(|e| panic!("读取 {} 失败：{e}", readme_path.display()));
    let blocks = smoke_blocks(&readme);
    assert!(
        blocks.len() >= 6,
        "README 应至少含 6 个 smoke 块，实际 {}",
        blocks.len()
    );

    let bin = env!("CARGO_BIN_EXE_grep-rs");
    let root = std::env::temp_dir().join(format!("grep-rs-docex-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("创建临时根目录");

    for (bi, block) in blocks.iter().enumerate() {
        let dir = root.join(format!("block-{bi}"));
        std::fs::create_dir_all(&dir).expect("创建块临时目录");
        let (fixtures, cases) = parse_block(&block.1, block.0);
        for fx in &fixtures {
            let out = Command::new("sh")
                .arg("-c")
                .arg(fx)
                .current_dir(&dir)
                .env("LC_ALL", "C")
                .env("TERM", "dumb")
                .env_remove("GREP_OPTIONS")
                .stdin(Stdio::null())
                .output()
                .expect("spawn sh fixture");
            assert!(
                out.status.success(),
                "README 块 {} fixture 失败（rc={}）：{}",
                block.0,
                out.status,
                String::from_utf8_lossy(&out.stderr)
            );
        }
        for c in &cases {
            // 首个 `grep-rs` 记号替换为待测二进制（示例以命令名书写）。
            let cmd = if let Some(rest) = c.cmd.strip_prefix("grep-rs") {
                format!("{} {}", sh_quote(bin), rest)
            } else {
                panic!(
                    "README 块 {} 第 {} 行：示例命令须以 `grep-rs` 开头：{}",
                    block.0, c.line, c.cmd
                );
            };
            let out = Command::new("sh")
                .arg("-c")
                .arg(&cmd)
                .current_dir(&dir)
                .env("LC_ALL", "C")
                .env("TERM", "dumb")
                .env_remove("GREP_OPTIONS")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .expect("spawn sh 示例命令");
            let mut problems: Vec<String> = Vec::new();
            if out.stdout.as_slice() != c.expect_out.as_slice() {
                problems.push(format!(
                    "stdout 失配：期望 {:?}，实际 {:?}",
                    c.expect_out, out.stdout
                ));
            }
            if let Some(rc) = c.expect_rc {
                if out.status.code() != Some(rc) {
                    problems.push(format!(
                        "退出码失配：期望 {rc}，实际 {:?}（stderr: {}）",
                        out.status.code(),
                        String::from_utf8_lossy(&out.stderr)
                    ));
                }
            }
            if !problems.is_empty() {
                panic!(
                    "README 块 {} 第 {} 行示例失败：{}\n命令：{}",
                    block.0,
                    c.line,
                    problems.join("；"),
                    c.cmd
                );
            }
        }
        // 块级清理（仅本测试自建目录）。
        std::fs::remove_dir_all(&dir).expect("清理块临时目录");
    }
    std::fs::remove_dir_all(&root).expect("清理临时根目录");
}
