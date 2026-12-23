# 第三方声明（THIRD-PARTY）

本项目**不重新分发**任何第三方代码或二进制。以下为构建/运行依赖清单；
版本以 `Cargo.lock` 为准，许可证经本机 crates.io 源码缓存核实
（2026-12-23）。

## 构建/链接期依赖

| crate | 版本 | 许可证 | 用途 |
| --- | --- | --- | --- |
| libc | 0.2.192 | MIT OR Apache-2.0 | POSIX FFI 类型与常量（regex_t 布局、REG_EXTENDED、setlocale/LC_ALL；测试夹具 mkfifo） |
| cc | 1.15.0 | MIT OR Apache-2.0 | 构建依赖：编译 `native/posix.c` 垫片 |
| shlex | 2.0.1 | MIT OR Apache-2.0 | cc 的传递依赖 |
| find-msvc-tools | 0.1.18 | MIT OR Apache-2.0 | cc 的传递依赖（以 Cargo.lock 为准） |

供应链审计（M5-T3，2026-12-23 本地实测）：`cargo audit` rc=0（RustSec
公告库 1683 条 × 上述 5 个依赖无命中）；`cargo deny check` rc=0
（advisories/bans/licenses/sources 全 ok——配置 `deny.toml`：白名单
MIT/Apache-2.0、禁重复版本与通配、仅 crates.io 官方 registry；自有
crate 许可证 2026-12-23 经用户决定为 MIT——原 `private.ignore` 例外按
到期条款撤销（例外登记见 docs/PROGRESS.md 批次 O/U），恢复全量检查）。审计工具（用户级安装，非本仓库依赖）：cargo-audit
0.23.0、cargo-deny 0.22.3。

许可证核实方式：读取 `~/.cargo/registry/src` 源码缓存中各 crate 的
`Cargo.toml` `license` 字段。**新增/升级依赖（含 dependabot PR）须同步更新
本表**并复核许可证。

## 运行时可选依赖（不捆绑、不重新分发）

- `libpcre2-8`（系统共享库）：仅 `-P` 时经 dlopen 加载；缺失时明确报错。
  许可证与分发条款随系统发行版，本仓库不包含其代码或二进制。

## 本项目自有代码

- `native/posix.c`：本项目自有垫片（无第三方版权）。

## 工具链（不重新分发）

- rustc / cargo：本地实测 1.100.1；MSRV 1.85.0（CI `msrv` job 复核）。
  工具链许可证（Apache-2.0 WITH LLVM-exception）随工具链分发，不在本仓库。

## 测试期参照（不链接、不分发）

- GNU grep 3.11（GPL-3.0-or-later）：仅作为差分测试/行为调查的参照程序
  在测试环境中调用，不被本项目链接或分发。