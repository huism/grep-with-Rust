# 路线图

状态流转：`TODO → DOING → VERIFY → DONE`（或 `BLOCKED`）。测试 ID 对应
`tests/data/fixtures.json`（T01–T18）、`tests/cli.rs`、`tests/differential.rs`
（W/C/P/M/I/E/X 用例组）与 `src/` 各模块单测。
平台标记：L-DONE=Linux(GNU grep 3.11) 已实测；M=macOS 待实测（VERIFY）；
DONE 仅在该任务目标平台证据齐备时授予。

## M0 基线

| ID | 任务 | 优先级 | 依赖 | 行为/验收 | 测试 | 状态 |
| --- | --- | --- | --- | --- | --- | --- |
| M0-T1 | 核对仓库现状、参照身份、工具链与 locale 记录 | 高 | - | COMPATIBILITY 参照条目 + D1 警告 | tools/verify_fixtures.py | DONE |
| M0-T2 | 初始化 `grep-rs`、Cargo.lock 纳入跟踪 | 高 | - | cargo build 通过、lock 未忽略 | - | DONE |
| M0-T3 | 检查点文档体系 | 高 | - | 四文件与现状一致 | - | DONE |
| M0-T4 | 18 夹具导入并参照复核 | 高 | M0-T1 | 参照 18/18 + 本方二进制 18/18 | tools/verify_fixtures.py | DONE |
| M0-T5 | 最小可运行 CLI 贯穿 | 高 | M0-T2 | T01/T02 真实子进程 | tests/cli.rs | DONE |

## M1 核心搜索

| ID | 任务 | 优先级 | 依赖 | 行为/验收 | 测试 | 状态 |
| --- | --- | --- | --- | --- | --- | --- |
| M1-T1 | 参数解析全表（GNU getopt 兼容：排列、POSIXLY_CORRECT、`--`、连写、`-NUM` 简写、长选项、冲突检测、数值规则、GNU 文案含怪癖） | 高 | M0-T5 | 解析单测 + E/W/C 差分组全过 | tests/differential.rs, src/args.rs | L-DONE（D8 缩写已于 M4-T3 处置；macOS VERIFY） |
| M1-T2 | 记录读取（\n/NUL、末行无换行、CRLF、分块不变性、读错传播、超长记录） | 高 | M0-T5 | T14/T16 + 读取器注入测试 | src/input.rs, cli.rs | L-DONE |
| M1-T3 | BRE 引擎（反向引用、区间、最左最长、非法表达式报错） | 高 | M0-T5 | T09/M13 | src/engine/posix.rs | L-DONE |
| M1-T4 | ERE 引擎与 `-o` 区间语义（零宽、非重叠、前进规则） | 高 | M1-T3 | T10/T11/M12/M14/W03 | engine 单测 + 差分 | L-DONE |
| M1-T5 | `-F` 固定串（同起始最长、NUL 原生、空模式） | 高 | M0-T5 | T03/M09 | engine/fixed.rs + 差分 | L-DONE |
| M1-T6 | `-v`/`-x`/多模式或关系/空模式语义 | 高 | M1-T3 | T04/T05/M01/M03/M11 | 差分 | L-DONE |
| M1-T7 | 文件输入（单/多、重复 `-`、缺失诊断、`-s`、`--label`、前缀规则、目录报错） | 高 | M1-T2 | T17/T18/I04–I09/P 组 | cli.rs + 差分 | L-DONE |
| M1-T8 | 退出码规则 + 差分基建（参照定位、超时排空、程序名归一化、逐字节比较） | 高 | M1-T7 | 差分组 >0 用例全过；缺失参照必须失败 | tests/differential.rs | L-DONE（~120 用例） |

## M2 输出与控制

| ID | 任务 | 优先级 | 依赖 | 行为/验收 | 测试 | 状态 |
| --- | --- | --- | --- | --- | --- | --- |
| M2-T1 | `-n` 行号（含上下文 '-' 分隔规则） | 高 | M1-T3 | T12/T13/C20 | 差分+format 单测 | L-DONE |
| M2-T2 | `-c` 计数（零计数、`-v`、多文件、`-Z`、`-lc` 差异登记） | 高 | M1-T3 | T07/P07/I16 | 差分 | L-DONE（`-lc` macOS 差异待 M 测） |
| M2-T3 | `-q`（首中即退、错误交互） | 高 | M1-T7 | T08/T18/I06/I07 | 差分 | L-DONE |
| M2-T4 | `-o`（非重叠、零宽、`-x -o` 覆盖区间、多模式同分） | 高 | M1-T4 | T10–T12/M02/M09/M14 | 差分 | L-DONE |
| M2-T5 | `-b`（绝对偏移规则、每输入重置、上下文行偏移） | 中 | M2-T4 | T12/P15/P16/C20 | 差分 | L-DONE |
| M2-T6 | `-H/-h/--label/-T/-Z` 前缀与分隔符全规则 | 中 | M1-T7 | P02–P13 组 | 差分+format 单测 | L-DONE（-T 上下文行组合由探测+实现一致性覆盖，边界待模糊测试复核） |
| M2-T7 | 上下文（组分隔/合并/间隙、`-v`/`-o`/`-m` 交互、文件边界、数字溢出防护） | 高 | M2-T1 | T13/C01–C20 + context 单测 | 差分+单测 | L-DONE |
| M2-T8 | `-m`（按输入计、`-m0` 短路、上下文窗口交互、非法值） | 中 | M1-T2 | T15/C09–C12/I12/I13/E07/E12 | 差分 | L-DONE |
| M2-T9 | `-l/-L`（早停、零中发名、`-Z`、混合文件） | 中 | M1-T7 | P05/P06/I13 | 差分 | L-DONE |
| M2-T10 | `-w`（边界搜索语义）DONE；`-i`：正则路径 REG_ICASE 一致，固定串 ASCII 折叠（Unicode 折叠已随 M4-T2 落地） | 中 | M1-T3 | W01–W06/M08 | 差分+单测 | L-DONE |
| M2-T11 | 输出缓冲、EPIPE/SIGPIPE 对齐（D11）、`--line-buffered` 效果 | 中 | M2-T1 | 关闭读端管道 + /dev/full + stderr 满差分 | 差分（已补 3 例） | L-DONE（SIGPIPE 恢复默认处置两侧实测 141；写错误一次性诊断+rc2、`-s` 不抑制、stderr 失败忽略均实测；`--line-buffered` 每行刷新已接线，缓冲效果不属字节级差分） |
| M2-T12 | 颜色（TTY 检测、GREP_COLORS、`--color` 效果与非法值全复现） | 低 | M2-T6 | 伪终端差分 | 差分（待补） | **L-DONE**（效果全落地：SGR 序列含 `\x1b[K`/`ne` 变体、GREP_COLORS 语法（中止/未知名/空名/mt 顺序/rv/ne）、legacy GREP_COLOR + 弃用警告（指针相等等价判据、-s 不抑制）、auto 三条件（possibly_tty/TERM/isatty）、体着色 middle/tail/mid 回绕等价/rv 互换/失衡 quirk、头/组分隔/-c/-l 着色、WHEN 全别名 + 非法值帮助怪癖接线；**同批既有缺口修复**：`-T` 对齐宽度（非常规 19 位/常规 st_size 位数）与空行 tab 规则（GNU len!=0）、`-f` 解析循环内即读（die 先于 help、-s 不抑制）、dev_null 消息门控；探测 probeC1–C3 ~70 点固化「color 输出实测语义基线」8 条；差分 CO01–CO75 + PTY01–PTY11（script pty harness，软跳过）+ color/format/args 单测；边界：`-v -o` 病态登记、pty 混合流禁入、着色区间逐记录重算（M5-T4）；macOS VERIFY） |

## M3 平台与文件系统

| ID | 任务 | 优先级 | 依赖 | 行为/验收 | 测试 | 状态 |
| --- | --- | --- | --- | --- | --- | --- |
| M3-T1 | `-r/-R` 递归、`-d/-D`、`--include/--exclude/--exclude-from/--exclude-dir`（含对普通操作数的过滤语义——GNU 实测 --include 作用于操作数） | 高 | M1-T7 | 遍历差分 | 差分 traversal_* 组 + src/traverse.rs 单测 | L-DONE（流式展开、`-d/-r/-R` 后者优先、basename 过滤、环检测、前缀规则细化；D14 输出流顺序同批处置；边界登记：树内字符设备需 root、多 exclude-from 失败时序） |
| M3-T2 | 符号链接（显式 vs 遍历、`-r`/`-R` 差异）、环、断链、FIFO、设备、权限（非特权身份验证） | 高 | M3-T1 | 隔离临时目录用例 | 差分 traversal_symlinks_and_loops / dir_actions / special_entries 组 | L-DONE（非特权 uid 1000 实测：`-r` lstat 跳过、`-R` stat 跟随+粘滞、环 warning、断链/ELOOP 诊断、fifo/socket `-D` 动作、chmod 000 诊断；边界登记：树内字符设备条目需 root mknod） |
| M3-T3 | 二进制检测（启发式范围实测、消息流 stderr、`-a -I --binary-files=` 三态、与 `-c/-l/-q/-v/-o/-n` 交互）+ 模式 LF 拆分（同批发现并处置） | 高 | M1-T2 | 差分（D12 处置） | 差分 B/W/R/S 组 + cli | L-DONE（窗口=98304 实测；消息条件=事件行；`-c` 段计数含 `-m` 达限发尾；`-I` 分模式 EOF 覆盖；边界登记：`-w/-x` 段级、管道窗口时序、GNU 版本差异） |
| M3-T4 | `-z/--null/-Z` 平台差异（Apple `-Z`=gzip 输入语义实测） | 中 | M2-T9 | 分别断言 | T14 + cli aa5 组 + probe5 电池 | 探测完成（批次 Y）+ **实现落地（批次 AA，2026-12-23）**：Apple `--null` 与 GNU `-z` 记录切分一致（T14 夹具 Apple 并排 18/18）；Apple `-Z`=解压已实现同名同义对齐（AA-1 选项层 `-Z` 粘滞 + AA-5 解压管线：gz 直通/bz2 魔数错回落/xz CONCATENATED/lzma alone——probe5 电池 54/54；同名反义分歧 D17 处置落地，Linux 侧 `-Z`=NUL 分隔 GNU 模型零改动）；余 `-z` 记录内嵌 `\n` 病态组合 VERIFY |
| M3-T5 | 非 UTF-8 路径与数据字节精确化（D13 诊断名）、非法 UTF-8 夹具 | 中 | M1-T2 | 字节夹具 | 差分 non_utf8_diagnostic_names（N01–N08） | L-DONE（诊断名/标签原始字节；同批修复长选项空格形式值消费 bug——N04 暴露；边界登记：非 UTF-8 argv[0] 前缀 lossy） |
| M3-T6 | Apple 平台选项探测（`-O -p -S` 等） | 低 | - | macOS 探测记录 | - | 完成（批次 Y，本机 macOS 实测）：探测记录固化于 COMPATIBILITY「Apple grep 实测语义基线」——身份（BSD grep 2.6.0-FreeBSD，md5 固化）/源码基线 text_cmds/系统 regex 平台事实（REG_ENHANCED/空模式 rc14/STARTEND+NUL/上限 255/BSD 文案/CODESET=0）/选项矩阵（`-O -p -S` fts 语义、include/exclude 最后规则赢、GREP_OPTIONS 支持、`-y` 弃用别名、`-NUM` 简写一致、getopt_long 缩写、选项子集无 --exclude-from/-T/-P/--group-separator）/退出码模型；平台分歧 D17 登记→**批次 AA 追平落地（2026-12-23，AA-1..AA-5；豁免：包装名检测/stdout 写失败文案/模式内嵌 NUL）** |
| M3-T7 | 压缩输入：GNU 无解压则复现拒绝行为；Apple `-Z` gzip 语义 | 低 | M3-T4 | 平台分别断言 | cli aa5 组 + probe5 电池 | 探测完成（批次 Y）+ **实现落地（批次 AA-5，2026-12-23）**：Apple `-Z` 解压细节实测+源码核对（file.c：gzip=zdopen zlib/魔数错普通文件 lseek(0) 回落原样读、管道 ESPIPE 即无命中、bzip2=BZ2、xz=lzma_stream_decoder CONCATENATED、lzma_alone）；GNU 侧无解压=压缩字节按普通数据处理（本方已一致——cmp 实测 gzip 文件无 `-Z` rc1）；**实现已落地**：用户确认追平——`native/decomp.c` C 垫片经 SDK tbd 存根链接系统 libz/libbz2/liblzma（非 dlopen、非外部命令；lzma ABI 自声明——SDK 无 lzma.h，abi_probe 实测系统库兼容+post-STREAM_END 良性）+ runner 输入管线分流（open 早探测=Apple "catches errors early"）+ errno 影子机制 + stdin-only rc + EOF 尾巴块照发；probe5 电池 54/54 + 回归 battery3 61/AA-2 49/probe4 系 112 全绿；豁免登记：包装名 zgrep 检测、stdout 写失败文案 |

## M4 语义补齐

| ID | 任务 | 优先级 | 依赖 | 行为/验收 | 测试 | 状态 |
| --- | --- | --- | --- | --- | --- | --- |
| M4-T1 | `-P` PCRE2 依赖策略（CI libpcre2-dev / 构建探测 / 动态加载三选一）+ 实现；缺失时明确报错 | 高 | M1-T4 | 不静默降级；PCRE2 10.46 差分 | 差分 pcre_* 组（P01–P21 + U 组）+ engine/pcre 单测 | L-DONE（D2 处置：dlopen `libpcre2-8.so.0` + 手写 extern + 选项位经验识别；左端优先/单模式计数/`-x` 锚定覆盖/UTF 随 locale/错误文案=pcre2 原文；边界：D15 已随 M4-T2 处置——`-P` 路径 GNU ≡ 本方（PCRE2 负 rc → rc1 静默两侧一致）） |
| M4-T2 | locale 全组：UTF-8 字符类/区间、`-i` Unicode 折叠（固定串路径与 PCRE CASELESS+UCP 评估）、`-w` Unicode 词构成、`LC_COLLATE`、**D15 非法编码记录分路径建模** | 中 | M2-T10 | UTF-8 locale 差分组（U 组已就位） | 差分（U 组扩展） | **L-DONE**（D15 已处置：命中判定 glibc≡GNU 全形状矩阵（旧「多 token 不命中」系探针夹具误判已纠正）；抑制/消息分层落地——行模式抑制+EOF `{prog}: {name}: binary file matches`、`-o` 逐区间、`-c` 计数不变、`-q/-c/-l` 无消息、`-I` 无消息、`-a`/C locale 不检查（MB_CUR_MAX≤1 门）；上下文粘滞 stalled/used 语义镜像 GNU prline/prpending；`-iF` Unicode 折叠（GNU fgrep_icase_charlen 判据 + counterpart 集镜像含 lonesome 19 表）；`-w` locale 词构成（iswalnum+`_`、无效字节非词）+ 零宽字符边界对齐；字符类/区间 glibc≡GNU（`[a-é]` 端点怪癖两侧一致）；PCRE CASELESS+UTF 无 UCP 仍折叠 é~É（U08 旧注纠正）；探测 probeL1–L5 ~155 点+补测固化「locale 与 Unicode 实测语义基线」9 条；差分 U01–U94 + context drive_bad 4 例 + fixed/uni/engine 单测；边界：toupper 字节稳定性近似、`-m`×编码病态、GNU 内部谓词不可观测） |
| M4-T3 | 选项交互全表复核 + 语法边缘归一化（D4 未配对 `{`、D8 长选项缩写、`*` 在组内等） | 中 | M2-* | 手册条目逐项映射 | 差分 B/A/DA 组 + engine/args 单测 | L-DONE（D4/D7/D8 处置：`engine::normalize_ere` 两阶段管线模型（前导/非前导花括号、操作符链、锚后段族 ε/保留锚/退化、溢出小写错误）+ 模式去重 + getopt_long 缩写全规则（等价类/歧义消息/resolved-name/-u 警告）+ `-d` argmatch 与 locale quotearg；边界登记 D9 范围扩展（包装格式/`-f` 前缀/多错误发射）与 D16（锚后病理链式组合、`-o`/`-b` 分叉、大区间展开慢）；macOS VERIFY） |
| M4-T4 | 差分扩充：重定向/伪终端/关闭读端、超长记录、属性与模糊测试（固定种子、最小失败转回归） | 中 | M1-T8 | 用例数增长、种子固定 | tests/ | 完成（长记录差分 LR01–LR11 就位（probeL6 17/17 已核等价）；模糊基建：splitmix64 固定种子 + env 覆盖 + 最小失败转回归（复现上下文 panic）+ 多种子扫 4×400 全绿；D16 复核后续：断言量化族/多锚链模型/组内 es 段首形状已处置、回退触发面 + `-o` 分支首退化区间登记并过滤；属性 = 生成器驱动固定种子模糊，重定向/pty 已就位（批次 J/L）） |
| M4-T5 | 错误文案对齐（D9：regerror 码→GNU 文案映射；二进制消息 M3 联动） | 低 | M1-T7 | 差分 stderr 断言 | 差分 RX 组 + 单测 | **L-DONE**（D9 已处置：glibc regerror 与 GNU bundled 表逐码 0–16 字节一致（C 探针全表核对）→ 无映射表、包装移除改裸 `{prog}: {msg}`；全部错误按模式序发射后 exit(2)（stage-2 警告/too-big 全不发、`-s`/`-q` 不抑制）；`-f` 来源 `{文件}:{行号}: ` 前缀（去重保留首现 origin、`-f -` → `-`、`-P` 无前缀——实测）；BRE 归一化 `normalize_bre` 消除 GNU 清除 INVALID_DUP 分叉：F1 段首 `\{` 字面量化、F2 连续重复 `\(`…`\)` 包裹（须转义形式——裸括号教训已固化探测）、F3 深度 0 `\)` 消息修正；RX01–RX61 差分 + engine/posix 单测；边界：NUL 模式 D6 另行、非 UTF-8 前缀 lossy、大区间 GNU 缓慢 D16(3)） |

## M5 验收

| ID | 任务 | 优先级 | 依赖 | 行为/验收 | 测试 | 状态 |
| --- | --- | --- | --- | --- | --- | --- |
| M5-T1 | CI 矩阵（Linux x86_64/arm64 + macOS arm64/intel）、actionlint、dependabot、SHA 固定、permissions 最小化、差分任务显式运行 | 高 | M1 | PR 至少两组原生运行 | .github/workflows | **完成**（run #8/#9 实测；arm64 macOS lane 由本地真机验证覆盖；PR 入口已备——cc→main 用户决定）：ci.yml 4 job——test（矩阵 ×4 原生 OS：ubuntu-24.04/ubuntu-24.04-arm/macos-15/macos-15-intel；fmt+clippy+release+lib/cli；macOS 不跑差分=Apple grep 基线待实测且本方对齐 glibc 文案源 D9/D15）、differential（显式：参照身份校验步骤 + GREP_RS_REF_GREP + 默认种子 150 + 额外种子 deadbeef 400 + fixtures 参照/本方 --bin 双复核）、msrv（1.85.0 全套件——本地 rustup 用户级工具链已核通过）、actionlint（release 1.7.12 sha256 校验安装；本地 lint 0 发现）；dependabot.yml（cargo + github-actions weekly）；actions/checkout SHA 固定（v7.0.1=3d3c42e…）、顶层 permissions contents: read、concurrency 分组；本地复核 2026-12-23 全过（MSRV 全套件 209/actionlint/YAML/runner 标签核实）。**CI 首跑已发生（run #1/#2 确定失败模式，批次 V 修复）**：根因 1 = cli.rs stdin 写竞态（低核 runner BrokenPipe panic——taskset 2 核本地复现并修复，解释 test×3+MSRV）；根因 2 = actionlint 单行 run: SC2086（runner 有 shellcheck、本机原缺——下载 shellcheck 0.10.0 本地复现并修复为块形式）；test 步骤已拆三命名步骤。run #3 证实批次 V 修复（test-x86/MSRV/differential-x86 过）；run #3 余项修复（批次 W）：actionlint = 批次 V 自引 CWD 回归（cd $RUNNER_TEMP → 仓库外 rc=3）——去 cd 修复（runner shellcheck 实版 0.9.0-1 本地对齐复现）；macos-15-intel lib = posix.rs glibc regerror 文案断言（8 处，src 唯一平台相关文案簇）——拆分为可移植行为测试 + `#[cfg(target_env="gnu")]` 文案门控；macos-15 = 基础设施取消（未运行）。run #5 证实批次 W actionlint 修复（✓ 且 Linux 全绿）；macos-15-intel lib 仍失败 → 批次 X 第二簇门控（posix 垫片 4 测试固定 glibc 实测语义/扩展：反向引用 ×2（glibc 扩展、BSD 不支持——**本地批次 Y enh 电池证伪：macOS BRE 原生支持反向引用、ERE 加 REG_ENHANCED 即可，Apple grep 正是如此**）/dot-NUL 显式/REG_STARTEND 约定——`#[cfg(target_env="gnu")]`；其余垫片测试为可移植 POSIX 语义保留）；macos-15 连续两次基础设施取消（未运行，疑 arm64 macOS runner 池）；**批次 Y 增补（run #3 后，本地 macOS 实测会话并行）**：test×3/MSRV/differential-x86 已过（批次 V 修复生效）；**actionlint 失败根因确诊**=lint 步骤 `cd "$RUNNER_TEMP"` 后 actionlint 向上找不到 git 项目 → "no project was found" rc=3（本地复现证实；修复=仓库根直接调用 `"$RUNNER_TEMP/actionlint"`，待 run #4 验证）；macOS job 源码修复（垫片 REG_ENHANCED/空模式合成/PCRE2 dlopen 平台候选/CODESET 常量——本机 lib 163+cli 11+docs 1 全绿 + MSRV 1.85 过）+ 新增 `brew install pcre2` 条件步骤（macOS runner 无系统 pcre2，`-P` 单测需 dlopen 加载）；**合并（2026-12-22）**：批次 Y 源码修复与批次 W/X 门控合流（远程门控保留未删、批次 Y 修复使断言在 macOS 可通过）。**arm 两 job（test clippy / differential-arm）失败仍未解**（确定性复现、镜像 Rust=1.100.1 同本地、无架构代码、日志匿名 403——**待用户粘贴日志：macos-15-intel step 8 + arm clippy + arm diff step 4**）。run #6 验证批次 X（macos-15-intel 仍失败）→ 批次 Y-远程（与本地批次 Y 同名，下称批次 Y-远程）根因修复：**run() setlocale 并行污染**（run_str 系测试按 runner LANG 改进程 locale → 并发 args ASCII 引号断言时序依赖假失败）——setlocale cfg(not(test)) 门控（测试恒 C locale、生产不变——双 locale 引号回归验证）；macos-15 连续 3 次基础设施取消（未运行）。arm 两 job 根因已解（用户提供 clippy 日志）：**c_char 符号性编译错误**（extern `*mut c_char` × `[0i8;512]` 直传——aarch64 c_char=u8 → E0308；differential-arm 同根因——编译同一 lib）→ regerror_text u8 缓冲 + 显式 cast；aarch64 类型检查验证过（CC 覆盖技巧；运行行为归 CI run #7）；macos-15-intel lib 根因 = run() setlocale 并行污染 → cfg(not(test)) 门控（批次 Y-远程，生产引号行为双 locale 回归验证）；用户提供 macos-15-intel lib 失败日志（159 测试/10 失败）→ 批次 Z-远程 三簇修复：pcre dlopen 平台候选名（macOS dylib + brew/MacPorts 绝对路径——与本地批次 Y 候选清单合并）+ 测试优雅 SKIP（Apple grep 无 -P——超出兼容扩展，D2 细化）+ PcreUnavailable 文案平台化；空模式 BSD REG_EMPTY vs glibc 接受 → 三测试平台分叉、无产品改动（D17 登记——**分叉被本地批次 Y 实测取代**：Apple grep matchall 命中、synthetic_empty 在位、测试改平台统一断言；登记改号 D18）；批次 X 门控分类与批次 Y 修复获日志证实（其余 149 全过）；**本地合并验证（2026-12-22）**：两次合并（远程批次 W/X `fe6e4df` + 批次 Y-远程 `aa5456c`）本地复测fmt/clippy rc=0、lib 161/cli 11/docs 1 全绿、actionlint rc=0；run #8 验证合并（run #7 归远程 `aa5456c`；矩阵四 job 预期全运行）；**远程会话追平验证（2026-12-23）**：run #8（`066a81a`）**9/9 全绿**；合并提交 `1d7ebd5` Linux 复测（套件 211/0/fmt/clippy/2 核 cli/aarch64 check/干净环境安装复现）全过 + run #9 **8/9 绿**（macos-15-intel ✓ 合并代码经 CI 验证；macos-15（arm64）间歇性基础设施取消——run #8 同 job 成功过）；run #10（`a1ce67f` 纯文档确认跑）**9/9 全绿**——最终 HEAD 完整平台证据、macos-15 arm64 完整运行（间歇取消确证为基础设施 flake：#5/#6/#7/#9 取消、#8/#10 成功） |
| M5-T2 | 文档：README、man/grep-rs.1、CONTRIBUTING、SECURITY、CHANGELOG、LICENSE 待定项、帮助文本复核（D10） | 中 | M2 | 示例入冒烟测试 | - | 完成：README（支持范围/构建/安装卸载/6 冒烟示例块/退出码/已知差异/测试/安全）+ man/grep-rs.1（全选项组/退出状态/兼容/ENVIRONMENT——GREP_COLORS 11 键名经 GNU color_dict 源码核对/EXAMPLES 与 README 同源/LICENSE 待决如实/渲染待实测——本机无 man/groff）+ CONTRIBUTING（环境版本/命令/测试分层/差分与探测约定/恢复演练约定/后端平台分支/依赖选择/内存模型/文档同步规则/发布前检查清单）+ SECURITY（支持版本/威胁边界/已知限制/披露流程——无公开远程则无可验证联络渠道、不虚构邮箱/供应链）+ CHANGELOG（里程碑汇总）+ THIRD-PARTY（libc 0.2.192 + cc 1.15.0 = MIT OR Apache-2.0 源码缓存核实；libpcre2-8 系统库不捆绑；参照 GNU grep GPL 不链接不分发）+ tests/docs_examples.rs（README smoke 块解析执行，11 例）+ ci.yml 增 docs_examples/rustdoc 步骤；LICENSE = 发布前待决项（后续已决为 MIT——批次 U）；D10 复核完成（结构一致 + 帮助选项 battery 49/49 + man 同源）；`cargo install --path . --locked` 隔离 root 端到端验证；210 测试全绿 |
| M5-T3 | 供应链：cargo audit、cargo deny、依赖审核（当前：libc、cc） | 中 | M0-T2 | 无未处置高风险 | CI | 完成：本地实测 `cargo audit` rc=0（RustSec 1683 公告 × 5 依赖：grep-rs/libc 0.2.192/cc 1.15.0/shlex 2.0.1/find-msvc-tools 0.1.18——cc 传递依赖入清单）+ `cargo deny check` rc=0（advisories/bans/licenses/sources 全 ok）；deny.toml：allow=[MIT, Apache-2.0]、multiple-versions/wildcards=deny、sources 仅 crates.io；自有 crate 许可待决 → 官方 private.ignore 路径（publish=false；例外登记理由/范围/到期=M5-T6/追踪项）；工具 cargo-audit 0.23.0 / cargo-deny 0.22.3（用户级安装）；THIRD-PARTY 补传递依赖；ci.yml supply-chain job + schedule 每周/workflow_dispatch（§7 定时审计）；无未处置高风险 |
| M5-T4 | 性能与资源：大文件/超长记录/多模式/密集命中/上下文内存有界；release 对比 GNU | 低 | M2 | 报告平台/规模/波动 | tools/bench.py（已建） | 完成：8 工作负载基准 + 规模级等价抽查（退出码全一致、计数类 stdout 逐字节一致）+ docs/PERFORMANCE.md 报告（平台/规模/波动/发现/限制/原始输出）：单模式 7–10×（glibc re_search vs GNU memchr/DFA 快速路径——引擎选型差异非缺陷）、多模式 529×（GNU 单 DFA vs 本方逐模式——架构性性能特征登记，改进方向列后续候选）、上下文窗口有界成立（-C 1000 窗口数据 ~68KB、实测 RSS 2.7MB 与文件大小无关）、着色 SGR 逐记录重算开销 ≈+100%@5MB 密集（登记项量化）、超长记录 1.9×@1MB；局限：单平台/tmpfs/RSS 短进程欠采样/N=3 |
| M5-T5 | 恢复演练（仓库内模拟：仅凭文件定位下一项、重跑记录命令） | 中 | 全部文档 | 演练记录写入 PROGRESS | - | 完成（2026-12-23 仓库内模拟演练——非新会话，按 §9 如实记录）：§5 步骤严格走——分支/HEAD/工作树/未跟踪/stash 复核干净；检查点记录命令全部复跑复现（210 测试/fmt/clippy/fixtures 18/18/deny rc=0/audit rc=0/bench quick rc=0/MSRV spot 163）；仅凭文件定位余项（M3-T4/T6/T7 平台阻塞、M5-T6 下一可执行项、CI 首跑/man 渲染/LICENSE 待决）；演练记录 = PROGRESS 批次 Q |
| M5-T6 | 候选构建：矩阵冒烟、按系统架构命名压缩包、校验值、依赖清单 | 低 | M5-T1 | 授权前只生成候选 | CI | 完成（候选已生成、未发布）：tools/make_candidate.py（可复现入口：版本/triple → release 构建 → 暂存组装（bin + README/CHANGELOG/THIRD-PARTY/man/COMPATIBILITY/PERFORMANCE + Cargo.lock + cargo-tree.txt + CHECKSUMS）→ 按系统架构命名 tar.gz → sha256sums → 冒烟：解压隔离临时目录 verify_fixtures --bin 18/18 + 基本行为抽查——实测 rc=0）；产物 dist/grep-rs-0.1.0-x86_64-unknown-linux-gnu.tar.gz（342815B，sha256 7c35241b…4a1601；.gitignore +/dist 不入库）；矩阵冒烟：本机 x86_64 通过，aarch64-linux 交叉补充证据受缺交叉 C 工具链限（cc-rs 需 aarch64-linux-gnu-gcc——不装全局软件）、darwin 目标本机无 SDK——均归 CI 原生 runner（首跑待实测；§7 单独编译结果不能证明运行行为）；deny.toml private.ignore 到期与 LICENSE 决定联动——LICENSE 已决为 MIT（2026-12-23 批次 U：例外撤销、全量检查恢复）；**候选按最终合并提交 `1d7ebd5` 再生成（远程追平验证）**：tar 350125B sha256 `9b7d7e7d627418549a445e7be99aeee9ae41fec4fc0bbe2707216a5c46911f35`（bin `16b1679e…e0e8b`；冒烟 18/18 + 基本行为过；干净环境 `cargo install --path . --locked` 复现过——version/`-c`/`-v -e ''` rc1/`-Fin`/`-P` 抽查正确） |