# 进度

# 当前检查点

- 更新时间 / 分支 / 基准提交 / 工作树状态：2026-12-22 / `cc` / `597674a`（M2-T11 提交）/ 工作树：`src/binary.rs`（新）、`src/lib.rs`、`src/runner.rs`、`tests/cli.rs`、`tests/differential.rs`、`docs/`（COMPATIBILITY/ROADMAP/PROGRESS）有未提交改动 = **M3-T3 二进制检测 + 模式 LF 拆分**，完成后按用户授权做模块级本地提交。
- 当前任务 / 状态：**M3-T3 完成（L-DONE），D12 已处置**。落地：R1 窗口（首读 ≤98304 字节含 NUL → 追溯抑制；边界实测 98303/98304，管道窗口=读取时刻已可用字节——GNU 短读同样，Z92）+ R2 行级粘滞标志（含 NUL 行起选中抑制，跨块粘滞 Z50）+ 消息流（stderr 一次性、`-s` 不抑制、name=输入名：stdin 用 label/"(standard input)"、文件用真实路径）+ 消息条件=窗口/标志后首个事件行（matched||sel；`-v` 下任何行）+ 行模式抑制（含上下文行/分隔符）+ `-c` 段级计数（`-m` 段限且**达限仍发计数尾**——顺带修复既有 bug：`-m` 达限 break 跳过计数尾）+ `-I` 分模式 EOF 覆盖（计数清零/行模式选中丢弃/`-l`/`-q` 早退）+ `-z`/`-a` 禁用检测。**同批发现并处置**：模式 LF 拆分（位置模式与 `-e` 按 `\n` 拆分、尾随 `\n` 产生空模式——与 `-f` 不对称）。探测批次 P/Z/X/B/W/R/S 约 90 点固化进 COMPATIBILITY「二进制检测实测语义基线」12 条。差分新增 4 组 53 例（B/W/R/S）+ cli 二进制测试更新，全过。下一任务：**M3-T1 遍历**（探测需求：`-r`/`-R` 符号链接策略、环、断链、FIFO/设备、`--include` 对普通操作数语义、`-d/-D` 动作矩阵）或 **M3-T5**（非 UTF-8 诊断名精确化，小任务）。
- 变更范围：src/binary.rs（新：WINDOW/PeekStream + 4 单测）、src/lib.rs（mod binary + 模块注释）、src/runner.rs（detect/prescan/supp/i_gate/消息/段计数/模式拆分/`-m` 尾修复）、tests/cli.rs（binary_nul_default_message_and_a_verbatim）、tests/differential.rs（binary_detection_cases / binary_window_boundary_cases / binary_rule2_cases / pattern_lf_split_cases）、docs 三件。无用户其他改动需保留。
- 参照环境：WSL2 Linux 6.18.58 x86_64；`/usr/bin/grep` = GNU grep 3.11（md5 `73c418ece870d6912c2e3855f22b957b`，`-P` 用 PCRE2 10.46）；**PATH 裸 `grep` 是 ugrep 7.8.4，禁止用作基线**；rustc/cargo 1.100.1；测试环境 `LC_ALL=C`、`TERM=dumb`、env 最小化。
- 最近验证（全部实际运行，2026-12-22）：
  - `cargo test --locked --workspace` → **135 通过 / 0 失败**（109 单元 + 11 CLI 集成 + 15 差分套件，差分含 ~160 diff_case 用例）；
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` → 通过；`cargo fmt --all -- --check` → 通过；
  - `cargo build --locked --release` → 通过；
  - `python3 tools/verify_fixtures.py` → 参照 18/18 PASS；`--bin target/release/grep-rs` → 18/18 PASS；
  - M3-T3 探测 ~90 点：窗口二分（98304 边界、文件/管道差异 Z92）、粘滞判别（Z50）、段计数全组（Z1–Z77：拆分粒度/空段/`-m` 段限/`-v` 段/`-a` 行）、`-I` 分模式（Z27–Z65：跳过/清零/早退/覆盖/`-L` 判定）、消息名（P43/S-label/F-label）、LF 拆分（t1–t9/F6/F7：尾随 `\n` 不对称、多 `-e`、三引擎、`-o` 区间）。
- 待解决：无阻塞项。差异登记 D1–D13：D7、D11、D12 已处置；D4/D5/D6/D8/D9/D10/D13 待对应任务。边界登记（COMPATIBILITY 基线节 12）：`-w/-x` 段级行为、管道窗口时序（GNU 同）、其他 GNU 版本窗口假定同值、`-v`+上下文+二进制组合、被抑制下多组分隔符。M4-T1（`-P`）BLOCKED：候选方案 dlopen `libpcre2-8.so.0` + 手写 extern 声明（本机运行库存在、无开发头文件），实施前需探测 GNU `-P` 语义。macOS 全部 VERIFY（本机不可测，按提示词保持待验证）。
- 下一步（从仓库根目录）：
  1. 提交 M3-T3（模块级，用户已授权）；
  2. **M3-T1 遍历**：先探测 GNU `-r/-R` 符号链接策略差异、环检测、断链、FIFO/设备文件、`--include/--exclude/--exclude-from/--exclude-dir` 对普通操作数的语义（既有登记：GNU 将 --include 作用于操作数）、`-d read/skip/recurse` 与 `-D` 动作矩阵、目录参数顺序；再实现（建议新 `src/traverse.rs`）+ runner 接线 + 差分 T-组用例；
  3. 或先做 **M3-T5**（小任务）：file_diag/bin_diag 诊断名改字节精确输出（OsStr 原始字节替代 lossy，D13 处置）。

## 历史简记

- 2026-12-22 批次 B：M1 全部 + M2 T1–T10 落地。完整 GNU getopt 兼容解析（排列/POSIXLY_CORRECT/连写/`-NUM` 简写/冲突检测/GNU 文案含 `-d` rc1 怪癖）；多输入模型与前缀规则（≥2 输入显名、`-H/-h` 覆盖、`--label`、`-T` tab、`-Z` NUL）；分隔符按行类型（匹配 `:`/上下文 `-`）；上下文状态机（间隙/合并/文件边界分隔、`-m` 窗口交互、达限后窗口内选中行作上下文）；`-w` 最左边界有效搜索、`-x` 覆盖等价判定、`-o` 零宽/绝对偏移、`-q/-c/-l/-L` 优先级与早停、`-m` 按输入计与 `-m0` 短路、退出码聚合（错误 2 > 选中 0 > 1）。差分基建：参照定位（校验 GNU 身份、缺失即失败）、超时排空 kill 回收、程序名归一化（全路径+basename→@PROG@）、env 最小化。语义探测 16 轮（~150 个参照行为点）固化进 COMPATIBILITY「实测语义基线」。
- 2026-12-22 批次 A：M0 完成。确认 `cc` 分支为空树新起点（`main`/`chatgpt` 旧实现 `rgrep` 仅历史参考）。FFI 方案：`native/posix.c` 垫片 + `build.rs`(cc) + `libc`；不用 `regex` crate 作主引擎（左端优先、无反向引用）。REG_STARTEND 约定经 C 实验确认（绝对起止偏移、范围可含 NUL）。
- 设计决策（M1 前固定）：BRE/ERE 用 POSIX `regcomp/regexec`（反向引用+最左最长，满足 T09/T10）；`-F` 纯 Rust；`-P` 未实现前明确报错。