# 兼容矩阵

## 参照程序身份

| 平台 | 参照程序 | 版本 | 身份证据 | 状态 |
| --- | --- | --- | --- | --- |
| Linux x86_64 (WSL2) | `/usr/bin/grep`（绝对路径） | GNU grep 3.11 | md5 `73c418ece870d6912c2e3855f22b957b`；`--version` 存档于 PROGRESS；`-P` 报告 PCRE2 10.46 2025-08-27；动态链接 `libpcre2-8.so.0`、`libc.so.6` | 已验证 |
| macOS (Darwin) | `/usr/bin/grep`（避免 Homebrew `ggrep`） | 待探测 | 待记录版本、Apple text_cmds 源码基线 | **VERIFY：本机为 Linux，无 macOS 环境** |

环境警告（D1 详情）：开发机 shell 中裸命令 `grep --version` 实测输出 **ugrep 7.8.4**（用户 profile 的函数/别名把 `grep` 指向 ugrep）；`which -a grep` 与 `/usr/bin/grep --version` 均指向 **GNU grep 3.11**。两者是不同文件。所有参照调用必须使用绝对路径 `/usr/bin/grep`（差分测试与 `tools/verify_fixtures.py` 已固化该规则，并校验 `--version` 含 "GNU grep"）。

夹具核对环境：`LC_ALL=C`、`TERM=dumb`、管道输入输出、独立临时目录（`absent` 不存在）。18 例已于 2026-12-22 在参照与**本仓库 release 二进制**双复核 18/18 PASS（`python3 tools/verify_fixtures.py [--bin target/release/grep-rs]`）。

## 兼容目标

默认：Linux 对齐 GNU grep 3.11；macOS 对齐 Apple `/usr/bin/grep`（版本待实测）。用户未指定"两端统一 GNU 基准"，故按原生基线分别对齐；共同用例两端都跑，平台特有选项分开断言。

## 差异与未解决项登记

| 编号 | 平台/范围 | 差异 | 处置 | 关联任务 |
| --- | --- | --- | --- | --- |
| D1 | 开发机 | PATH 默认 `grep` 为 ugrep 7.8.4 | 基线调用一律 `/usr/bin/grep` 绝对路径；工具脚本校验 GNU 身份 | M0-T1（已处置） |
| D2 | Linux 本机 | 无 pcre2 开发头文件（运行时库存在） | **已处置**：动态加载策略落地——dlopen `libpcre2-8.so.0` + 手写 extern 声明（选项位经验识别，无头文件依赖）；加载失败明确报错（`PcreUnavailable`，参照环境恒有库、不可差分对照——登记） | 已处置（M4-T1） |
| D3 | macOS | 全部行为未实测 | 保持 VERIFY，不标 DONE | 各任务 |
| D4 | Linux | ERE 未配对 `{`（如 `a{2`）：GNU 视为字面量（rc 0/1），glibc regcomp 报 `Unmatched \{`（本方 rc2） | 暂登记；M4-T3 评估模式归一化（ERE 中不构成合法区间的 `{` 转义为 `\{`） | M4-T3 |
| D5 | Linux | `.` 匹配 NUL：GNU `-a` 文本模式下 `.` 匹配 NUL 字节；glibc `.` 不匹配 | 暂登记（仅 `-a`/文本模式 + 含 NUL 记录 + `.` 模式交集时可见）；M3-T3 二进制实现时评估 | M3-T3/M4 |
| D6 | Linux | 模式内嵌 NUL：GNU 支持（`-f` 文件按字节切分）；glibc regcomp 无法表达 | `-F` 路径原生支持 NUL；BRE/ERE 路径明确报错（不静默截断） | 已处置（报错路径），GNU 对齐待 M4 |
| D7 | Linux | ERE 前导 `*`：GNU 每星警告 `warning: * at start of expression` 后忽略该星；glibc 报 REG_EBADC | **已处置**：`engine::normalize_ere_leading_stars` 剥离前导星 + 逐星警告（差分 M05/M06 验证一致）；`-s` 是否抑制警告未实测，暂不抑制 | 已实现，边界待 M4 复核 |
| D8 | Linux | 长选项缩写：GNU getopt_long 接受无歧义前缀（如 `--line`）；本方仅精确名 | 暂登记；缩写匹配未实现（`--bogus` 类错误行为一致） | M4-T3 |
| D9 | Linux | 正则错误文案：GNU 用自有引擎文案（如 BRE `[` → `Invalid regular expression`、ERE `(` → `Unmatched ( or \(`）；本方用 glibc regerror 文案（`Unmatched [ or [^` 等），多数不同 | 差分套件暂不覆盖非法正则文案；M4-T5 建立错误码→GNU 文案映射表 | M4-T5 |
| D10 | Linux | 帮助/版本文本：按提示词要求本项目标明自身身份、不冒充 GNU 全文；`--color=bogus` 怪癖（打印帮助+rc0）已结构复现但文本不同 | 登记为有意差异；M5-T2 文档阶段复核结构一致性 | M5-T2 |
| D11 | Linux | 写错误/管道关闭：GNU 默认 SIGPIPE 处置（实测 `grep \| head` → 141）；Rust 运行时忽略 SIGPIPE | **已处置**：main.rs 恢复 SIGPIPE 默认处置（shell 两侧实测 PIPESTATUS=141）；stdout 写失败 → 一次性 `{prog}: write error: {strerror}` + rc2（`-s` 不抑制、`-q` 无输出仍 rc0，均实测）；stderr 写失败被忽略（rc 不变，实测）；差分 closed_pipe_sigpipe_matches / write_error_devfull_matches / stderr_write_error_does_not_change_rc | 已处置（M2-T11） |
| D12 | Linux | 二进制检测未实现：GNU 默认对含 NUL 输入报 `(standard input): binary file matches`（stderr）且行为受 `--binary-files` 控制；本方当前把 NUL 按普通字节处理 | **已处置**：实测模型落地（R1 窗口 98304 + R2 行级粘滞 + 段级计数 + `-I` 分模式覆盖 + 消息流），详见「二进制检测实测语义基线」；边界登记：`-w/-x` 段级、管道窗口时序（GNU 同）、GNU 版本差异 | 已处置（M3-T3） |
| D13 | Linux | 非 UTF-8 文件名的诊断输出：GNU 输出原始字节；本方曾 lossy 转换 | **已处置**：file_diag/bin_diag 改原始字节 write_all（名字/标签全链路字节精确；数据/前缀路径早已字节精确）；差分 non_utf8_diagnostic_names（N01–N08）验证。**同批发现修复**：长选项空格形式值参数被误作位置参数（parse_long 索引推进；N04 暴露）。边界登记：非 UTF-8 argv[0] 前缀仍 lossy（极罕见，未修） | 已处置（M3-T5） |
| D14 | Linux | `2>&1` 合并捕获时 stdout/stderr 顺序：GNU 保持处理顺序（stderr 无缓冲、诊断前刷新 stdout）；本方 BufWriter 延迟刷新（合并序=全部 stdout 后全部 stderr） | **已处置**：每条诊断写前刷新 stdout、写后立即刷新 stderr（diag/file_diag/bin_diag 统一）；差分 traversal_merged_stream_order 合并字节一致 | 已处置（M3-T1/T2 同批） |
| D15 | Linux | UTF-8 locale 下含非法编码字节的记录：GNU 按输出模式分路径——单 token 模式（`a`/`.`/`[ab]`/`\w`）经快速路径命中（行模式抑制+消息+rc0、`-c` 计数、`-l/-L/-q` 原始选中）；`-o` 对全部模式经分段/惰性跳过产出区间（`a\|b` 于 `a\xffb` → `a`+`b` 两区间、偏移跳过非法字节）；`-c`/行模式对多 token 模式（`a\|b`/`(a)`/`a?` 等）不命中（rc1）。PCRE2-UTF 本身对非法主语恒错误（rc=-23 非法字节 / -8 截断序列——真值矩阵实测）。本方当前对非法主语一律无匹配（负 rc → None），与 GNU 的 `-c`/行模式多 token 行为一致、与单 token 快速路径及 `-o` 分段行为不一致 | 登记（探测数据完整存档：模式形状矩阵 × 主语矩阵 + PCRE2 真值矩阵，见会话记录与「-P PCRE2 实测语义基线」15/16）；完整对齐需建模 GNU 内部分路径，归 M4-T2（locale 全组）处置；C locale 不受影响（无编码检查，两侧一致） | M4-T2 |

## 行为矩阵

状态：DONE=目标平台已实测通过（差分/夹具证据）；L-DONE=Linux 已实测；VERIFY=缺证据待测；TODO=未实现。测试 ID：Txx=夹具（tests/data/fixtures.json）；W/C/P/M/I/E/X/Cnt=差分用例组（tests/differential.rs，逐字节对照 GNU 3.11）。

| 行为组 | 条目 | 预期（Linux 基线） | 测试 ID | Linux 状态 | macOS 状态 |
| --- | --- | --- | --- | --- | --- |
| 参数 | 位置模式、`-e`、多模式或关系 | GNU 一致 | T04,T05,M10 | L-DONE | VERIFY |
| 参数 | `-f FILE`/`-f -`、空文件=零模式、只含换行=一空模式、无尾换行末段也是模式 | GNU 一致 | M10,I13,runner 单测 | L-DONE | VERIFY |
| 参数 | `--` 终结、短选项连写（`-Fin`、`-nA2`、`-ePAT`、`-m1`）、`-NUM` 简写（atoi 式+簇尾） | GNU 一致 | T06,C13,C14 | L-DONE | VERIFY |
| 参数 | 排列（选项可插在位置参数间）、POSIXLY_CORRECT 存在即停 | GNU 一致 | args 单测 | L-DONE | VERIFY |
| 参数 | 冲突匹配器 {-E,-F,-G,-P} 两两 → `conflicting matchers specified` rc2 | GNU 一致 | E06 | L-DONE | VERIFY |
| 参数 | `-h/-H`、`-l/-L`、`--label`、`--group-separator` 后者覆盖前者 | GNU 一致 | P03,P04,P05,P06,C02 | L-DONE | VERIFY |
| 参数 | `-m` 数值（负/溢出→无限；杂符→`invalid max count`；0→短路 rc1 无 I/O） | GNU 一致（含怪癖） | E07,E08,E12,I12 | L-DONE | VERIFY |
| 参数 | `-A/-B/-C` 数值（负/杂符/空→`{原参}: invalid context length argument`；-A/-B 优先于 -C 与顺序无关） | GNU 一致 | C15,E13 | L-DONE | VERIFY |
| 参数 | `-d` 非法值 rc1（GNU 自身不一致怪癖）、`-D` 非法值 rc2 | GNU 一致（复现） | E10,args 单测 | L-DONE | VERIFY |
| 参数 | `--color=bogus` → 帮助+rc0（结构复现，文本 D10） | GNU 怪癖 | args 单测 | L-DONE(结构) | VERIFY |
| 参数 | 缺参/未知选项文案（短：`invalid option -- 'X'`；长：`unrecognized option`/`requires an argument`；+Usage 行用 basename） | GNU 一致 | E01,E02,E04,E05 | L-DONE | VERIFY |
| 匹配 | 默认 BRE、`-G`、反向引用 `\1- \9`、区间 | glibc POSIX 一致 | T09,M13 | L-DONE | VERIFY（Apple 反向引用支持待测） |
| 匹配 | `-E` ERE、最左最长（`a\|ab` 于 `ab` → `ab`） | POSIX 一致 | T10,M12 | L-DONE | VERIFY |
| 匹配 | `-F` 固定串、同起始最长优先 | GNU 一致 | T03,M09 | L-DONE | VERIFY |
| 匹配 | `-v`、`-x`（覆盖语义=最左匹配覆盖整行，交替模式实测一致）、空模式 | GNU 一致 | T04,T05,M01,M03,M11 | L-DONE | VERIFY |
| 匹配 | `-w`：最左「边界有效」搜索（非事后检查）；零宽恒不中；词字符=C locale alnum+`_` | GNU 一致 | W01–W06 | L-DONE | VERIFY（UTF-8 词构成 M4-T2） |
| 匹配 | `-i`：正则路径 REG_ICASE（glibc UTF-8 折叠已探测一致）；固定串路径 ASCII 折叠（非 Unicode 折叠 D-待 M4-T2） | 部分一致 | M08,runner 单测 | L-DONE(ASCII)/VERIFY(UTF-8 -F) | VERIFY |
| 输入 | stdin、显式 `-`、重复 `-`（第二次 EOF）、单/多文件、空文件、末行无换行（补 `\n`）、CRLF（CR 属记录） | GNU 一致 | T16,I01–I05 | L-DONE | VERIFY |
| 输入 | `-z` NUL 分隔；输出终止符=记录分隔符（未尾记录也补）；`-z -n` 行号=记录号 | GNU 一致 | T14,I10,I11 | L-DONE | VERIFY |
| 输入 | 非法 UTF-8/非 UTF-8 路径：参数与数据按字节（OsStr 全链路）；诊断名原始字节（D13 已处置；argv[0] 前缀 lossy 登记） | GNU 一致 | I14,差分 N 组 | L-DONE | VERIFY |
| 输出 | `-n` 行号、`-b` 偏移（0 基、每输入重置、`-o` 时=记录起始+区间起点）、前缀顺序 name:line:offset | GNU 一致 | T12,P01,P15,P16 | L-DONE | VERIFY |
| 输出 | 分隔符按行类型：匹配行 `:`、上下文行 `-`；`-Z` 仅替换文件名分隔符为 NUL；`-T` 前缀后加 `\t` | GNU 一致 | P08–P10,C20,format 单测 | L-DONE | VERIFY |
| 输出 | `-o`：非重叠、零宽不打印但算命中、`-x -o` 发覆盖区间、多模式同起始最长 | GNU 一致 | T10,T11,M02,M09,M14,W03 | L-DONE | VERIFY |
| 输出 | `-c` 计数（含零计数、`-v`、多文件前缀、`-Z`）；`-l`/`-L`（首中即停/零中发名）；优先级 q>l/L>c>行 | GNU 一致 | T07,P05–P09,I16 | L-DONE | VERIFY（`-lc` 平台差异 macOS 待测） |
| 输出 | `-q`：首中即退 0（先前错误仍发）；无中时错误仍 2 | GNU 一致 | T08,T18,I06,I07 | L-DONE | VERIFY |
| 输出 | `-s`：抑制文件类诊断（缺失/目录/读错），**不**抑制模式/解析错误 | GNU 一致 | T17,I09,E 组 | L-DONE | VERIFY |
| 输出 | `--label`（含空值）、stdin 名 `(standard input)`、≥2 输入才显前缀 | GNU 一致 | P11–P13,T18 | L-DONE | VERIFY |
| 上下文 | `-A/-B/-C`、`-NUM`、组分隔 `--`/自定义/无、重叠与相邻组合并、间隙判定 `s > last+1`、文件边界分隔 | GNU 一致 | T13,C01–C04,C17,C18,C19,context 单测 | L-DONE | VERIFY |
| 上下文 | `-v` 围绕未选中行；`-o` 抑制上下文行发但分隔仍发；`-m` 计数单位=记录、达限后窗口发完即停、窗口内选中行作上下文（'-' 分隔）、窗口不延长 | GNU 一致 | C05–C12,context 单测 | L-DONE | VERIFY |
| 退出码 | 选中 0/未中 1/错误 2；错误优先于命中；`-q` 命中即 0 | GNU 一致 | T02,T08,T17,I06–I08 | L-DONE | VERIFY |
| 遍历 | `-r -R -d -D --include --exclude --exclude-from --exclude-dir`、链接/环/断链/权限 | **已对齐**：流式展开 + `-d/-r/-R` 后者优先 + basename 过滤 + 环检测（详见「目录遍历实测语义基线」；D14 同批处置） | 差分 traversal_* 组 + traverse 单测 | L-DONE | VERIFY |
| 二进制 | `-a -I -U --binary-files=`、检测启发式、消息流 | **已对齐**（D12 已处置）：窗口 98304 + 行级粘滞 + 段级计数 + `-I` 分模式覆盖；`-U` 遗留无效果保持 | 差分 B/W/R/S 组 + cli | L-DONE | VERIFY |
| `-z`/`-Z`/`-U` 平台差异 | GNU `-Z`=--null；Apple `-Z`=gzip 输入；GNU `-U`=遗留 | 平台分别断言 | — | Linux 侧 DONE（`-Z`/`-U` 实测） | VERIFY（Apple `-Z` 语义待测） |
| `-P` PCRE | 参照支持（PCRE2 10.46） | **已对齐**（D2 已处置：dlopen 策略）：左端优先、单模式计数检查、`-x` 锚定覆盖、UTF 模式随 locale、错误文案=pcre2 原文；非法编码记录差异 D15 登记 | 差分 pcre_* 组（P01–P21 + U 组）+ engine/pcre 单测 | L-DONE（D15 边界） | VERIFY（Apple 是否支持待测） |
| locale | LC_ALL=C 字节语义；UTF-8 locale 基础（REG_ICASE 折叠、setlocale 接线） | 部分 | runner 单测（C） | L-DONE(C)/VERIFY(UTF-8 全组) | VERIFY |
| 环境 | GREP_OPTIONS 被 GNU 3.11 忽略（实测）；TERM=dumb 无色；POSIXLY_CORRECT 生效 | GNU 一致 | 差分环境隔离 | L-DONE | VERIFY |
| 信号/管道 | SIGPIPE 默认处置（141）；stdout 写失败 → 一次性写错误诊断 + rc2（`-s` 不抑制）；stderr 失败忽略 | **已对齐**（D11 已处置）：main.rs 恢复默认处置 + runner 写错误诊断/末尾刷新语义 | 差分（关闭管道、/dev/full ×2） | L-DONE | VERIFY |
| 帮助/版本 | 如实报告已实现功能+本项目身份（有意不冒充 GNU 全文，D10） | 有意差异 | lib 单测 | DONE(有意) | VERIFY |

## 实测语义基线（GNU grep 3.11，2026-12-22 探测）

以下规则全部经参照程序实测（探测脚本输出存档于会话记录，行为固化于差分用例），实现以此为准：

1. **模式来源**：有 `-e`/`-f` 时所有位置参数都是文件；否则第一个位置参数是模式（`-` 也可以是模式）。
2. **`-f` 切分**：按 `\n` 切分；尾随换行不产生额外空模式；无尾换行的最后一段也是模式；空文件=零模式（rc1 非 usage 错）。
3. **`-m`**：按输入（文件）计而非全局；`-m0` 解析后短路（rc1、无 I/O、无诊断、先于模式编译）；负数/溢出→无限；尾部杂符→`invalid max count`。
4. **上下文**：分隔规则=首组（新输入）且此前发过上下文行→分隔；否则 `line-before > last_emitted+1` →分隔。达 `-m` 限后窗口内记录一律作上下文（'-' 分隔符），窗口耗尽停读，窗口不因选中行延长。
5. **`-q`**：首个选中行立即 exit 0；此前错误诊断已发不收回；无选中时错误→2。
6. **`-l`**：首个选中行发名并停读该输入；**`-L`**：读完，零选中才发名。
7. **`-b -o`**：报匹配的绝对偏移（记录起始+区间起点）；`-b` 单独时报记录起始；偏移每输入重置。
8. **前缀**：操作数 >1 或（递归 && 存在目录操作数）时显示（H65b/H67/H79/H86 实测，遍历细化见「目录遍历实测语义基线」9）；`-H` 强制、`-h` 覆盖；`-Z` 把文件名分隔符换 NUL；`-T` 在任何前缀组件存在时于最后分隔符后加 `\t`；`-l/-L/-c` 行恒以 `\n` 结束（`-Z` 时名单后为 NUL）。
9. **诊断**：前缀=完整 argv[0]；Usage 行=basename(argv[0])；`-s` 只抑制文件类错误；二进制消息（GNU）走 stderr 带 prog 前缀（M3 实现时对照）。
10. **GNU 自身不一致怪癖（如实复现）**：`-d` 非法值 rc1 而 `-D` 非法值 rc2；`--color=bogus` 打印帮助 rc0；`-U` 遗留选项在 Unix 无效果。
11. **`-w`**：最左「边界有效」搜索（`afoo foo` 命中第二个 foo）；零宽恒不中；词字符=C locale `[alnum_]`。
12. **`-x`**：等价于「最左最长匹配覆盖整行」（多模式 best 同判）；`-x -o` 发覆盖区间。
13. **`-o` 零宽**：不打印但记录算命中（rc0）；迭代前进规则：零宽→start+1，非零宽→end。
14. **退出码聚合**：错误→2（`-q` 命中早退除外）；否则选中→0；否则 1。
15. **模式 LF 拆分**：位置模式与 `-e` 模式按 `\n` 字节拆分为多模式，尾随 `\n`
    产生空模式（与 `-f` 文件语义不对称）；对 BRE/ERE/`-F` 与行/计数/`-o`
    模式均生效（t1/t5/F6*/S01–S09 实测）。
16. **长选项空格形式**：`--opt VALUE` 的值取下一 argv——被消费、不再作为
    位置参数处理；以 '-' 开头的值也按原样消费（GNU 实测 `--label -n` →
    label="-n"、`--label --zzz` → label="--zzz" 无 unrecognized 报错）。
    可选值选项（`--color`）仅 `=` 形式附带值。`--label` 不触发「位置参数
    全为文件」（N04 实测：`--label L MATCH` 中 MATCH 仍是模式）。
17. **诊断名字节精确**：GNU 诊断输出文件名/标签原始字节（含非法 UTF-8）；
    数据/前缀路径同样字节精确（N01–N08 实测对照）。非 UTF-8 argv[0]
    前缀登记 lossy（极罕见）。

## 二进制检测实测语义基线（GNU grep 3.11，2026-12-22 探测批次 P/Z/X/B/W/R/S 约 90 点）

M3-T3 实现依据（探测脚本输出存档于会话记录）：

1. **R1 窗口**：输入首次单读（≤ 98304 字节）内含 NUL → 全文件二进制
   （追溯性：NUL 之前的行也被抑制，X20/P24 实测）。窗口边界实测恰为
   98304：NUL@98303 → 二进制（B2-98303），NUL@98304 → 非追溯（B-98304/
   X19）。单读语义如实复现 GNU 短读行为：文件通常读满窗口；**管道窗口为
   「读取时刻已可用」字节**（时序相关；GNU 同样——Z92 实测：stdin
   NUL@98300..98303 非追溯而文件追溯）。差分窗口边界用例一律用文件。
2. **R2 行级粘滞**：窗口干净后，任一含 NUL 的行 → 标志自该行起生效
   （含该行自身，X14/Z24/Z48）；标志后的选中行被抑制；跨块粘滞
   （Z50：NUL@98304 于块 1，块 2 的命中行同样被抑制）。
3. **消息**：`{prog}: {name}: binary file matches` → stderr，每文件一次；
   `-s` 不抑制（P39/F-s）；name = 输入名（stdin 用 `--label` 或
   "(standard input)"；文件用真实路径——`--label` 不影响文件消息，
   P43/F-label/S-label 实测）。仅缺省 binary + 行模式（含上下文）发消息；
   `-q/-l/-L/-c/-I` 从不发消息（P27/P28/P30/C-L-bin2/Z27b 实测）。
4. **消息条件**：窗口/标志后首个「事件行」（matched || sel——`-v` 下任何
   行皆事件行，Z86/Z24/Z70 实测；X11：标志行无命中且其后无命中 → 无
   消息）。消息 ⇒ rc0（选中状态，P31/C-v-bin0 实测）。
5. **行模式抑制**：R1 全抑制（含上下文行与被抑制组的分隔符，P32/Z28/
   Z31）；R2 标志前的行正常发出（X10/Z30/Z86），标志后的上下文行同样
   抑制（Z31 ctxB）；被抑制下多组分隔符边界登记未验证。
6. **`-c` 计数**：缺省 binary 按**行内 NUL 拆分的「段」**计数（段级正则
   语义：`^` 锚定段首，F1-^A 实测；空段参与计数，Z72）；`-v` 计非命中
   段（Z29/Z49）；`-m` 按计数段限（Z21–Z23/Z39/Z85），**达限仍须发计数
   尾**（B13：`-m2 -c` → "2"）；`-a` 按行计（Z12/Z18）；`-z` 记录恒不含
   NUL → 段 ≡ 记录。缺省计数不受抑制/标志影响（Z11/Z27c/Z50b/Z49）。
   rc 状态用行级原始选中（段/行级不一致仅 `-f` 含 NUL 模式——登记）。
7. **`-q/-l/-L`**：缺省模式按原始选中（含被抑制行）：`-q` 命中早退 rc0
   （P30/X17-q）；`-l` 列出（P28/X17-l/Z66）；`-L` 读到尾，「原始命中」
   决定列出（Z67/Z42/Z57；rc=命中-found 语义：C2-L-text/X6/Z42 实测）。
8. **`-I`（without-match）**：R1（窗口二进制）→ 跳过整个文件、零贡献
   （`-c` 发 "0"、`-L` 列出、`-l` 静默、行模式静默、`-q` rc1——
   Z84/Z15/Z64/Z68/E-I-L-bin-match 实测）。R2（标志 mid-file）：标志前
   行正常（行模式发出 Z32b；`-l`/`-q` 标志前命中即早退 rc0，Z52/Z56；
   `-L` 按原始命中判定，Z53）；标志起一切抑制（命中不计/不列/不早退——
   Z53c/Z63/Z65/Z27 实测）；EOF 覆盖：`-c` 计数清零（Z32/Z51）、行模式
   选中贡献丢弃（Z32b：标志前已发出但 rc1）。
9. **`-a`/`--binary-files=text`**：禁用检测；NUL 按普通字节、原样输出
   （P35/Z12b）；`-c` 按行计（Z12）。
10. **`-z`**：禁用检测（记录以 NUL 分隔、恒不含 NUL；P45/Z71b/Z71c
    实测：无消息、记录正常处理）。
11. **多输入**：检测与消息按输入独立（X9：y1 二进制消息 + y2 文本发出；
    D2/B22：两条消息按文件顺序；G-mix-err/B21：与缺文件诊断共存 rc2）。
12. **边界登记（未验证/假定）**：`-w`/`-x` 段级行为；`-m` 于行模式对被
    抑制行计数（Z41 假定原始计）；`-v`+上下文+二进制组合；被抑制下多组
    分隔符；其他 GNU 版本窗口假定同值；macOS（Apple grep）基线全部待测。
## 目录遍历实测语义基线（GNU grep 3.11，2026-12-22 探测批次 H/T/G/F 约 96 点）

M3-T1/T2 实现依据（探测脚本输出存档于会话记录，行为固化于差分
traversal_* 组与 src/traverse.rs 单测）：

1. **操作数展开顺序**：argv 顺序；stat 跟随符号链接（T03/T05/T06/H09/H10/
   H11 实测）。失败 → `{操作数}: {strerror}` 诊断 + rc2；目录 → `-d/-r/-R`
   动作；非目录 → 过滤器 + `-D` 动作。
2. **目录操作数动作 = 后者优先**：`-d`/`-r`/`-R` 纯赋值序（H23/H91–H94
   实测：`-d read -r` → 遍历；`--recursive --directories=read` → "Is a
   directory" 诊断）。
3. **`-r -R` 同用**：`-R`（跟随）优先，与顺序无关（H70/H70b 实测：跟随
   标志粘滞，`-r` 不降级 `-R`）。
4. **流式展开**：目录下降与文件处理交错——`-q` 可在到达不可读目录之前
   终止且无诊断发出（H69 实测）；`-q`/`-l` 早退丢弃剩余队列。
5. **`-r`（lstat 语义）**：符号链接/fifo/socket/设备条目静默跳过
   （H01/H03–H05 实测）；**`-R`（stat 跟随）**：断链/ELOOP → 诊断 + rc2
   （T02/H25 实测）；目录环 → (dev,ino) 祖先栈检测 →
   `{path}: warning: recursive directory loop`（不影响 rc——H12；`-s` 可
   抑制——H24）；非常规条目 → `-D` 动作（read → 交输入处理：fifo 阻塞
   H26、socket ENXIO 诊断 H13b、设备挂起 F04——如实复现；skip → 静默
   H13）。
6. **过滤器按 basename 匹配**（fnmatch、大小写敏感 G09、`*` 不跨路径
   G02/G16）：include/exclude/exclude-from 只作用于文件（目录下降不被
   阻挡——H21/H41/G01；对显式文件操作数同样生效——G06/G07/H60/H61）；
   exclude-dir 只作用于目录（含目录操作数——H16/G08，缺省 Read 无 `-r`
   时亦静默跳过而非 "Is a directory" 诊断）。exclude/exclude-from 优先于
   include（G04）。exclude-from：每行一个 glob、注释/空行是普通 glob
   （G12）、缺失文件 → 诊断 + rc2 中止不处理操作数（G18）、无尾随换行
   可行（G32）；行切分语义与 `-f` 一致（登记，未单独实测）。
7. **`-D` 只作用于非常规操作数**（fifo/socket/设备）：缺省 read（打开：
   fifo 阻塞 H26/设备挂起 F04/socket ENXIO 诊断 H13b），skip → 静默
   （H38/F05/F06）；对常规文件（H58）与目录（H59/H62）无效。`-D` 非法值
   → `unknown devices method` rc2（H14/H57）；`-d` 非法值 → 富消息 rc1
   （T10b，GNU 自身不一致怪癖）。
8. **无操作数**：递归 → 遍历 cwd（F12 实测：相对名、计数为目录操作数
   显前缀）；非递归 → stdin；`-r -d read` 无操作数 → 后者优先 Read →
   stdin（实测）。
9. **前缀规则**（基线 8 细化）：show_name = 操作数 >1 ||（递归 && 存在
   目录操作数）；「存在目录操作数」按 stat 预判（H65b/H67/H79/H86/H88
   实测）；递归无操作数（隐式 cwd）计为目录操作数（F12）。
10. **顺序与路径形态**：readdir 顺序保留（不排序）；"."/".." 跳过；深度
    无限制（F09 实测 120 层）；隐藏条目包含。路径连接：单分隔符、操作数
    尾随斜杠不重复（H27："root/" → "root/f1.txt"）；"./root" 前缀保留
    （H28）。重复操作数处理两次（F11b 实测）。空树 `-r` → rc1 静默
    （H77）。
11. **边界登记（未验证/假定）**：树内字符设备条目需 root mknod 无法构建
    （显式 `/dev/null`、`/dev/zero` 操作数已实测 F03/F04：read 打开、
    skip 静默）；readdir 竞态条目消失静默跳过（非 GNU 实测点）；多个
    --exclude-from 失败的诊断时序未单独实测（本方首个失败即中止）；
    `-f -`（stdin 模式源）与遍历 stdin 操作数混用的消费顺序（登记）；
    macOS（Apple grep）基线全部待测。
12. **输出流顺序保持（D14 处置）**：GNU stderr 无缓冲且诊断前刷新
    stdout——合并捕获（`2>&1`）保持处理顺序（实测：断链诊断/环警告/
    权限诊断与匹配行交错序两侧一致）；本方 diag/file_diag/bin_diag 统一
    「写前刷新 stdout、写后刷新 stderr」，差分 traversal_merged_stream_
    order 以 O_APPEND 同文件合并捕获逐字节验证。

## -P PCRE2 实测语义基线（GNU grep 3.11 / PCRE2 10.46，2026-12-22 探测批次 probe2–probe7 + shell 矩阵）

M4-T1 实现依据（src/engine/pcre.rs；探测脚本输出存档于会话记录）：

1. **依赖策略（D2 处置）**：dlopen `libpcre2-8.so.0`（RTLD_NOW）+ 手写 extern
   声明（无头文件环境）；dlopen/dlsym 失败 → 明确报错 rc2（`PcreUnavailable`
   文案本方自定——参照环境恒有库，该分支不可差分对照，登记）。
2. **左端优先**（PCRE 原生）：`-Po 'a|ab'` 于 `ab` → `a`（对照 `-Eo` → `ab`
   最左最长，P06/P06e 实测）。
3. **单模式限制**：模式数 >1（含内联 LF 拆分、`-f` 多行展开）→
   `{prog}: the -P option only supports a single pattern` rc2；计数检查先于
   编译（非法正则 + 多模式 → 计数错胜）；`-f` 文件读取错误先于计数检查；
   零模式（空 `-f` 文件）→ rc1（与无模式一致）。
4. **编译选项**：CASELESS（`-i`）| UTF（生效 locale 的 codeset 为 UTF-8 时；
   `nl_langinfo(14)` 实测：C/POSIX → `ANSI_X3.4-1968`，C.utf8/en_US.utf8 →
   `UTF-8`）。UCP/MULTILINE 恒不置位（实测：UTF-8 locale 下 `\w+` 不匹配
   é、`-z` 记录内 `^` 不匹配换行后）。locale 解析序：LC_ALL > LC_CTYPE >
   LANG > C（LC_ALL=C 压制 LANG/LC_CTYPE 的 UTF-8——实测）。
5. **选项位经验识别**（无头文件，逐位电池验证）：编译期 CASELESS=0x08、
   UTF=0x80000、MULTILINE=0x400、DOTALL=0x20、UCP=0x20000、UNGREEDY=0x40000
   （后四者 GNU -P 不使用）；匹配期 ANCHORED=0x80000000、ENDANCHORED=
   0x20000000。
6. **`-x` 覆盖语义**：匹配期 ANCHORED|ENDANCHORED——最左优先回溯至覆盖
   （`a|ab` 于 `ab` → `ab`；`-xPo` 发覆盖区间；`a` 于 `ab` → rc1）。
7. **错误文案**：编译失败 → `{prog}: {pcre2 原文}` rc2
   （pcre2_get_error_message——同库同文，字节一致：`missing closing
   parenthesis` / `missing terminating ] for character class` /
   `numbers out of order in {} quantifier` 等实测）。
8. **`$`/`\Z`/`\z` 尾随换行规则**：PCRE2 原生（`$` 匹配尾随 `\n` 前、`\Z`
   同、`\z` 绝对尾）——记录字节模型与 POSIX 路径一致，无需主语裁剪。
9. **`-o` 零宽/前进规则**：零宽不打印但算命中（rc0）；`|a` → 空匹配 rc0
   无输出；`a*` 于 `ab` → `a`；多区间非重叠（`a` 于 `aba` → `a`+`a`）。
10. **`-w`**：引擎层边界检查（engine 无关）：`-wP foo` 于 `afoo foo` 命中、
    `_foo_` 不中（与 POSIX 路径同模型）。
11. **`-b` 偏移**：记录起始 + 区间起点（`-boP`/`-boE` 一致实测）。
12. **`-i`**：ASCII 折叠（CASELESS 无 UCP）；UTF-8 locale 下 é 不折叠 É
    （rc1 实测）——Unicode 折叠归 M4-T2。
13. **交互**：`-v`/`-x -v`/`-q`/`-c`/`-l`/`-L` 与 NUL 二进制消息（`--label`
    原始字节）行为与既有模型一致（P10/P11/P18/P07e 实测）；`-P` 与 `-E/-F`
    冲突在解析层报错（E 组同型）。
14. **NUL 内嵌模式**：PCRE2 长度传递可编译（GNU `-f` 字节语义一致；
    runner 单测覆盖）。
15. **非法编码记录（D15 登记，本方未对齐）**：UTF-8 locale 下含非法字节的
    记录——PCRE2-UTF 真值矩阵：恒错误（rc=-23 非法字节 / -8 截断序列，
    与模式无关）。GNU 实测分路径：`-o` 对全部模式产出区间（分段/惰性跳过
    语义：`a.b` 于 `a\xffb` 不中、`a|b` 中 `a`+`b`、偏移跳过非法字节）；
    `-c`/行模式/`-l/-L/-q` 仅单 token 模式（`a`/`.`/`[ab]`/`\w`）命中
    （行模式抑制+消息+rc0），多 token 模式（`a|b`/`(a)`/`a?`/`a|`/`x|a`/
    `|a`）不中（rc1）；`-I` 下单 token 仍选中（rc0）且抑制输出、无消息；
    `-s` 不抑制消息；`-z` 下编码检查仍生效（消息+rc0）；`-a` 禁用（原样
    输出）；消息名=输入名（文件真实路径）；每输入一次、事件行（matched||
    sel）触发。本方当前：负 rc → 无匹配（与 GNU `-c`/行模式多 token 一致，
    与单 token 快速路径及 `-o` 分段不一致）；C locale 不受影响（无编码
    检查，两侧全一致）。
16. **登记边界**：GNU 内部分路径机制未逆向（快速路径谓词/分段实现）；
    `-m`+非法记录组合未探测；其他 UTF-8 变体 codeset 假定同 "UTF-8"；
    非 UTF 多字节 locale（如 Shift-JIS）不可本机探测；macOS（Apple grep）
    `-P` 支持与否待测。
