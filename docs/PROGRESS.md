# 进度

# 当前检查点

- 更新时间 / 分支 / 基准提交 / 工作树状态：2026-12-22 / `cc` / `7635303`（M0–M2 里程碑提交）/ 工作树：`src/main.rs`、`src/runner.rs`、`tests/differential.rs`、`docs/`（ROADMAP/PROGRESS/COMPATIBILITY）有未提交改动 = **M2-T11 写错误/SIGPIPE 对齐**，完成后按用户授权做模块级本地提交。
- 当前任务 / 状态：**M2-T11 完成（L-DONE），D11 已处置**。落地内容：main.rs 启动恢复 SIGPIPE 默认处置（shell 实测两侧 PIPESTATUS=141）；runner.rs 写错误对齐——stdout 写失败 → 一次性 `{prog}: write error: {strerror}` + rc2（`emit_try!` 宏覆盖全部发出点 + 末尾刷新；`-s` 不抑制、`-q`+`/dev/full` → rc0，均实测）；stderr 写失败一律忽略（rc 不变，实测）；读错误诊断改 strerror 文案；移除生产路径 `expect`（ctx_engine 常量化）。新增差分 3 例全过。下一任务：**M3-T3 二进制检测**（已登记探测：消息走 stderr 带 prog 前缀、`-c/-l` 不受影响、`-v`/`-o`/`-n` 变消息、按块 sticky NUL 标志、早命中+晚 NUL 仍文本；还需块大小判别探测：match@~3000 + NUL@~5000 区分 4096/8192，及 -q/-C/-m/-L 与二进制交互、双二进制文件）。
- 变更范围：src/main.rs（SIGPIPE 恢复 + 安全说明）、src/runner.rs（emit_try!、写/读错误诊断、末尾刷新、去 expect）、tests/differential.rs（run_pipe_closed/run_custom 基建 + 3 新用例 + D10 注释笔误修正）、docs 三件。无用户其他改动需保留。
- 参照环境：WSL2 Linux 6.18.58 x86_64；`/usr/bin/grep` = GNU grep 3.11（md5 `73c418ece870d6912c2e3855f22b957b`，`-P` 用 PCRE2 10.46）；**PATH 裸 `grep` 是 ugrep 7.8.4，禁止用作基线**；rustc/cargo 1.100.1；测试环境 `LC_ALL=C`、`TERM=dumb`、env 最小化。
- 最近验证（全部实际运行，2026-12-22）：
  - `cargo test --locked --workspace` → **127 通过 / 0 失败**（105 单元 + 11 CLI 集成 + 11 差分套件，新增 closed_pipe_sigpipe_matches、write_error_devfull_matches、stderr_write_error_does_not_change_rc）；
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` → 通过；
  - `cargo build --locked --release` → 通过；
  - `python3 tools/verify_fixtures.py` → 参照 18/18 PASS；`--bin target/release/grep-rs` → 18/18 PASS；
  - M2-T11 探测补充：P1 缺文件+stderr→/dev/full → rc2；P2 `-s` 不抑制写错误诊断；P4 `-q`+stdout→/dev/full → rc0；P5 无错误源+stderr→/dev/full → rc0；shell 级 `yes | grep-rs | head -c` → PIPESTATUS=141（GNU 同 141）。
- 待解决：无阻塞项。差异登记 D1–D13：D7、D11 已处置；D4/D5/D6/D8/D9/D10/D12/D13 待对应任务。M4-T1（`-P`）候选方案：dlopen `libpcre2-8.so.0` + 手写 extern 声明（本机运行库存在、无开发头文件），实施前需探测 GNU `-P` 语义（UTF 模式、最左优先、错误文案）。macOS 全部 VERIFY（本机不可测，按提示词保持待验证）。
- 下一步（从仓库根目录）：
  1. **M3-T3 二进制检测**：先补判别探测（块大小、-q/-C/-m/-L/-v/-c 交互、双二进制文件、`--binary-files=` 三态），再写失败测试（NUL 默认 → stderr `PROG: (standard input): binary file matches` + rc0；无命中 → rc1 无消息；`-c`/`-l` 不受影响；`-a` 原样输出），后改 `src/runner.rs`/`src/input.rs`；
  2. 预期：`cargo test --locked --workspace` 全绿 + 新增用例通过；完成后本地 git commit（模块级）。

## 历史简记

- 2026-12-22 批次 B：M1 全部 + M2 T1–T10 落地。完整 GNU getopt 兼容解析（排列/POSIXLY_CORRECT/连写/`-NUM` 简写/冲突检测/GNU 文案含 `-d` rc1 怪癖）；多输入模型与前缀规则（≥2 输入显名、`-H/-h` 覆盖、`--label`、`-T` tab、`-Z` NUL）；分隔符按行类型（匹配 `:`/上下文 `-`）；上下文状态机（间隙/合并/文件边界分隔、`-m` 窗口交互、达限后窗口内选中行作上下文）；`-w` 最左边界有效搜索、`-x` 覆盖等价判定、`-o` 零宽/绝对偏移、`-q/-c/-l/-L` 优先级与早停、`-m` 按输入计与 `-m0` 短路、退出码聚合（错误 2 > 选中 0 > 1）。差分基建：参照定位（校验 GNU 身份、缺失即失败）、超时排空 kill 回收、程序名归一化（全路径+basename→@PROG@）、env 最小化。语义探测 16 轮（~150 个参照行为点）固化进 COMPATIBILITY「实测语义基线」。
- 2026-12-22 批次 A：M0 完成。确认 `cc` 分支为空树新起点（`main`/`chatgpt` 旧实现 `rgrep` 仅历史参考）。FFI 方案：`native/posix.c` 垫片 + `build.rs`(cc) + `libc`；不用 `regex` crate 作主引擎（左端优先、无反向引用）。REG_STARTEND 约定经 C 实验确认（绝对起止偏移、范围可含 NUL）。
- 设计决策（M1 前固定）：BRE/ERE 用 POSIX `regcomp/regexec`（反向引用+最左最长，满足 T09/T10）；`-F` 纯 Rust；`-P` 未实现前明确报错。