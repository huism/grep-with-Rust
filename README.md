# grep with Rust

Rust 命令行学习项目。兼容基准是 WSL Debian 上的 `/usr/bin/grep` 3.11。程序自行解析参数、遍历文件、扫描记录、输出结果并决定退出状态。正常运行不调用系统 grep。

## 构建与运行

在 Debian 的 `~/code/rust-learning/grep-with-Rust` 目录执行：

```bash
. ~/.cargo/env
cargo build --offline
./target/debug/rgrep --help
./target/debug/rgrep -nF '[ok]' tests/data/lines.txt
./target/debug/rgrep -Eon '[[:alpha:]]+' tests/data/lines.txt
printf 'before\nhit\nafter\n' | ./target/debug/rgrep -nC1 hit
./target/debug/rgrep -rl --include='*.rs' 'SearchPlan' src
```

使用现有 Rust、C 编译器、glibc 和 `libpcre2-8.so.0`。`build.rs` 编译本项目的薄 C 接口，使 Rust 可调用 glibc 的带长度正则 API；`-P` 动态链接系统 PCRE2。当前构建目标是 Debian GNU/Linux。

## 已实现的参数

| 功能 | 主要参数 |
| --- | --- |
| 匹配及模式来源 | 默认 BRE、`-G/-E/-F/-P`、`-e/-f`、`-i/-w/-x/-v`、`--no-ignore-case` |
| 记录与片段 | `-n/-b/-o/-T/-Z/-z`、`-H/-h`、`--label` |
| 每个输入与全局控制 | `-l/-L/-c/-m/-q/-s`、`--line-buffered` |
| 上下文与颜色 | `-A/-B/-C/-NUM`、组分隔符、`--color/--colour`、`GREP_COLORS` |
| 输入处理 | `-a/-I/-U`、`--binary-files`、`-d/-D/-r/-R`、包含与排除规则 |
| 命令行 | 长选项及无歧义的缩写、`--`、`POSIXLY_CORRECT`、`--help/-V` |

匹配返回 0，无匹配返回 1，通常的参数或文件错误返回 2。`-q` 已命中时可覆盖之前的文件错误。文件列表的退出状态仍由选中行决定。

## 开发与验收

- [代码结构与扩展方法](docs/ARCHITECTURE.md)
- [Debian GNU grep 兼容验收](docs/COMPATIBILITY.md)
- [开发进度与早期审查](PROGRESS.md)
- [GNU 与 macOS 参数对照笔记](docs/FUNCTIONS.md)

```bash
cargo fmt --check
cargo test --offline
cargo clippy --offline --all-targets -- -D warnings
cargo build --offline
python3 tools/audit_compat.py
python3 tools/check_interactions.py
```
