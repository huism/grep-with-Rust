# 开发指南（CONTRIBUTING）

## 开发环境与工具版本（实测基线，2026-12-23）

- 本机：WSL2 Linux 6.18.58；rustc/cargo 1.100.1（edition 2024）。
  MSRV 1.85.0（CI `msrv` job 复核；本机已用 rustup 用户级工具链预核实测
  全套件通过）。
- 参照：`/usr/bin/grep` = GNU grep 3.11（md5
  `73c418ece870d6912c2e3855f22b957b`；`-P` 用 PCRE2 10.46）。PATH 上的裸
  `grep` 可能是非 GNU 实现（如 ugrep）——**禁止**用作基线。
- 辅助：python3（`tools/verify_fixtures.py` 与探测脚本）；actionlint
  1.7.12（CI 按 sha256 校验后安装）。
- 依赖：libc 0.2.192、cc 1.15.0（MIT OR Apache-2.0——见
  [THIRD-PARTY.md](THIRD-PARTY.md)）。
- 禁止事项（安全边界）：不覆盖系统 grep、不改全局 PATH、不安装全局软件；
  生产代码不调用外部 grep、不做 shell 搜索、不按夹具硬编码答案；参照程序
  仅用于测试/行为调查/基准。

## 本地命令（仓库根目录）

```sh
cargo build --locked                 # 调试构建
cargo build --locked --release       # release 构建
cargo test --locked --workspace      # 单元 + CLI + 文档示例 + 差分（需 GNU 参照）
cargo test --locked --test differential  # 差分测试（参照定位见下）
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo doc --locked --workspace --no-deps
python3 tools/verify_fixtures.py     # 在参照 grep 上复核 18 个固定夹具
python3 tools/verify_fixtures.py --bin target/release/grep-rs  # 本方二进制复核
```

差分测试参照程序：环境变量 `GREP_RS_REF_GREP`（绝对路径）或自动探测
`/usr/bin/grep`、`/bin/grep`，并校验 `--version` 含 "GNU grep"；找不到参照
时测试必须失败（CI 中参照恒存在）。

模糊测试（固定种子、可复现）：`GREP_RS_FUZZ_SEED=<hex>`（默认
`0x20261223`）、`GREP_RS_FUZZ_CASES=<n>`（默认 150）、`GREP_RS_FUZZ_ONLY=<idx>`
（单例复跑——**须同时设 `GREP_RS_FUZZ_CASES ≥ idx+1`**，否则默认 150 会跳过
该例造成假通过）。失配 panic 携带 seed/idx/pattern/record/args 完整复现
上下文（最小失败转回归）。

## CI

`.github/workflows/ci.yml`（M5-T1）：`test`（矩阵 ×4 原生 OS：
ubuntu-24.04 / ubuntu-24.04-arm / macos-15 / macos-15-intel；fmt + clippy +
release + lib/cli/docs_examples + rustdoc）、`differential`（Linux 显式：
参照身份校验 + 默认种子 + 额外种子 deadbeef 400 例 + fixtures 双复核）、
`msrv`（1.85.0 全套件）、`actionlint`。`.github/dependabot.yml` 覆盖 cargo +
github-actions（每周；仅产生 PR，不自动合并）。macOS job 不跑差分（基线为
Apple grep，待实测；本方错误文案对齐 glibc 源）。**CI 首跑待实测**（推送后
把实际结果记入 PROGRESS）。

## 测试分层

1. **单元**（`src/**` 内 `#[cfg(test)]`）：引擎归一化（normalize_ere /
   normalize_bre 状态机）、参数解析（getopt_long 全规则）、color、遍历等。
2. **CLI 集成**（`tests/cli.rs`）：真实子进程、逐字节断言 stdout/stderr/
   退出码；固定期望不依赖系统 grep，可独立运行。
3. **差分**（`tests/differential.rs`）：同环境、同工作目录布局下分别启动
   参照与本方，逐字节比较；用例按组编 ID（B/A/DA/CO/PTY/U/N/H/T/G/R/S/X/
   RX/AQ/LR/fuzz…）；规范化仅做程序名归一（`@PROG@`）等登记项。
4. **文档示例冒烟**（`tests/docs_examples.rs`）：解析 README 的
   ```` ```sh smoke ```` 块逐条执行（`fixture:`/`$`/`#>`/`#> rc=` 约定见
   该文件头注释）。
5. **夹具复核**（`tools/verify_fixtures.py`）：18 个固定用例在参照 grep 上
   复核；`--bin` 模式对本方二进制复核同一组期望。

## 如何新增差分用例

- 静态用例：在 `tests/differential.rs` 添加用例组函数（pattern/args/
  records/locale），复用 `run_one_locale` + 归一化；用例 ID 顺延组前缀。
- 模糊用例：修生成器 token/过滤器后用 `GREP_RS_FUZZ_ONLY` 复现（记得
  `CASES ≥ idx+1`）。
- 探测约定（行为调查——参照仅用于测试/调查/基准）：
  - 整命令包裹 ` { cmd; echo rc=$?; } | tr | sed ` 做归一——管道只作用于
    echo 段会造成假 DIVERGE；
  - 判别输入不得命中其他分支（先确认参照侧有判别力，如 `[[:alpha:]]` 用
    "5"、枚举类用不属枚举的字符）；
  - 安装版二进制与源码树行为有出入时**实测优先**（GNU 3.11 源码树在
    探测机 `/tmp` 下，非仓库内容）；
  - locale 依赖行为用 `env -i` 与全环境对照 bisect 定位。

## 恢复中断（恢复演练约定）

`docs/PROGRESS.md` 的「当前检查点」是唯一交接入口，结构：基准提交 / 工作树
状态 / 当前任务 / 变更范围（未提交）/ 参照环境 / 最近验证（实际运行记录）/
待解决（差异登记 + 边界登记）/ 下一步（下一条命令）。会话交接流程见
`GREP_PROMPT.md` 第 2/9 节与 `CLAUDE.md`「继续开发 grep」：先读
GREP_PROMPT.md、PROGRESS、ROADMAP、COMPATIBILITY → 检查 Git 工作树（保留
用户改动）→ 复测检查点命令 → 先补测试再实现 → 每个可验证步骤后更新检查点
并记录下一条命令。未实际开新会话的演练须明确记录为**仓库内模拟演练**
（M5-T5 验收要求）。

## 内存安全工具（GREP_PROMPT §6 条件项——实测 2026-12-23）

- **Miri**（nightly，用户级组件 `rustup component add --toolchain nightly
  miri`）：适用面 = 纯 Rust 逻辑层；FFI 边界函数不在 Miri 支持内。
  ```sh
  cargo +nightly miri test --lib engine::tests::normalize   # 16 例通过
  cargo +nightly miri test --lib color::                    # 5 例通过
  ```
  `args::` 前 6 例通过后 `d_and_d_errors` 触及 libc `nl_langinfo`——
  Miri 报 "can't call foreign function"（FFI 边界，非 UB 发现）；
  引擎/FFI 依赖测试不适用（依据记录于 PROGRESS 批次 S）。
- **ASAN**（原生依赖边界 = `native/posix.c` 垫片）：
  ```sh
  RUSTFLAGS="-Zsanitizer=address" CFLAGS="-fsanitize=address -fno-omit-frame-pointer" \
    cargo +nightly test --lib engine::posix                 # 15 例边界测试通过
  ```
  生效核验：测试二进制 `nm | grep -c __asan` > 0 且垫片目标文件含 asan
  符号。**注意**：单测二进制与垫片对象在 build script OUT_DIR
  （`target/debug/build/grep-rs/*/out/`）而非 `deps/`——查错目录会误判
  「未生效」。

## 正则后端与平台分支

- BRE/ERE → 平台 libc 的 POSIX `regcomp/regexec`（最左最长、反向引用）；
  错误文案 = libc regerror（glibc 上与 GNU bundled 文案表逐码字节一致已
  核对，D9）；macOS libc 文案/行为差异风险 → 相应矩阵条目标 **VERIFY**。
- GNU 引擎按 locale 分叉（C = 自有 DFA / UTF-8 = glibc 回退）登记于 D16——
  本方对齐 glibc/多字节语义（多数 locale）；GNU-C 分叉登记不复制。
- `-F` 纯 Rust；`-P` dlopen 系统 `libpcre2-8`（不捆绑；缺失时明确报错）。

## 依赖选择

- `libc`：POSIX FFI 的类型与常量的最小、经审核绑定来源（regex_t 布局不
  透明 → `native/posix.c` 垫片 + `build.rs` cc 编译）。
- 不用 `regex` crate 作主引擎：无法满足左端优先 + 反向引用（T09/T10）。
- 新增依赖须：同步更新 THIRD-PARTY.md、许可证审核、差异必要性论证。

## 内存模型

- 流式读取、逐记录处理；内存上界 ≈ 最长记录 + 上下文窗口（`-B/-A/-C`）+
  多模式计数；长记录已验证 100KB/1MB（LR01–LR11）。
- `-o` 区间与着色区间逐记录重算（登记项；性能基线归 M5-T4）；上下文行
  缓冲有窗口上界。
- 巨大模式展开：RE_DUP_MAX 溢出走 too_big 错误路径（不静默展开、不伪装
  未命中）；GNU 侧大区间展开缓慢属参照行为（D16(3)，不入自动矩阵）。

## 文档同步规则

- README 示例（```` ```sh smoke ```` 块）↔ `man/grep-rs.1` EXAMPLES 同源：
  改任一侧须同步另一侧并复跑 `cargo test --locked --test docs_examples`。
- 帮助文本（`src/lib.rs` `help_text`）须与已实现行为一致（D10 复核项：
  帮助选项清单 vs `src/args.rs` 的 LONG_OPTS 表/短选项分派）。
- 行为新增/变更同批更新：COMPATIBILITY 矩阵行 + 差异登记（如有分叉）+
  PROGRESS 检查点。

## 发布前检查清单（候选构建，M5-T6）

- [ ] 同一候选提交在目标原生平台矩阵冒烟（四组原生结果齐备）。
- [ ] 按系统与架构命名压缩包 + 校验值 + 依赖清单（THIRD-PARTY 同步）。
- [x] 许可证决定落地（MIT，2026-12-23：LICENSE + Cargo.toml 字段 +
      deny.toml 例外撤销）。
- [ ] `cargo audit` / `cargo deny` 无未处置高风险（M5-T3）。
- [ ] 性能报告归档（M5-T4）；恢复演练完成（M5-T5）。
- [ ] 对外发布需独立授权（默认仅生成候选产物）。