# grep-rs

grep 的 Rust 重写（学习项目，私有仓库）。二进制名 `grep-rs`。
Linux 行为对齐目标：GNU grep 3.11（参照 `/usr/bin/grep`）；
macOS 目标：Apple `/usr/bin/grep`（**已实测**——2026-12-22 本机对照：
18 夹具与 23 对齐点一致；平台分歧登记 D17）。
许可证：MIT（见 [LICENSE](LICENSE)）。

## 支持范围

- 平台：Linux（glibc，x86_64/arm64）为主对齐目标；macOS（Apple Silicon/Intel）
  已部分实测（2026-12-22 批次：夹具/对齐点通过，平台分歧 D17；矩阵中
  未单独实测条目标 VERIFY）。
- 正则后端：BRE/ERE → 平台 libc 的 POSIX `regcomp/regexec`（最左最长、
  支持反向引用）；`-F` 纯 Rust；`-P` → 运行时 dlopen 系统 `libpcre2-8`
  （缺失时明确报错，不捆绑分发）。
- 完整状态矩阵、已知差异（D1–D17 登记）与病理边界：
  [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md)（版本兼容表）。
- 进度与检查点：[docs/PROGRESS.md](docs/PROGRESS.md)；
  路线图：[docs/ROADMAP.md](docs/ROADMAP.md)。

## 构建

需要 rustc/cargo ≥ 1.85（MSRV；开发机实测 1.100.1，CI 以 1.85.0 复核）。

```sh
cargo build --locked            # 调试构建（target/debug/grep-rs）
cargo build --locked --release  # release 构建（target/release/grep-rs）
```

## 安装与卸载

安装为用户级（`~/.cargo/bin`），不改全局 PATH、不覆盖系统 grep：

```sh
cargo install --path . --locked   # 安装 grep-rs 到 ~/.cargo/bin
cargo uninstall grep-rs           # 卸载
```

## 使用示例

下列示例纳入冒烟测试（`tests/docs_examples.rs`；
`cargo test --locked --test docs_examples`）。每块以 `fixture:` 行在隔离
临时目录生成合成数据，`$` 行为命令（`grep-rs` 即待测二进制），
`#>` 行为期望输出、`#> rc=` 为期望退出码。

```sh smoke
fixture: printf 'abc\nabd\nxyz\n' > data.txt
$ grep-rs -E 'ab' data.txt
#> abc
#> abd
#> rc=0
```

```sh smoke
fixture: printf 'abc\nabd\nxyz\n' > data.txt
$ grep-rs -v 'ab' data.txt
#> xyz
#> rc=0
$ grep-rs -c 'ab' data.txt
#> 2
#> rc=0
```

```sh smoke
fixture: printf 'abc\nabd\nxyz\n' > data.txt
$ grep-rs 'q' data.txt
#> rc=1
$ grep-rs -w 'ab' data.txt
#> rc=1
```

```sh smoke
fixture: printf 'abc\nabd\nxyz\n' > data.txt
$ grep-rs -n 'xyz' data.txt
#> 3:xyz
#> rc=0
$ grep-rs -o 'bc' data.txt
#> bc
#> rc=0
```

```sh smoke
fixture: printf 'abc\nabd\nxyz\n' > data.txt
$ grep-rs -F 'abd' < data.txt
#> abd
#> rc=0
$ grep-rs -e xyz -e abd data.txt
#> abd
#> xyz
#> rc=0
```

```sh smoke
fixture: printf 'a\nb\nc\nd\n' > ctx.txt
$ grep-rs -C 1 'b' ctx.txt
#> a
#> b
#> c
#> rc=0
```

## 退出码

- `0`——至少选中一行（`-q` 提前退出时亦为 0）；
- `1`——无选中行；
- `2`——发生错误（与 GNU grep 对齐；多错误按模式序发射后 exit(2)）。

## 已知差异

- 帮助/版本文本如实报告本项目身份，**有意不冒充 GNU 全文**（登记差异
  D10；选项行为对齐 GNU）。
- 其余已登记差异（含病理组合与平台近似）：见
  [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) 差异登记表（D1–D17）。

## 测试

```sh
cargo test --locked --workspace          # 单元 + CLI + 文档示例 + 差分（需 GNU 参照）
cargo test --locked --test differential  # 差分测试（参照定位见下）
python3 tools/verify_fixtures.py         # 在参照 grep 上复核 18 个固定夹具
```

差分测试参照程序：环境变量 `GREP_RS_REF_GREP`（绝对路径）或自动探测
`/usr/bin/grep`、`/bin/grep`，并校验 `--version` 含 "GNU grep"；找不到
参照时测试失败（CI 中参照恒存在）。注意 PATH 上的裸 `grep` 可能是
非 GNU 实现（如 ugrep），**禁止**用作基线。

模糊测试（固定种子、可复现）：`GREP_RS_FUZZ_SEED`（十六进制）、
`GREP_RS_FUZZ_CASES`（用例数）、`GREP_RS_FUZZ_ONLY`（单例复跑，须同时
设置 `GREP_RS_FUZZ_CASES ≥ idx+1`）。失配 panic 携带完整复现上下文。

## 安全

测试只用隔离临时目录与合成数据；不扫描真实敏感目录、不读真实设备；
生产代码不调用外部 grep、不做 shell 搜索。详见 [SECURITY.md](SECURITY.md)。

## 开发

开发流程、本地/CI 命令、差分用例约定与恢复演练：
[CONTRIBUTING.md](CONTRIBUTING.md)。变更记录：[CHANGELOG.md](CHANGELOG.md)。
第三方声明：[THIRD-PARTY.md](THIRD-PARTY.md)。