# 进度

# 当前检查点

- 更新时间 / 分支 / 基准提交 / 工作树状态：2026-12-22 / `cc` / `9bf7829`（M3-T3 提交）/ 工作树：`src/traverse.rs`（新）、`src/lib.rs`、`src/args.rs`、`src/runner.rs`、`tests/differential.rs`、`Cargo.toml`（libc dev-dep）、`docs/`（COMPATIBILITY/ROADMAP/PROGRESS）有未提交改动 = **M3-T1/T2 目录遍历与过滤 + D14 输出流顺序处置**，完成后按用户授权做模块级本地提交。
- 当前任务 / 状态：**M3-T1/T2 完成（L-DONE），D14 已处置**。落地：`src/traverse.rs` 流式展开队列（操作数 argv 序 + 目录帧栈；readdir 序保留、"."/".." 跳过、深度无限、隐藏条目包含；路径连接单分隔符/尾随斜杠不重复/`./` 保留——H27/H28；无操作数递归 → 隐式 cwd 相对名——F12）。语义：目录操作数动作 `-d/-r/-R` 后者优先（args 既有赋值序即正确）；`-R` 跟随粘滞（args `-r` 改 `get_or_insert`——H70/H70b）；`-r` lstat 静默跳过非常规条目、`-R` stat 跟随（断链/ELOOP 诊断 rc2、环 (dev,ino) 祖先栈 → warning 不影响 rc、`-s` 可抑制、非常规 → `-D` 动作）；过滤器 basename fnmatch（include/exclude 族只作用文件、exclude-dir 只作用目录含操作数、exclude 优先、exclude-from 缺失 → 诊断 rc2 中止）；前缀规则细化 show_name = 操作数 >1 ||（递归 && 目录操作数）。**同批发现并处置 D14**：GNU stderr 无缓冲且诊断前刷新 stdout（合并捕获保序）——本方 diag/file_diag/bin_diag 统一「写前刷新 stdout、写后刷新 stderr」，差分 traversal_merged_stream_order（O_APPEND 同文件合并捕获）逐字节验证。**探测批次 H/T/G/F 约 96 点**固化进 COMPATIBILITY「目录遍历实测语义基线」12 条。差分新增 6 组（traversal_recursive_basics / symlinks_and_loops / filters / dir_actions / special_entries_and_permissions / merged_stream_order，约 60 例）+ runner 单测 traversal_recursive_tree + args 单测 recursive_follow_and_dir_precedence + traverse 单测 3。X01/X02/X04 由「明确报错」断言改为真实遍历差分（X03 `-P` 保留报错断言）。
- 变更范围：src/traverse.rs（新）、src/lib.rs（mod traverse）、src/args.rs（`-r`/`--recursive` 跟随粘滞 + 优先级单测）、src/runner.rs（遍历接线替换报错块、exclude-from 读取、前缀预判、Ctx/诊断函数加 out 刷新参数）、Cargo.toml（libc dev-dep）、tests/differential.rs（traversal_* 6 组 + X03 改造 + run_merged）、docs 三件。无用户其他改动需保留。
- 参照环境：WSL2 Linux 6.18.58 x86_64；`/usr/bin/grep` = GNU grep 3.11（md5 `73c418ece870d6912c2e3855f22b957b`，`-P` 用 PCRE2 10.46）；**PATH 裸 `grep` 是 ugrep 7.8.4，禁止用作基线**；rustc/cargo 1.100.1；测试环境 `LC_ALL=C`、`TERM=dumb`、env 最小化；非特权 uid 1000（权限/环/FIFO/socket 探测均以此身份）。
- 最近验证（全部实际运行，2026-12-22）：
  - `cargo test --locked --workspace` → **145 通过 / 0 失败**（113 单元 + 11 CLI 集成 + 21 差分套件）；
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` → 通过；`cargo fmt --all -- --check` → 通过；
  - `cargo build --locked --release` → 通过；
  - `python3 tools/verify_fixtures.py` → 参照 18/18 PASS；`--bin target/release/grep-rs` → 18/18 PASS（M3-T3 时复核，本批未触及夹具行为）；
  - M3-T1/T2 探测 ~96 点：H 系列（前缀/顺序/last-wins/粘滞/流式/权限）、T 系列（符号链接/环/断链/ELOOP/`-d` 矩阵）、G 系列（过滤器 basename/优先级/exclude-dir/exclude-from）、F 系列（设备/fifo/深度/空树/重复操作数/隐式 cwd）；补充探测：`-d recurse`/`-d skip`/`-r -d read` 无操作数（cwd/stdin/stdin——两侧一致）；合并流顺序手工对照（诊断/匹配交错逐行一致）。
- 待解决：无阻塞项。差异登记 D1–D14：D7、D11、D12、D14 已处置；D4/D5/D6/D8/D9/D10/D13 待对应任务。边界登记（COMPATIBILITY「目录遍历实测语义基线」11）：树内字符设备条目需 root mknod、readdir 竞态、多 exclude-from 失败时序、`-f -` 与遍历 stdin 混用顺序。macOS 全部 VERIFY（本机不可测，按提示词保持待验证）。
- 下一步（从仓库根目录）：
  1. 提交 M3-T1/T2（模块级，用户已授权）：`git add -A && git commit`；
  2. **M3-T5**（小任务，D13 处置）：file_diag/bin_diag/遍历诊断名改字节精确输出（OsStr 原始字节替代 `String::from_utf8_lossy`，非法 UTF-8 夹具入差分）；
  3. 之后按 ROADMAP：**M4-T1**（`-P`，先探测 GNU `-P` 语义：UTF 模式/最左优先/错误文案；方案 dlopen `libpcre2-8.so.0`）、**M4-T3**（D4/D8）、**M4-T5**（D9 错误文案映射）、**M2-T12**（`--color` 效果）。

## 历史简记

- 2026-12-22 批次 C：M3-T3 完成（提交 `9bf7829`）：二进制检测（R1 窗口 98304 / R2 行级粘滞 / 消息流 / `-c` 段计数 / `-I` 分模式 EOF 覆盖 / `-z`/`-a` 禁用）+ 模式 LF 拆分（尾随 `\n` 空模式不对称）；D12 处置；探测批次 P/Z/X/B/W/R/S 约 90 点。
- 2026-12-22 批次 B：M1 全部 + M2 T1–T10 落地。完整 GNU getopt 兼容解析（排列/POSIXLY_CORRECT/连写/`-NUM` 简写/冲突检测/GNU 文案含 `-d` rc1 怪癖）；多输入模型与前缀规则（≥2 输入显名、`-H/-h` 覆盖、`--label`、`-T` tab、`-Z` NUL）；分隔符按行类型（匹配 `:`/上下文 `-`）；上下文状态机（间隙/合并/文件边界分隔、`-m` 窗口交互、达限后窗口内选中行作上下文）；`-w` 最左边界有效搜索、`-x` 覆盖等价判定、`-o` 零宽/绝对偏移、`-q/-c/-l/-L` 优先级与早停、`-m` 按输入计与 `-m0` 短路、退出码聚合（错误 2 > 选中 0 > 1）。差分基建：参照定位（校验 GNU 身份、缺失即失败）、超时排空 kill 回收、程序名归一化（全路径+basename→@PROG@）、env 最小化。语义探测 16 轮（~150 个参照行为点）固化进 COMPATIBILITY「实测语义基线」。
- 2026-12-22 批次 A：M0 完成。确认 `cc` 分支为空树新起点（`main`/`chatgpt` 旧实现 `rgrep` 仅历史参考）。FFI 方案：`native/posix.c` 垫片 + `build.rs`(cc) + `libc`；不用 `regex` crate 作主引擎（左端优先、无反向引用）。REG_STARTEND 约定经 C 实验确认（绝对起止偏移、范围可含 NUL）。
- 设计决策（M1 前固定）：BRE/ERE 用 POSIX `regcomp/regexec`（反向引用+最左最长，满足 T09/T10）；`-F` 纯 Rust；`-P` 未实现前明确报错。