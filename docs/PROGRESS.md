# 进度

# 当前检查点

- 更新时间 / 分支 / 基准提交 / 工作树状态：2026-12-22 / `cc` / `02db333`（M3-T5 提交）/ 工作树：`src/engine/pcre.rs`（新）、`src/engine/mod.rs`、`src/engine/posix.rs`、`src/runner.rs`、`tests/differential.rs`、`docs/`（COMPATIBILITY/ROADMAP/PROGRESS）有未提交改动 = **M4-T1 `-P` PCRE2（dlopen 策略，D2 处置）+ D15 登记**，完成后按用户授权做模块级本地提交。
- 当前任务 / 状态：**M4-T1 完成（L-DONE），D2 已处置；新登记 D15（归 M4-T2）**。落地：`src/engine/pcre.rs`——dlopen `libpcre2-8.so.0`（RTLD_NOW）+ 手写 extern（选项位经验识别，无头文件：CASELESS=0x08、UTF=0x80000、ANCHORED=0x80000000、ENDANCHORED=0x20000000；逐位电池验证）+ PcreMatcher（find_from/find_all 零宽前进/anchored 单区间/Drop 释放）；编译选项 CASELESS|UTF（locale codeset=UTF-8 时，`nl_langinfo(14)` 实测钩子；UCP/MULTILINE 恒不置位）；左端优先（`-Po 'a|ab'` 于 `ab` → `a`，对照 `-E` → `ab`）；`-x` = 匹配期锚定覆盖（回溯至覆盖，`-xPo` 发覆盖区间）；错误文案 = pcre2 原文（同库同文，字节一致）；非法 UTF-8 主语 PCRE2 恒错误（rc=-23/-8 真值矩阵）→ 本方负 rc → 无匹配；`$`/`\Z` 尾随换行 PCRE2 原生。runner：移除 `-P` 报错块 → 单模式计数检查（`the -P option only supports a single pattern` rc2；先于编译、`-f` 读取错误先行、零模式 rc1）+ Kind::Pcre 接线 + compile(+anchored)。EngineError 增 Pcre/PcreUnavailable。**探测批次 probe2–probe7（C 电池矩阵）+ GNU shell 矩阵 ~80 点**固化进 COMPATIBILITY「-P PCRE2 实测语义基线」16 条。**D15 新登记**：UTF-8 locale 非法编码记录 GNU 分路径（单 token 快速路径命中：行模式抑制+消息+rc0、`-c` 计数、`-l/-L/-q` 原始选中、`-I` 仍选中；`-o` 全模式分段/惰性跳过区间；`-c`/行模式多 token 不中；`-z` 下编码检查仍生效；`-s` 不抑制消息）——本方暂一律无匹配（与 GNU `-c`/行模式多 token 一致，与单 token 快速路径及 `-o` 不一致）；C locale 两侧全一致；完整对齐归 M4-T2。差分新增 pcre_semantics_cases（P01–P21）+ pcre_utf8_locale_cases（U 组；run_one_locale/diff_case_locale 助手）；runner 单测 pcre_patterns_work；原 X03「-P 报错」断言移除。
- 变更范围（本批未提交）：src/engine/pcre.rs（新：垫片+PcreMatcher+7 单测）、src/engine/mod.rs（Kind::Pcre/Matcher::Pcre/compile +anchored/文档）、src/engine/posix.rs（EngineError 两新变体）、src/runner.rs（-P 接线+计数检查+文档）、tests/differential.rs（pcre_* 两组+locale 助手+X03 移除）、docs 三件。无用户其他改动需保留。
- 参照环境：WSL2 Linux 6.18.58 x86_64；`/usr/bin/grep` = GNU grep 3.11（md5 `73c418ece870d6912c2e3855f22b957b`，`-P` 用 PCRE2 10.46 = 本机 `libpcre2-8.so.0.14.0`）；**PATH 裸 `grep` 是 ugrep 7.8.4，禁止用作基线**；rustc/cargo 1.100.1；测试环境 `LC_ALL=C`、`TERM=dumb`、env 最小化（U 组用 LC_ALL=en_US.utf8/C.utf8）；非特权 uid 1000。locale 可用：C、C.utf8、en_US.utf8、POSIX。
- 最近验证（全部实际运行，2026-12-22）：
  - `cargo test --locked --workspace` → **154 通过 / 0 失败**（120 单元 + 11 CLI 集成 + 23 差分套件）；
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` → 通过；`cargo fmt --all -- --check` → 通过；
  - `cargo build --locked --release` → 通过；
  - `python3 tools/verify_fixtures.py --bin target/release/grep-rs` → 18/18 PASS（本批重建 release 后复核）；
  - M4-T1 探测：选项位电池（probe2：CASELESS/UTF/MULTILINE/UCP/UNGREEDY/DOTALL 逐位；probe3：ANCHORED/ENDANCHORED 匹配位 + wrap 对照）、`$`/`\Z`/`\z` 规则、非法主语 rc（-23/-8）、locale 钩子（nl_langinfo(14) 逐进程扫描——越界索引段错误）、GNU shell 矩阵（左端优先/单模式错误/`-x` 覆盖/`-w`/零宽/-b 偏移/UTF-8 locale 行为/D15 模式形状矩阵 ~60 点）。
- 待解决：无阻塞项。差异登记 D1–D15：D7、D11、D12、D13、D14 与 D2 已处置；D4/D5/D6/D8/D9/D10 待对应任务；**D15 待 M4-T2**。边界登记：树内字符设备需 root mknod、readdir 竞态、多 exclude-from 失败时序、`-f -` 与遍历 stdin 混用顺序、非 UTF-8 argv[0] 前缀 lossy、`-P` dlopen 失败文案自定（不可差分对照）。macOS 全部 VERIFY（本机不可测，按提示词保持待验证）。
- 下一步（从仓库根目录）：
  1. 提交 M4-T1（模块级，用户已授权）：`git add -A && git commit`；
  2. 之后按 ROADMAP：**M4-T3**（D4 未配对 `{` 归一化、D8 长选项缩写）、**M4-T5**（D9 regerror→GNU 文案映射）、**M4-T2**（locale 全组 + D15）、**M2-T12**（`--color` 效果）、**M4-T4**（差分扩充/模糊测试）。

## 历史简记

- 2026-12-22 批次 E：M3-T5 完成（提交 `02db333`）：非 UTF-8 诊断名字节精确化（D13 处置：file_diag/bin_diag 原始字节 write_all；差分 N01–N08）；同批测试先行暴露并修复既有解析 bug——长选项空格形式值参数被 parse_long 索引推进遗漏（N04 发现；GNU 实测：值原样消费/'-' 开头也消费/`--label` 不触发文件划分）+ args 单测。
- 2026-12-22 批次 D：M3-T1/T2 完成（提交 `ad648f1`）：`src/traverse.rs` 流式展开队列（操作数 argv 序 + 目录帧栈；readdir 序保留、深度无限、隐藏条目包含；路径连接 H27/H28；无操作数递归 → 隐式 cwd F12）；`-d/-r/-R` 后者优先、`-R` 跟随粘滞（H70/H70b）、`-r` lstat 静默跳过 / `-R` stat 跟随 + 环 (dev,ino) 检测 warning（H12/H24）、断链/ELOOP 诊断（T02/H25）、`-D` 动作矩阵（H13/H26/F02–F06）、过滤器 basename fnmatch + 优先级（G 系列）、exclude-from 缺失中止（G18）、前缀规则细化（H65b/H67/H79/H86）；D14 处置（诊断前刷新 stdout、写后刷新 stderr——合并捕获保序，traversal_merged_stream_order 验证）；探测批次 H/T/G/F 约 96 点固化进 COMPATIBILITY「目录遍历实测语义基线」；差分 traversal_* 6 组约 60 例。
- 2026-12-22 批次 C：M3-T3 完成（提交 `9bf7829`）：二进制检测（R1 窗口 98304 / R2 行级粘滞 / 消息流 / `-c` 段计数 / `-I` 分模式 EOF 覆盖 / `-z`/`-a` 禁用）+ 模式 LF 拆分（尾随 `\n` 空模式不对称）；D12 处置；探测批次 P/Z/X/B/W/R/S 约 90 点。
- 2026-12-22 批次 B：M1 全部 + M2 T1–T10 落地。完整 GNU getopt 兼容解析（排列/POSIXLY_CORRECT/连写/`-NUM` 简写/冲突检测/GNU 文案含 `-d` rc1 怪癖）；多输入模型与前缀规则（≥2 输入显名、`-H/-h` 覆盖、`--label`、`-T` tab、`-Z` NUL）；分隔符按行类型（匹配 `:`/上下文 `-`）；上下文状态机（间隙/合并/文件边界分隔、`-m` 窗口交互、达限后窗口内选中行作上下文）；`-w` 最左边界有效搜索、`-x` 覆盖等价判定、`-o` 零宽/绝对偏移、`-q/-c/-l/-L` 优先级与早停、`-m` 按输入计与 `-m0` 短路、退出码聚合（错误 2 > 选中 0 > 1）。差分基建：参照定位（校验 GNU 身份、缺失即失败）、超时排空 kill 回收、程序名归一化（全路径+basename→@PROG@）、env 最小化。语义探测 16 轮（~150 个参照行为点）固化进 COMPATIBILITY「实测语义基线」。
- 2026-12-22 批次 A：M0 完成。确认 `cc` 分支为空树新起点（`main`/`chatgpt` 旧实现 `rgrep` 仅历史参考）。FFI 方案：`native/posix.c` 垫片 + `build.rs`(cc) + `libc`；不用 `regex` crate 作主引擎（左端优先、无反向引用）。REG_STARTEND 约定经 C 实验确认（绝对起止偏移、范围可含 NUL）。
- 设计决策（M1 前固定）：BRE/ERE 用 POSIX `regcomp/regexec`（反向引用+最左最长，满足 T09/T10）；`-F` 纯 Rust；`-P` 未实现前明确报错。