# Debian GNU grep 3.11 兼容验收

验收日期为 2026-12-08。参考程序为 WSL Debian 的 `/usr/bin/grep` 3.11，候选程序为在同一环境构建的 `rgrep`。本项目自行实现参数解析、搜索计划、记录扫描、目录遍历、输出和进程状态。BRE/ERE 调用 glibc，Perl 正则调用系统 PCRE2。相邻学习项目 `hello-grep` 仅作为测试来源，本项目运行时无需该项目或 GNU grep。

## 退出状态如何判定

| 场景 | GNU grep 3.11 行为及本项目的回归标准 |
| --- | --- |
| 正常搜索 | 至少选中一行返回 0；没有选中行返回 1。反选 `-v` 先反转选行条件，再计算状态。 |
| 混合输入 | 常规搜索遇到缺失文件后继续搜索后续输入。即使有效文件命中，最终也返回 2。 |
| `-q`、`--quiet`、`--silent` | 首次命中立即返回 0。此前已报告的文件错误仍留在 stderr，尚未处理的文件不再打开。没有命中且发生输入错误时返回 2。 |
| `-s`、`--no-messages` | 抑制输入文件诊断。即使 stderr 为空，文件错误仍可导致返回 2。 |
| `-c`、`-L` | 无匹配的可读文件会打印计数 0，或由 `-L` 打印文件名。两者仍返回 1。多文件退出码按整次调用汇总。 |
| `-m0` | 普通搜索可以提前返回 1；`-Lm0` 仍检查操作数，列出可读文件，遇到缺失文件返回 2。 |
| 错误与信号 | 无效参数、无效模式、无法写入的 stdout 返回 2。管道读端提前关闭时可按 Unix 默认行为由 SIGPIPE 终止。可用 `/dev/full` 单独测试正常退出码的写错误。 |

完整复现步骤和修复前后的数据见[早期功能审查](REVIEW-F01-F06.md)。[回归用例](../tests/review.rs)对退出码、终止信号、两个输出流、输入文件是否被改写以及开放管道是否及时返回分别断言。

## 验收结果

| 测试 | 结果 |
| --- | --- |
| Rust 单元与集成测试 | 111 项通过，包含 18 项审查回归。格式检查和所有目标的 Clippy 严格检查通过。 |
| 早期 F01–F06 文本矩阵 | 480 组逐字节相同，修复前有 15 组差异。 |
| 参照测试矩阵 | 966 组，965 组相同，1 组验证程序版本标识，0 组意外差异。包含伪终端颜色和普通文件 stdin 位置。 |
| 本项目新增的参数交互矩阵 | 1088 组相同。覆盖 C 和 C.utf8 下的上下文、文件错误、二进制记录、输出模式与遍历规则组合。 |
| GNU 上游 BRE、ERE 和 Spencer 正则表 | 三个 locale 共 987 组，与本机 GNU 的输出、诊断和状态全部相同。 |
| GNU 上游功能脚本 | 在两套程序上分别执行 55 个脚本，均为 52 个通过、1 个跳过、2 个失败。逐项结果及失败输出一致。 |

官方脚本的两个共同失败为 `pcre-ascii-digits` 和 `pcre-utf8-w`，涉及内联 PCRE 数字类别和 UTF-8 单词边界。本机 GNU grep 的结果与上游脚本预期有出入。`unibyte-bracket-expr` 因缺少 ru_RU.KOI8-R locale 跳过。验收没有安装 locale 或改写上游预期来消除这些结果。

## 复跑

在 Debian 项目根目录执行。常规测试离线运行，官方脚本需另备 [GNU grep 3.11 发布包](https://ftp.gnu.org/gnu/grep/grep-3.11.tar.xz)，工具会校验完整归档的 SHA-256。

```bash
. ~/.cargo/env
cargo fmt --check
cargo build --offline
cargo test --offline
cargo clippy --offline --all-targets -- -D warnings
python3 tools/audit_compat.py
python3 tools/check_interactions.py

archive=target/gnu-validation/grep-3.11.tar.xz
python3 tools/check_upstream_tables.py "$archive"
python3 tools/check_upstream_cli.py "$archive" --compare-debian
```

[480 组复验命令](REVIEW-F01-F06.md#复跑-480-组普通文本对照)保留在首次审查中。官方 CLI 工具默认直接运行候选程序，遇到上述两个上游失败会返回非零。加 `--compare-debian` 会同时运行系统 grep，比较完整结果，只忽略 diff 文件头的时间戳。此模式通过表示二者结果一致。官方发布包校验值为 `1db2aedde89d0dea42b16d9528f894c8d15dae4e190b59aecc78f5a951276eab`。

## 边界与后续改进

- [参数清单](../README.md#已实现的参数)覆盖本机 GNU grep 3.11 帮助中的公开选项。帮助文本和版本标识保留本项目名称。非英文诊断翻译、其他发行版及 macOS 未验收。
- BRE/ERE 由 glibc 提供带长度的正则查找。单条记录超过 `INT_MAX` 字节时，当前接口会报告错误。大于 2 GiB 的**文件**可以由多条较短记录组成，两者应分别测试。扩展这项能力需要支持大偏移的匹配后端。
- GNU 的 `triple-backref` 在单独核对时，本机 GNU 未达到上游预期，本项目给出了上游期望的结果。保留此差异，不复刻该平台缺陷。它未计入上述 55 个功能脚本。
- 当前结果覆盖给定 locale、输入和选项组合。没有跑完整 GNU 发布测试套件，也没有得出吞吐量或峰值内存等同 GNU 的结论。优化固定字符串的多模式搜索或超长记录前，应先建立 release 基准，然后重跑上述功能矩阵。
