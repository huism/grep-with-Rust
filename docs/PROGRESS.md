# 进度

# 当前检查点

- 更新时间 / 分支 / 基准提交 / 工作树状态：2026-12-22 / `cc` / `ad648f1`（M3-T1/T2 提交）/ 工作树：`src/args.rs`、`src/runner.rs`、`tests/differential.rs`、`docs/`（COMPATIBILITY/ROADMAP/PROGRESS）有未提交改动 = **M3-T5 非 UTF-8 诊断名字节精确化 + 长选项空格形式修复**，完成后按用户授权做模块级本地提交。
- 当前任务 / 状态：**M3-T5 完成（L-DONE），D13 已处置**。落地：file_diag/bin_diag 改原始字节 write_all（诊断名/标签全链路字节精确，含非法 UTF-8；数据/前缀路径早已字节精确）；差分 non_utf8_diagnostic_names（N01–N08：缺失操作数/命中前缀/非法 --label 二进制消息/非法名二进制文件消息/-s 抑制/目录操作数诊断/遍历非法名树前缀+权限诊断）。**测试先行暴露并修复既有解析 bug**：长选项空格形式（`--label VALUE`）的值参数被 parse_long 索引推进遗漏 → 误作位置参数（N04 差分发现；GNU 实测确认：值按原样消费、以 '-' 开头也消费（`--label -n`/`--label --zzz`）、`--label` 不触发「位置参数全为文件」）——修复（consumed 偏移）+ args 单测 long_option_space_form_value + 基线 16/17 登记。边界登记：非 UTF-8 argv[0] 前缀仍 lossy（极罕见，未修）。
- 变更范围（本批未提交）：src/args.rs（parse_long 空格形式值消费修复 + 单测）、src/runner.rs（file_diag/bin_diag 字节精确化）、tests/differential.rs（assert_runs_same/diff_case_b 助手 + non_utf8_diagnostic_names）、docs 三件。无用户其他改动需保留。
- 参照环境：WSL2 Linux 6.18.58 x86_64；`/usr/bin/grep` = GNU grep 3.11（md5 `73c418ece870d6912c2e3855f22b957b`，`-P` 用 PCRE2 10.46）；**PATH 裸 `grep` 是 ugrep 7.8.4，禁止用作基线**；rustc/cargo 1.100.1；测试环境 `LC_ALL=C`、`TERM=dumb`、env 最小化；非特权 uid 1000（权限/环/FIFO/socket 探测均以此身份）。
- 最近验证（全部实际运行，2026-12-22）：
  - `cargo test --locked --workspace` → **147 通过 / 0 失败**（114 单元 + 11 CLI 集成 + 22 差分套件）；
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` → 通过；`cargo fmt --all -- --check` → 通过；
  - `cargo build --locked --release` → 通过；
  - `python3 tools/verify_fixtures.py --bin target/release/grep-rs` → 18/18 PASS（本批重建 release 后复核）；
  - M3-T5 探测：N04 失败暴露解析 bug → GNU 空格形式值语义三点确认（原样消费/'-' 开头也消费/--label 不触发文件划分）；D13 修复前后字节对照（lossy EF BF BD vs 原始 FF FF）。
- 待解决：无阻塞项。差异登记 D1–D14：D7、D11、D12、D13、D14 已处置；D4/D5/D6/D8/D9/D10 待对应任务。边界登记：树内字符设备条目需 root mknod、readdir 竞态、多 exclude-from 失败时序、`-f -` 与遍历 stdin 混用顺序、非 UTF-8 argv[0] 前缀 lossy。macOS 全部 VERIFY（本机不可测，按提示词保持待验证）。
- 下一步（从仓库根目录）：
  1. 提交 M3-T5（模块级，用户已授权）：`git add -A && git commit`；
  2. 之后按 ROADMAP：**M4-T1**（`-P`，先探测 GNU `-P` 语义：UTF 模式/最左优先/错误文案；方案 dlopen `libpcre2-8.so.0`）、**M4-T3**（D4/D8）、**M4-T5**（D9 错误文案映射）、**M2-T12**（`--color` 效果）。

## 历史简记

- 2026-12-22 批次 D：M3-T1/T2 完成（提交 `ad648f1`）：`src/traverse.rs` 流式展开队列（操作数 argv 序 + 目录帧栈；readdir 序保留、深度无限、隐藏条目包含；路径连接 H27/H28；无操作数递归 → 隐式 cwd F12）；`-d/-r/-R` 后者优先、`-R` 跟随粘滞（H70/H70b）、`-r` lstat 静默跳过 / `-R` stat 跟随 + 环 (dev,ino) 检测 warning（H12/H24）、断链/ELOOP 诊断（T02/H25）、`-D` 动作矩阵（H13/H26/F02–F06）、过滤器 basename fnmatch + 优先级（G 系列）、exclude-from 缺失中止（G18）、前缀规则细化（H65b/H67/H79/H86）；D14 处置（诊断前刷新 stdout、写后刷新 stderr——合并捕获保序，traversal_merged_stream_order 验证）；探测批次 H/T/G/F 约 96 点固化进 COMPATIBILITY「目录遍历实测语义基线」；差分 traversal_* 6 组约 60 例。
- 2026-12-22 批次 C：M3-T3 完成（提交 `9bf7829`）：二进制检测（R1 窗口 98304 / R2 行级粘滞 / 消息流 / `-c` 段计数 / `-I` 分模式 EOF 覆盖 / `-z`/`-a` 禁用）+ 模式 LF 拆分（尾随 `\n` 空模式不对称）；D12 处置；探测批次 P/Z/X/B/W/R/S 约 90 点。
- 2026-12-22 批次 B：M1 全部 + M2 T1–T10 落地。完整 GNU getopt 兼容解析（排列/POSIXLY_CORRECT/连写/`-NUM` 简写/冲突检测/GNU 文案含 `-d` rc1 怪癖）；多输入模型与前缀规则（≥2 输入显名、`-H/-h` 覆盖、`--label`、`-T` tab、`-Z` NUL）；分隔符按行类型（匹配 `:`/上下文 `-`）；上下文状态机（间隙/合并/文件边界分隔、`-m` 窗口交互、达限后窗口内选中行作上下文）；`-w` 最左边界有效搜索、`-x` 覆盖等价判定、`-o` 零宽/绝对偏移、`-q/-c/-l/-L` 优先级与早停、`-m` 按输入计与 `-m0` 短路、退出码聚合（错误 2 > 选中 0 > 1）。差分基建：参照定位（校验 GNU 身份、缺失即失败）、超时排空 kill 回收、程序名归一化（全路径+basename→@PROG@）、env 最小化。语义探测 16 轮（~150 个参照行为点）固化进 COMPATIBILITY「实测语义基线」。
- 2026-12-22 批次 A：M0 完成。确认 `cc` 分支为空树新起点（`main`/`chatgpt` 旧实现 `rgrep` 仅历史参考）。FFI 方案：`native/posix.c` 垫片 + `build.rs`(cc) + `libc`；不用 `regex` crate 作主引擎（左端优先、无反向引用）。REG_STARTEND 约定经 C 实验确认（绝对起止偏移、范围可含 NUL）。
- 设计决策（M1 前固定）：BRE/ERE 用 POSIX `regcomp/regexec`（反向引用+最左最长，满足 T09/T10）；`-F` 纯 Rust；`-P` 未实现前明确报错。