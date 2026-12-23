# 兼容矩阵

## 参照程序身份

| 平台 | 参照程序 | 版本 | 身份证据 | 状态 |
| --- | --- | --- | --- | --- |
| Linux x86_64 (WSL2) | `/usr/bin/grep`（绝对路径） | GNU grep 3.11 | md5 `73c418ece870d6912c2e3855f22b957b`；`--version` 存档于 PROGRESS；`-P` 报告 PCRE2 10.46 2025-08-27；动态链接 `libpcre2-8.so.0`、`libc.so.6` | 已验证 |
| macOS (Darwin, arm64) | `/usr/bin/grep`（绝对路径；避免 Homebrew `ggrep`） | BSD grep 2.6.0-FreeBSD（"grep (BSD grep, GNU compatible) 2.6.0-FreeBSD"） | md5 `9fe31cd1412ec9905525a3e39e806658`（macOS 26.7.3 / 25G342）；源码基线 apple-oss-distributions/text_cmds（grep.c/grep.h/file.c/queue.c/util.c 已通读）；系统 regex 行为经 C 探针实测（regc/regc2/enh/codeset） | 已验证（2026-12-22 批次 Y 本机实测） |

环境警告（D1 详情）：开发机 shell 中裸命令 `grep --version` 实测输出 **ugrep 7.8.4**（用户 profile 的函数/别名把 `grep` 指向 ugrep）；`which -a grep` 与 `/usr/bin/grep --version` 均指向 **GNU grep 3.11**。两者是不同文件。所有参照调用必须使用绝对路径 `/usr/bin/grep`（差分测试与 `tools/verify_fixtures.py` 已固化该规则，并校验 `--version` 含 "GNU grep"）。

夹具核对环境：`LC_ALL=C`、`TERM=dumb`、管道输入输出、独立临时目录（`absent` 不存在）。18 例已于 2026-12-22 在参照与**本仓库 release 二进制**双复核 18/18 PASS（`python3 tools/verify_fixtures.py [--bin target/release/grep-rs]`）。

## 兼容目标

默认：Linux 对齐 GNU grep 3.11；macOS 对齐 Apple `/usr/bin/grep`（版本待实测）。用户未指定"两端统一 GNU 基准"，故按原生基线分别对齐；共同用例两端都跑，平台特有选项分开断言。

## 差异与未解决项登记

| 编号 | 平台/范围 | 差异 | 处置 | 关联任务 |
| --- | --- | --- | --- | --- |
| D1 | 开发机 | PATH 默认 `grep` 为 ugrep 7.8.4 | 基线调用一律 `/usr/bin/grep` 绝对路径；工具脚本校验 GNU 身份 | M0-T1（已处置） |
| D2 | Linux 本机 | 无 pcre2 开发头文件（运行时库存在） | **已处置**：动态加载策略落地——dlopen 平台候选 soname（Linux `libpcre2-8.so.0`；macOS dylib 名 + 常见安装位置绝对路径——**批次 Z-远程与本地批次 Y 合并**：Homebrew（Apple silicon /opt/homebrew、Intel /usr/local/opt keg-only）与 MacPorts /opt/local 不在 dyld 默认搜索路径 → 绝对路径候选清单 `PCRE_LIB_NAMES`；未找到走 PcreUnavailable）+ 手写 extern 声明（选项位经验识别，无头文件依赖）；加载失败明确报错（`PcreUnavailable`，参照环境恒有库、不可差分对照——登记；**macOS 细化（批次 Z-远程）**：runner 未预装 pcre2、Apple grep 本身无 -P——macOS 上 -P 为超出兼容目标的扩展，单测/runner 测试库缺失时优雅 SKIP——CI macos-15-intel 实测；用户可见文案随平台候选表） | 已处置（M4-T1；批次 Z-远程平台细化 + 本地批次 Y 候选清单合并） |
| D3 | macOS | 全部行为未实测 | **部分处置（2026-12-22 批次 Y）**：本机即 macOS（Apple Silicon），参照程序身份/系统 regex/Apple grep 行为已实测（见「Apple grep 实测语义基线」）；18 夹具 + 23 对齐点 + 错误 rc 对照通过；平台差异按 D17 登记。行为矩阵 macOS 列逐行按证据更新，未实测行保持 VERIFY | M3-T4/T6（批次 Y） |
| D4 | Linux | ERE 未配对 `{`（如 `a{2`）：GNU 视为字面量（rc 0/1），glibc regcomp 报 `Unmatched \{`（本方 rc2） | **已处置**：`engine::normalize_ere` 两阶段管线模型（GNU grep 3.11 lib/dfa.c + lib/regcomp.c + src/dfasearch.c 源码核对 + 探测矩阵）——前导有效区间 → 警告 + `()` 退化；无效/回退形态 → `\{` 字面量化；非前导 stage-1 致命形态原样保留（glibc 同核报错）；差分 B 组（B01–B90）验证。**边界登记**：前导/锚后花括号模式 `-o`/`-b` 区间在 GNU 走 stage-1 文案（丢弃 `{` 后解析余部），与本方选择语义分叉（病理组合）；见 D16 | 已处置（M4-T3） |
| D5 | Linux | `.` 匹配 NUL：GNU `-a` 文本模式下 `.` 匹配 NUL 字节；glibc `.` 不匹配 | 暂登记（仅 `-a`/文本模式 + 含 NUL 记录 + `.` 模式交集时可见）；M3-T3 二进制实现时评估 | M3-T3/M4 |
| D6 | Linux | 模式内嵌 NUL：GNU 支持（`-f` 文件按字节切分）；glibc regcomp 无法表达 | `-F` 路径原生支持 NUL；BRE/ERE 路径明确报错（不静默截断） | 已处置（报错路径），GNU 对齐待 M4 |
| D7 | Linux | ERE 前导 `*`：GNU 每星警告 `warning: * at start of expression` 后忽略该星；glibc 报 REG_EBADC | **已处置**（M4-T3 扩展）：`engine::normalize_ere` 全量接管（取代 `normalize_ere_leading_stars`）——前导操作符链逐星警告 + 剥离；**锚后段族**（`x$*y`、`^*x` 等，ERE 锚恒锚 + stage-1 段首剥离）：链含 `*`/`?` → ε 移除锚字节、全 `+` → 保留锚、`{n≥1}` → 剥括号保留锚、`{0}` 族 → 移除锚、溢出 → 小写 `regular expression too big`（无警告）；`-s`/`-q` 不抑制警告已实测（B26/B27）；差分 B 组验证 | 已处置（M4-T3；病理边缘 D16） |
| D8 | Linux | 长选项缩写：GNU getopt_long 接受无歧义前缀（如 `--line`）；本方仅精确名 | **已处置**：`args::LONG_OPTS` 50 项表（src/grep.c 声明序）+ glibc getopt_long 规则全集——精确优先/前缀按表序收集/等价类（同 val+has_arg：color≡colour、fixed-regexp≡fixed-strings、quiet≡silent）归首项/歧义消息含完整 token（带 `=值`）与候选列表（排除与首匹配等价项）/`requires an argument` 与 `doesn't allow an argument` 用解析后全名/required_argument 消费下一 argv（dash-like 亦消费）/optional_argument 仅 `=` 形式；`-u`/`--unix-byte-offsets` 遗留警告（每次出现一条，`-s`/`-q` 不抑制）；`--binary`/`--fixed-regexp` 别名接线；差分 A 组（A01–A35）验证 | 已处置（M4-T3） |
| D9 | Linux | 正则错误文案：GNU 用自有引擎文案（如 BRE `[` → `Invalid regular expression`、ERE `(` → `Unmatched ( or \(`）；本方用 glibc regerror 文案（`Unmatched [ or [^` 等），多数不同 | **已处置**（M4-T5）：(1) glibc regerror 与 GNU bundled 文案表逐码 0–16 **字节一致**（C 探针 gliberr.c 全表实测 + lib/regcomp.c:128-170 核对）→ 无需映射表；包装前缀（`invalid regular expression: … (POSIX error N)`）移除，改裸 `{prog}: {msg}`（登记的大小写差异实例随之消除：stage-1 ESIZE 大写 = glibc rc15 同文；stage-2 小写早已一致 B13/B77）。(2) 全部错误按模式序发射后 exit(2)（`compile_collected` 收集（模式索引, 错误）对；有错误则 stage-2 警告/too-big 全部不发——实测；`-s`/`-q` 不抑制——实测）。(3) `-f` 来源前缀 `{文件}:{行号}: `（行号 = 文件内 1 基含空行；`-f -` → `-`；pattern_file_name/update_patterns 源码核对 + probe13 实测：去重保留首现**及其 origin**——内联首现时文件侧重复行被去重、后续行保留原行号）。(4) BRE 归一化 `engine::normalize_bre` 消除 GNU 清除 RE_CONTEXT_INVALID_DUP 而 glibc 保留的 BADRPT rc13 分叉：**F1** 段首 `\{` → 字面量 `{`（GNU fallthrough 字面、无警告）、**F2** 连续重复 T2∈{`*`,`\{…\}`} 对 [atom..T1] 外插 `\(`…`\)` 包裹（BRE 组须转义形式）、**F3** 深度 0 `\)` 文案修正（glibc EPAREN → GNU ERPAREN "Unmatched ) or \)"，消息判据 + 类/转义跳过深度扫描）。(5) `-P` 错误无前缀（pcre2 原文，实测）。**边界登记**：`-f` 文件 NUL 模式仍报错（D6 另行处置）；前缀文件名非 UTF-8 走 lossy（同 D13 边界类）；GNU 大区间展开缓慢（D16(3)）。差分 RX 组（RX01–RX61）+ engine/posix 单测验证 | 已处置（M4-T5） |
| D10 | Linux | 帮助/版本文本：按提示词要求本项目标明自身身份、不冒充 GNU 全文；`--color=bogus` 怪癖（打印帮助+rc0）结构复现但文本不同（M2-T12 后：值集/别名全规则接线，帮助路径复用 --help） | 登记为有意差异；帮助文本已按实现现状更新（color/-P/遍历/二进制检测移出「未实现」清单）；**M5-T2 复核完成（2026-12-23）**：结构一致性——usage 行/身份段/选项分组/退出码段镜像 GNU 结构；帮助选项清单 vs args.rs LONG_OPTS 表（57 项）与短选项分派核对——帮助所列选项接受性 battery **49/49 通过**（含 `-u` = `--unix-byte-offsets` 弃用警告双端逐字一致、`--binary-files=binary` 三态双端 rc0、`-d` 动作值 read/recurse/skip 与 `-D` read/skip 经 GNU 源码 grep.c:2529 核对）；man/grep-rs.1 落地（EXAMPLES 与 README 冒烟示例同源；渲染待实测——本机无 man/groff）；帮助文本维持有意差异（身份如实、子集清单） | 已处置（M5-T2 复核；有意差异维持） | M5-T2 |
| D11 | Linux | 写错误/管道关闭：GNU 默认 SIGPIPE 处置（实测 `grep \| head` → 141）；Rust 运行时忽略 SIGPIPE | **已处置**：main.rs 恢复 SIGPIPE 默认处置（shell 两侧实测 PIPESTATUS=141）；stdout 写失败 → 一次性 `{prog}: write error: {strerror}` + rc2（`-s` 不抑制、`-q` 无输出仍 rc0，均实测）；stderr 写失败被忽略（rc 不变，实测）；差分 closed_pipe_sigpipe_matches / write_error_devfull_matches / stderr_write_error_does_not_change_rc | 已处置（M2-T11） |
| D12 | Linux | 二进制检测未实现：GNU 默认对含 NUL 输入报 `(standard input): binary file matches`（stderr）且行为受 `--binary-files` 控制；本方当前把 NUL 按普通字节处理 | **已处置**：实测模型落地（R1 窗口 98304 + R2 行级粘滞 + 段级计数 + `-I` 分模式覆盖 + 消息流），详见「二进制检测实测语义基线」；边界登记：`-w/-x` 段级、管道窗口时序（GNU 同）、GNU 版本差异 | 已处置（M3-T3） |
| D13 | Linux | 非 UTF-8 文件名的诊断输出：GNU 输出原始字节；本方曾 lossy 转换 | **已处置**：file_diag/bin_diag 改原始字节 write_all（名字/标签全链路字节精确；数据/前缀路径早已字节精确）；差分 non_utf8_diagnostic_names（N01–N08）验证。**同批发现修复**：长选项空格形式值参数被误作位置参数（parse_long 索引推进；N04 暴露）。边界登记：非 UTF-8 argv[0] 前缀仍 lossy（极罕见，未修） | 已处置（M3-T5） |
| D14 | Linux | `2>&1` 合并捕获时 stdout/stderr 顺序：GNU 保持处理顺序（stderr 无缓冲、诊断前刷新 stdout）；本方 BufWriter 延迟刷新（合并序=全部 stdout 后全部 stderr） | **已处置**：每条诊断写前刷新 stdout、写后立即刷新 stderr（diag/file_diag/bin_diag 统一）；差分 traversal_merged_stream_order 合并字节一致 | 已处置（M3-T1/T2 同批） |
| D15 | Linux | UTF-8 locale 下含非法编码字节的记录：GNU 按输出模式分路径——单 token 模式（`a`/`.`/`[ab]`/`\w`）经快速路径命中（行模式抑制+消息+rc0、`-c` 计数、`-l/-L/-q` 原始选中）；`-o` 对全部模式经分段/惰性跳过产出区间（`a\|b` 于 `a\xffb` → `a`+`b` 两区间、偏移跳过非法字节）；`-c`/行模式对多 token 模式（`a\|b`/`(a)`/`a?` 等）不命中（rc1）。PCRE2-UTF 本身对非法主语恒错误（rc=-23 非法字节 / -8 截断序列——真值矩阵实测） | **已处置**（M4-T2）：旧登记「多 token 模式不命中」系早期探针夹具字节错误所致误判——复测锁定 glibc 与 GNU 在**全部形状**（单/多 token、`-o`/`-c`/行/`-v`/`-C` 上下文）矩阵一致：命中判定走正常匹配（`a\|b` 于 `a\xffb` 命中），抑制/消息层按输出路径分型——行模式抑制输出+EOF 消息、`-o` 逐区间检查（坏区间整行区间放弃、有效区间照发）、`-c` 计数不受影响、`-l/-q/-I` 无消息、`-a`/C locale 不检查。上下文粘滞语义（坏行截断 trailing、`used` 分隔符规则）同批落地。详见「locale 与 Unicode 实测语义基线」；差分 U70–U88 + context 单测（drive_bad）验证。**边界登记**：`-m`×编码组合的病态路径（limit_reached 分支未建模粘滞）；GNU 内部分路径谓词不可观测（行为级锁定） | 已处置（M4-T2） |
| D16 | Linux | ERE 锚后段族病理边缘：(1) 未探测的链式组合——锚 ε 移除后再随操作符/花括号（`x${0}*y`）、双锚链溢出（`x$$${32768}y`）、操作符链后随花括号（`x$*{2}y`）等，stage-2 dfa.c closure 细节未逐一探测，本方按「链状态延续」规则近似；(2) `-o`/`-b` 区间在锚后段族走 GNU stage-1 文案（剥离操作符/`{` 后解析余部），与本方选择语义分叉（同 D4 前导族登记）——**细化（M4-T4 probeL7 实测）**：`$`/`^` 中段量化（`$*`/`$?`/`^*`/`^?`/`${0}`）选择语义两端一致（ε 移除），但 `-o` 在量化锚不保持于匹配位置时 GNU 发零区间（grepbuf 选择循环 prtext 恒计 n=1/outleft + print_line_middle 跳过零宽区间；机制已核 src/grep.c），本方发区间——分叉锁定为位置相关断言保持语义（非纯句法可建模）；锚保持时（`x$*` 于 "x"）双端正常；(3) GNU 大区间展开缓慢（`a{2,32767}` 树展开超差分 harness 10s 超时——两端行为手动核对一致 rc0 命中，非差异）；(4) **断言量化族（M4-T4 已处置）**：未分组 `\b`/`\B` + `*?+`/`{...}`——GNU 引擎按 locale 分叉（C=自有 DFA 树语义：`{1}`≡裸断言、`*?`≡ε；UTF-8=glibc 回退 RE_SYNTAX_EGREP：`*?+`≡required、有效区间恒死），本方原 rc2 "Invalid preceding regular expression"（glibc REG_EXTENDED 拒 `\b{op}`——ctest 双路径实测根因）；现 normalize_ere 处置：`*?+` 剥操作符、`{0}` ε 移除、其余有效区间死片段 `$0`、溢出小写 too_big、无效形态字面量化（`\b` 前缀翻转 `{}` 命运）、laststart 保持告警——对齐 GNU-UTF8 目标（C-locale 分叉登记；完整矩阵见基线节 15）；(5) **组内 es 段首操作符形状（M4-T4 fuzz 后续已处置）**——组内（depth>0）es 段首（模式首/`(`/`|`/锚/断言/被剥 es 算子后）`*?+` 链紧邻 `)`（`(^?)`/`($*)`/`(x^?)`/`(\b?)`/`(*)`/`(a|*)`/`((|*))`/`(^?)y`/`((*^?)` 等 16 形态）→ GNU stage-1（bundled regex）"Unmatched ( or \(" rc2、**无警告**（stage-1 错误抑制 stage-2）；处置 = normalize_ere es/depth/pending_rparen（剥链后 `)` 不入输出 → 未闭 `(` → 本方 glibc REG_EPAREN 同消息，regerror 表逐字节一致）；形状探针 29/29 一致（非触发：链后非 `)`——`(^?y)`/`(x*?)`/`(*|x)`/`(^{2})` 等）；(6) **多锚链模型（已处置）**——GNU postfix 操作数语义：`*`/`?` 绑定**最近未消费锚**、同锚多算子传递绑定（去重）、交错链各自绑定、仅链尾锚 ε 移除（`x$$*y` 于 "xy" rc1——首锚保留 firing、`x$**y`/`x$+*y`/`x^*^*y` rc0、`x$$$*y` rc1、`^^?y` rc0+警告）；fuzz idx=205 `Ec*[0147]*^^?` 假阳性修复（旧首锚截断模型误删全链 → chain_anchor/pending_dels/flush_anchor_dels）；探针 13/13 一致；(7) **回退触发面分叉（登记 + 生成器过滤）**——多字节 locale 且树含非 digit 命名类（GNU prednames[] 仅 `digit` single_byte_only=true；-i 重映射 upper/lower→alpha）/非 digit 区间（`[a-c]`；digit 区间经 setbit 安全）/反转 `[^…]`/括号内多字节字符（MBCSET）/反向引用 → glibc 回退；回退期 GNU 行模式 = glibc-raw 于合并串 vs 本方 normalize+REG_EXTENDED → 自有-DFA-only 退化形态分叉（en_US.utf8 实测：`A|[a-c]|{0,2}` 于 "d" GNU rc1/本方 rc0；C locale 双端一致）；非触发：枚举 `[abc]`（-i 折叠亦安全）、`[[:digit:]]`；(8) **`-o` 分支首退化区间（登记 + 生成器过滤）**——GNU `-o` 区间恒来自 stage-1 glibc-raw re_search（行选择来自 stage-2）；判别探针实测：`-b` 单独安全（双端一致）、分叉仅 `-o`（`-b -o` 同——区间携带偏移）——分支首退化区间族（`FaA||*{0,2}b`/`b0E?|{0,1}b[XYZ]?`/`f.|{0,2}{2,3}D()`：本方 `()` 退化 vs glibc raw 字面量——fuzz idx=27/195/381） | 断言量化族/多锚链模型/组内 es 段首形状已处置（M4-T4：AQ01–AQ30 + LR01–LR11 + 模糊多种子扫 4×400 全绿 + 单测 8 组）；`$`/`^` -o 零区间、回退触发面、`-o` 分支首退化区间登记（生成器过滤）；`x*{2}` 算子后区间未锁角 | M4-T3 登记 / M4-T4 复核 + fuzz 后续（链模型/es 段首形状已处置；触发面/-o 分支首登记） |
| D18 | 平台 | 空模式编译语义：glibc regcomp 接受 `''`（编译成功且命中所有记录——GNU 对齐基线；`-e ''`/`-f` 空行/位置参数空模式路径）；**BSD/macOS regcomp 拒绝**（REG_EMPTY 14 "empty (sub)expression"——CI macos-15-intel 实测）。**Apple grep 实测（本地批次 Y cmp_apple）：空模式命中所有记录——Apple grep 自身以 matchall 绕过 regcomp 的空模式拒绝**（与 GNU 基线同向；原登记「同错族——macOS 待实测」已由实测解除） | **产品层处置落地（本地批次 Y）**：Apple 平台合成空模式（`synthetic_empty`，cfg target_vendor="apple"）——平台统一 GNU/Apple 对齐；Linux 路径零改动。批次 Z-远程「无产品层处置 + 非 gnu 断言 REG_EMPTY 测试分叉」处置被上述实测取代（测试改平台统一命中断言；本行登记内容保留、编号改 D18 避免与平台分歧汇总 D17 冲突） | 已处置（批次 Y 合成 + 批次 Z-远程登记合并） | M3 macOS 实测（已实证） |

| D17 | macOS | Apple grep（BSD grep 2.6.0-FreeBSD）与 GNU 3.11/本方 GNU 模型的平台分歧：`-w ''` 恒不中、`-L` 不反转 rc、`-m0` 输出命中、二进制消息模型（stdout 无前缀 + 32KB 窗口）、`-r/-R` 均 LINK_SKIP、`-Z`=解压（GNU=NUL 分隔）、GREP_OPTIONS 被支持、`--color` 仅 GREP_COLOR（非法值 rc2）、ERE 前导操作符 regcomp 拒绝、错误文案 BSD 风格、重复上限 255、`.` 匹配 NUL | **批次 AA 追平落地完成（2026-12-23）**：用户确认「需要追平」——AA-1 选项层 / AA-2 引擎层 / AA-3 二进制-编码 / AA-4 输出-语义 / AA-5 解压全部以 `cfg(target_vendor="apple")` 门控落地（Linux 路径零改动、保持 GNU 模型）；逐分歧实测证据与落地细节见「Apple grep 实测语义基线」与 PROGRESS 批次 AA 检查点；余豁免登记：包装名（zgrep）检测、stdout 写失败 `err(2,"stdout")` 文案、模式内嵌 NUL | 批次 AA 已落地（2026-12-23）；CI macOS job 验证平台行为 |

## 行为矩阵

状态：DONE=目标平台已实测通过（差分/夹具证据）；L-DONE=Linux 已实测；VERIFY=缺证据待测；TODO=未实现。测试 ID：Txx=夹具（tests/data/fixtures.json）；W/C/P/M/I/E/X/Cnt=差分用例组（tests/differential.rs，逐字节对照 GNU 3.11）。
macOS 列（2026-12-22 批次 Y 本机实测）：**M-DONE**=Apple grep 对照通过（18 夹具并排 18/18 + 并排对照电池 23 对齐点 + 探针电池，证据详见「Apple grep 实测语义基线」）；**M-分歧**=实测发现 Apple grep 与 GNU 模型行为不同，本方保持 GNU 模型、分歧登记于 D17/基线节；无标注=该平台项未单独实测（差分套件需 GNU 参照，本机无）。

| 行为组 | 条目 | 预期（Linux 基线） | 测试 ID | Linux 状态 | macOS 状态 |
| --- | --- | --- | --- | --- | --- |
| 参数 | 位置模式、`-e`、多模式或关系；字节相同模式去重（首现保留——影响警告计数与 `-P` 单模式计数） | GNU 一致 | T04,T05,M10,B02,B03 | L-DONE | M-DONE |
| 参数 | `-f FILE`/`-f -`、空文件=零模式、只含换行=一空模式、无尾换行末段也是模式；**GNU 解析循环内即读**——缺失/目录/读错 → die `{prog}: {文件}: {strerror}` rc2（-s 不抑制、先于 help——实测 `--help -f nofile` → rc2；本方 args 层预读同型） | GNU 一致 | M10,I13,CO74,CO75,runner/args 单测 | L-DONE | M-DONE（runner 单测 f_file_patterns） |
| 参数 | `--` 终结、短选项连写（`-Fin`、`-nA2`、`-ePAT`、`-m1`）、`-NUM` 简写（atoi 式+簇尾） | GNU 一致 | T06,C13,C14 | L-DONE | M-DONE（T06 + `-5` 简写探针） |
| 参数 | 排列（选项可插在位置参数间）、POSIXLY_CORRECT 存在即停 | GNU 一致 | args 单测 | L-DONE | M-DONE（args 单测） |
| 参数 | 冲突匹配器 {-E,-F,-G,-P} 两两 → `conflicting matchers specified` rc2 | GNU 一致 | E06 | L-DONE | M-DONE（单测） |
| 参数 | `-h/-H`、`-l/-L`、`--label`、`--group-separator` 后者覆盖前者 | GNU 一致 | P03,P04,P05,P06,C02 | L-DONE | M-分歧（`-L` rc 不反转，D17） |
| 参数 | `-m` 数值（负/溢出→无限；杂符→`invalid max count`；0→短路 rc1 无 I/O） | GNU 一致（含怪癖） | E07,E08,E12,I12 | L-DONE | M-分歧（`-m0`/`-m -1` 输出命中，D17） |
| 参数 | `-A/-B/-C` 数值（负/杂符/空→`{原参}: invalid context length argument`；-A/-B 优先于 -C 与顺序无关） | GNU 一致 | C15,E13 | L-DONE | VERIFY |
| 参数 | `-d/--directories` GNU argmatch 语义（精确优先/唯一前缀采用/多前缀 ambiguous/零个 invalid/大小写敏感/空值 ambiguous；rc1+Usage；消息引用随 locale：C → `'`、UTF-8 → `‘ ’`，右 quote `\'` 转义、控制字节三位八进制、`\t` 等命定转义）、`-D` 非法值 rc2（仅精确匹配） | GNU 一致（argmatch.c/quotearg.c 源码核对 + 实测） | E10,DA01–DA15,args 单测 | L-DONE | VERIFY |
| 参数 | `--color[=WHEN]` 值集（大小写不敏感）：always/yes/force、never/no/none、auto/tty/if-tty、无值=auto；非法值 → 帮助+rc0（怪癖；文本 D10 有意差异）；`--colour` 等价 | GNU 一致（probeC1 C31–C39） | CO37–CO44,PTY 组,args 单测 | L-DONE | M-分歧（仅 GREP_COLOR + 非法值 rc2，D17） |
| 参数 | 缺参/未知选项文案（短：`invalid option -- 'X'`；长：`unrecognized option`；+Usage 行用 basename）；长选项缩写全规则（精确优先/前缀按表序/等价类归首/歧义消息含完整 token（带 `=值`）+候选列表排除等价项/`requires an argument`·`doesn't allow an argument` 用解析后全名/required 消费下一 argv（dash-like 亦消费）/optional 仅 `=`）；`-u`/`--unix-byte-offsets` 遗留警告（每次出现一条，`-s`/`-q` 不抑制） | GNU 一致（glibc getopt_long 规则 C 程序实测 + src/grep.c 表核对） | E01,E02,E04,E05,A01–A35,args 单测 | L-DONE | M-分歧（文案 BSD 风格，rc 一致，D17） |
| 匹配 | 默认 BRE、`-G`、反向引用 `\1- \9`、区间；GNU 分叉归一化（段首 `\{` 字面量化、连续重复 `\(`…`\)` 包裹、深度 0 `)` 文案修正——D9 已处置） | GNU 一致（RE_SYNTAX_GREP 源码核对 + probe11–13；边界 D6/D9 登记） | T09,M13,RX15–RX34,engine 单测 | L-DONE | M-DONE（T09 + REG_ENHANCED 对齐） |
| 诊断 | stage-1 正则错误发射：裸 `{prog}: {msg}`（glibc 与 GNU 文案逐码一致）；全部错误按模式序发射后 exit(2)（stage-2 警告/too-big 全不发）；`-f` 来源 `{文件}:{行号}: ` 前缀（去重保留首现 origin；`-f -` → `-`）；`-s`/`-q` 不抑制；`-P` 无前缀 | GNU 一致（probe10–13 + grep.c/dfasearch.c/regcomp.c 核对） | RX01–RX61,差分 | L-DONE | M-DONE（文案=系统 regerror BSD 透传，与 Apple 一致） |
| 匹配 | `-E` ERE、最左最长（`a\|ab` 于 `ab` → `ab`）；花括号/操作符两阶段管线（前导有效区间警告+退化、无效字面量化、非前导 stage-1 分类、锚后段族 ε/保留锚、溢出小写错误、`{0}` 退化移除前件）；断言量化族（未分组 `\b`/`\B` + 操作符/区间——GNU 引擎 locale 分叉对齐 glibc/多字节语义，基线节 15） | GNU 一致（dfa.c/regcomp.c/dfasearch.c 源码核对 + 探测矩阵；边界 D4/D16） | T10,M12,B01–B90,AQ01–AQ30,LR01–LR11,fuzz（固定种子 ×4 种子 ×400 例）,engine 单测 | L-DONE | M-分歧（ERE 前导操作符：Apple regcomp 拒 rc2 vs GNU 警告退化，D17） |
| 匹配 | `-F` 固定串、同起始最长优先 | GNU 一致 | T03,M09 | L-DONE | M-DONE（T03） |
| 匹配 | `-v`、`-x`（覆盖语义=最左匹配覆盖整行，交替模式实测一致）、空模式 | GNU 一致 | T04,T05,M01,M03,M11 | L-DONE | M-DONE（T04/T05 + 空模式合成对齐） |
| 匹配 | `-w`：最左「边界有效」搜索（非事后检查）；**词构成=locale 感知**（多字节 locale：iswalnum+`_`——é/中/µ/ß/ñ 词、²/½/₀ 非、无效字节非词；单字节 locale 逐字节）；**零宽候选须字符边界对齐**（GNU DFA 字符对齐：`-w ''` 于 "²" rc0、"中" rc1、"a" rc1；零宽不计入 `-o`） | GNU 一致（probeL2/L4/L5 + U50–U61） | W01–W06,U50–U61,engine/uni 单测 | L-DONE | M-分歧（`-w ''` 恒不中，D17；`-w foo` 一致） |
| 匹配 | `-i`：正则路径 REG_ICASE ≡ GNU counterpart 集（uc/lc/lonesome 19 字符表——é~É、ı~i、ſ~s、µ~Μ/μ、ς~σ 折叠；İ/kelvin/ß 不折叠——两侧一致）；固定串路径 **-iF Unicode 折叠已对齐**（GNU chars 模式模式判据：单字节字符全对应集 ASCII → 字节路径；多字节字符无对应集 → 字节路径；否则字符级 fold_set） | GNU 一致（probeL3/L4 + U10–U41） | M08,U10–U41,fixed/uni 单测 | L-DONE | VERIFY（抽查 -i 过；全组未测） |
| 输入 | stdin、显式 `-`、重复 `-`（第二次 EOF）、单/多文件、空文件、末行无换行（补 `\n`）、CRLF（CR 属记录） | GNU 一致 | T16,I01–I05 | L-DONE | M-DONE（T16） |
| 输入 | `-z` NUL 分隔；输出终止符=记录分隔符（未尾记录也补）；`-z -n` 行号=记录号 | GNU 一致 | T14,I10,I11 | L-DONE | M-DONE（T14 + Apple `--null` 记录切分一致） |
| 输入 | 非法 UTF-8/非 UTF-8 路径：参数与数据按字节（OsStr 全链路）；诊断名原始字节（D13 已处置；argv[0] 前缀 lossy 登记） | GNU 一致 | I14,差分 N 组 | L-DONE | VERIFY |
| 输出 | `-n` 行号、`-b` 偏移（0 基、每输入重置、`-o` 时=记录起始+区间起点）、前缀顺序 name:line:offset | GNU 一致 | T12,P01,P15,P16 | L-DONE | M-DONE（T12） |
| 输出 | 分隔符按行类型：匹配行 `:`、上下文行 `-`；`-Z` 仅替换文件名分隔符为 NUL；`-T` 前缀后加 `\t`（**GNU `len != 0` 条件——空内容行不发 tab**）；`-T` 对齐宽度 = 位数(st_size + (-n?1:0))（常规文件）或 19（非常规——INTMAX_MAX 位数；实测管道 18 空格；填充在色序列内） | GNU 一致 | P08–P10,C20,CO70–CO73,format 单测 | L-DONE | M-已对齐（批次 AA-1/AA-5：Apple `-Z`=解压已实现同名同义——基线节；输出 NUL 分隔与 `-T` Apple 选项子集无对应——批次 Y 实测） |
| 输出 | `-o`：非重叠、零宽不打印但算命中、`-x -o` 发覆盖区间、多模式同起始最长 | GNU 一致 | T10,T11,M02,M09,M14,W03 | L-DONE | M-DONE（T10/T11） |
| 输出 | `-c` 计数（含零计数、`-v`、多文件前缀、`-Z`）；`-l`/`-L`（首中即停/零中发名）；优先级 q>l/L>c>行 | GNU 一致 | T07,P05–P09,I16 | L-DONE | M-分歧（`-L` rc，D17；`-c`/`-l` 一致 T07） |
| 输出 | `-q`：首中即退 0（先前错误仍发）；无中时错误仍 2 | GNU 一致 | T08,T18,I06,I07 | L-DONE | M-DONE（T08/T18） |
| 输出 | `-s`：抑制文件类诊断（缺失/目录/读错），**不**抑制模式/解析错误 | GNU 一致 | T17,I09,E 组 | L-DONE | M-DONE（T17） |
| 输出 | `--label`（含空值）、stdin 名 `(standard input)`、≥2 输入才显前缀 | GNU 一致 | P11–P13,T18 | L-DONE | VERIFY |
| 上下文 | `-A/-B/-C`、`-NUM`、组分隔 `--`/自定义/无、重叠与相邻组合并、间隙判定 `s > last+1`、文件边界分隔 | GNU 一致 | T13,C01–C04,C17,C18,C19,context 单测 | L-DONE | M-DONE（T13 + `-NUM` 探针） |
| 上下文 | `-v` 围绕未选中行；`-o` 抑制上下文行发但分隔仍发；`-m` 计数单位=记录、达限后窗口发完即停、窗口内选中行作上下文（'-' 分隔）、窗口不延长 | GNU 一致 | C05–C12,context 单测 | L-DONE | VERIFY |
| 退出码 | 选中 0/未中 1/错误 2；错误优先于命中；`-q` 命中即 0 | GNU 一致 | T02,T08,T17,I06–I08 | L-DONE | M-DONE（T02/T08/T17） |
| 遍历 | `-r -R -d -D --include --exclude --exclude-from --exclude-dir`、链接/环/断链/权限 | **已对齐**：流式展开 + `-d/-r/-R` 后者优先 + basename 过滤 + 环检测（详见「目录遍历实测语义基线」；D14 同批处置） | 差分 traversal_* 组 + traverse 单测 | L-DONE | M-分歧（`-r/-R` 均 LINK_SKIP 不跟随，D17；include/exclude 最后规则赢一致） |
| 二进制 | `-a -I -U --binary-files=`、检测启发式、消息流 | **已对齐**（D12 已处置）：窗口 98304 + 行级粘滞 + 段级计数 + `-I` 分模式覆盖；`-U` 遗留无效果保持；**dev_null_output**（stdout=/dev/null → GNU out_quiet：stderr 消息抑制；rc/正常输出不变——实测）本方消息门控同型 | 差分 B/W/R/S 组 + cli + CO56 | L-DONE | M-分歧（消息模型/32KB 窗口，D17；`-a`/rc 一致） |
| color | `--color` 效果全组：SGR 序列（start `\x1b[<色>m\x1b[K`/end `\x1b[m\x1b[K`；`ne` 去 `\x1b[K`）、GREP_COLORS 语法（中止/未知名/空名/mt/ms/mc/rv/ne）、legacy GREP_COLOR + 弃用警告（-s 不抑制）、auto 判定（possibly_tty+TERM+isatty）、体着色（middle/tail/mid 等价/rv 互换/失衡 quirk）、头/组分隔/-c/-l 着色、D15/NUL/-z 交互 | **已对齐**（M2-T12，详见「color 输出实测语义基线」） | 差分 CO01–CO75 + PTY01–PTY11 + color/format 单测 | L-DONE | M-分歧（仅 GREP_COLOR + 非法值 rc2，D17） |
| `-z`/`-Z`/`-U` 平台差异 | GNU `-Z`=--null；Apple `-Z`=gzip 输入；GNU `-U`=遗留 | 平台分别断言 | — | Linux 侧 DONE（`-Z`/`-U` 实测） | **M-DONE（批次 AA-5 落地）**：`--null` 与 GNU `-z` 一致（T14）；`-Z`/`-J`/`-M`/`-X` 解压已实现且对齐 Apple——四格式命中/gz 直通（非魔数原样含 NUL）/bz2 魔数错 lseek(0) plain 粘滞回落（管道 ESPIPE 链）/xz CONCATENATED 多流/lzma alone + errno 残值链诊断 + stdin-only rc + EOF 尾巴块照发；probe5 电池 54/54；`-U` 未测 |
| `-P` PCRE | 参照支持（PCRE2 10.46） | **已对齐**（D2 已处置：dlopen 策略）：左端优先、单模式计数检查、`-x` 锚定覆盖、UTF 模式随 locale、错误文案=pcre2 原文；非法主语 rc1 静默两侧一致（D15 已处置）；CASELESS+UTF 无 UCP 仍折叠 é~É（U08 复测纠正旧注） | 差分 pcre_* 组（P01–P21 + U 组）+ engine/pcre 单测 | L-DONE | M-DONE（本方 brew pcre2 dlopen 实测可用；Apple grep 无 `-P` 不可对照） |
| locale | LC_ALL=C 字节语义；UTF-8 locale 全组（折叠、`-w` 词构成、D15 编码错误抑制/消息、上下文粘滞） | **已对齐**（M4-T2，详见「locale 与 Unicode 实测语义基线」） | 差分 U01–U94 + context/fixed/uni/engine 单测 | L-DONE | VERIFY（C locale 夹具一致；UTF-8 组未测） |
| 输出 | 编码错误行抑制+EOF `{prog}: {name}: binary file matches`（仅 Binary 模式；`-q/-c/-l` 不置位、`-I` 无消息、`-a`/C locale 不检查；上下文坏行粘滞截断+`used` 分隔符） | GNU 一致（probeL5 + U70–U88） | U70–U88,context 单测 | L-DONE | VERIFY |
| 环境 | GREP_OPTIONS 被 GNU 3.11 忽略（实测）；TERM=dumb 无色；POSIXLY_CORRECT 生效 | GNU 一致 | 差分环境隔离 | L-DONE | M-分歧（Apple 支持 GREP_OPTIONS，D17；POSIXLY_CORRECT 未测） |
| 信号/管道 | SIGPIPE 默认处置（141）；stdout 写失败 → 一次性写错误诊断 + rc2（`-s` 不抑制）；stderr 失败忽略 | **已对齐**（D11 已处置）：main.rs 恢复默认处置 + runner 写错误诊断/末尾刷新语义 | 差分（关闭管道、/dev/full ×2） | L-DONE | VERIFY |
| 帮助/版本 | 如实报告已实现功能+本项目身份（有意不冒充 GNU 全文，D10）；man/grep-rs.1 与 README 示例同源 | 有意差异 | lib 单测、docs_examples（M5-T2） | DONE(有意) | M-DONE（有意差异 + man 渲染实测——mandoc 266 行 rc0） |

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

1. **依赖策略（D2 处置；批次 Z 平台细化）**：dlopen 平台候选 soname（RTLD_NOW；
   Linux `libpcre2-8.so.0`、macOS `libpcre2-8.dylib`/`libpcre2-8.0.dylib`——
   Homebrew keg-only 不在 dyld 默认搜索路径）+ 手写 extern 声明（无头文件
   环境）；dlopen/dlsym 失败 → 明确报错 rc2（`PcreUnavailable` 文案本方自定
   ——参照环境恒有库，该分支不可差分对照，登记；macOS runner 未预装 pcre2、
   Apple grep 本身无 -P——macOS 上 -P 为超出兼容目标的扩展，单测库缺失时
   优雅 SKIP）。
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
15. **非法编码记录（D15 已处置，M4-T2）**：UTF-8 locale 下含非法字节的
    记录——PCRE2-UTF 真值矩阵：恒错误（rc=-23 非法字节 / -8 截断序列，
    与模式无关）→ 本方 `-P` 路径 rc1 静默。**GNU 侧复测纠正**：旧记录
    「多 token 模式不命中（rc1）」系早期探针夹具字节错误所致误判——
    probeL1–L5 锁定 GNU 对全部形状一致命中（`a|b`/`(a)`/`a?` 于
    `a\xffb` 均 rc0+抑制+消息）；glibc REGEXEC 与 GNU 全矩阵等价
    （单 token 快速路径命中 ≡ 正常匹配+抑制层）。`-P` 两侧一致 rc1
    静默（GNU -P 亦走 PCRE2 负 rc → 无命中）。详见「locale 与 Unicode
    实测语义基线」。
16. **登记边界**：`-m`+非法记录组合的病态路径未建模（limit_reached
    分支粘滞）；其他 UTF-8 变体 codeset 假定同 "UTF-8"；非 UTF 多字节
    locale（如 Shift-JIS）不可本机探测；macOS（Apple grep）`-P` 支持
    与否待测。

## ERE 花括号/操作符与参数解析实测语义基线（GNU grep 3.11，2026-12-22 探测批次 probe1–probe9 + 源码核对 dfa.c/regcomp.c/dfasearch.c/argmatch.c/quotearg.c/grep.c）

1. **两阶段编译管线**（src/dfasearch.c GEAcompile 源码核对）：stage-1 =
   bundled GNU regex 逐模式 `re_compile_pattern`（无后引用模式以
   `syntax_only` 模式编译、成功即 regfree；错误按模式序全部发出后
   exit(2)；`-f` 来源加 `{文件}:{行号}: ` 前缀——D9 登记）；任一 stage-1
   错误则 stage-2 警告全部不发。stage-2 = dfa.c `dfaparse` 解析合并模式串
   （`'\n'` 连接、RE_NEWLINE_ALT 下 `'\n'` ≡ `|` 且置 laststart）：告警经
   `dfawarn` 发 `{prog}: warning: {msg}`（`-s`/`-q` 不抑制）；`dfaerror` →
   die 小写文案、无文件前缀。行模式选择 = stage-2 DFA；`-o`/`-b` 区间 =
   stage-1 re_search——两阶段对病理模式分叉（D4/D16 登记）。
2. **stage-1 前导 `{` 丢弃**（regcomp.c parse_expr）：RE_SYNTAX_EGREP 含
   RE_CONTEXT_INDEP_OPS 且**清除** RE_CONTEXT_INVALID_OPS（源码
   `& ~(...)`）→ 段首 `*`/`+`/`?`/`{` 一律丢弃 token 后递归重解析（无
   stage-1 错误可能）。glibc REG_EXTENDED 保留 INVALID_OPS → 同形报
   REG_BADRPT（本方曾 rc2 差异根因）——由 normalize_ere 消除。GNU 锚使
   parse_expr 提前返回（ANCHOR 不可跟重复操作符）→ 锚后的操作符/`{` 亦为
   段首（同丢弃）。
3. **stage-1 区间分类**（parse_dup_op + fetch_number，ERE）：数字粘性
   （任一非数字 → 恒 -2）、饱和 MIN(32768, …)；`{}`（空字段停于 `}`）→
   REG_BADBR；`{,m}` → `{0,m}`；粘性/未闭合 → 回退字面量
   （RE_INVALID_INTERVAL_ORD）；`{n>m}` 或数字后非 `}`（含 `{n,m,x}`）→
   REG_BADBR；`(end==-1?start:end) > 32767` → REG_ESIZE（大写
   `Regular expression too big`）；其余有效区间。实测两端一致：
   `a{}`/`a{2,1}`/`a{2,3,4}` → `Invalid content of \{\}` rc2；`a{32768}`/
   `a{99999}`/`a{2,32768}`/`a{,32768}` → 大写 too big rc2；`a{2x}`/`a{2, 3}`/
   `a{ 2}`/`a{2,3x}`/`a{999...}`/`a{999...,}` → 字面量 rc1（GNU=glibc）。
4. **stage-2 dfa.c `{` 语义**：min/max 数字扫描无粘性（非数字即停）、
   饱和同 32768；逗号分支 minrep<0→0；无逗号 maxrep=minrep；闭合=停位
   `}`；invalid = !(闭合 && minrep≥0 && (maxrep<0 || minrep≤maxrep))。
   ERE invalid → normal_char 字面量（无警告）；valid + laststart → 警告
   `{...} at start of expression` → 退化（closure：前件复制 0..n 份；
   前件为空 atom 时 ≡ 消失 → 空匹配选择一切）；`RE_DUP_MAX(32767) <
   maxrep` → dfaerror 小写 `regular expression too big`（**无条件检查**，
   laststart 假亦发——前导/锚后段族溢出路径；警告仅在 laststart 真时）。
   laststart：模式首真；`(`/`|` 置真；`)`/普通原子/REPMN 置假；`^`/`$`
   锚与操作符**不改变**（实测 `^+x` 警告、`x$*y` 无警告）。
5. **非前导 `{0}`/`{0,0}` 退化**：glibc parse_dup_op `start==0 && end==0`
   → 释放前件返回 NULL ≡ dfa.c closure degenerate 分支（`tindex -=
   nsubtoks` 移除前件）——实测 `a{0}` 于 `zzz` rc0（空匹配）、`ab{0}` 于
   `a` rc0/于 `b` rc1（移除 `b` ≡ `a`）、`a{0}b` 于 `b` rc0；两端一致。
6. **锚后段族选择语义**（ERE 锚恒锚：RE_CONTEXT_INDEP_ANCHORS 两端同置；
   实测中段 `a^b`/`x$y` 不匹配字面量、BRE 中段为字面量两端一致）：
   - 操作符链（锚后连续 `*`/`+`/`?`）：零宽断言重复——链含 `*`/`?` →
     ≡ ε（移除锚：`x$*y` ≡ "xy" rc0、`^*x` ≡ "x" 任意处 rc0+警告）；
     全 `+` → ≡ 锚本身（`x$+y` 永不匹配 rc1、`x$+` ≡ "x" 行尾 rc0、
     `^+x` ≡ `^x` rc1+警告）；混合链 `x$**y`/`x$+*y` ≡ ε rc0。
   - `{...}`（valid）：minrep==0（含 `{0}`/`{0,n}`/`{,n}`/`{0,}`）→ ε
     移除锚（`x${0}y`/`x${0,3}y` ≡ "xy" rc0）；minrep≥1 → ≡ 锚本身
     （`x${2}` ≡ "x" 行尾 rc0、`x${2}y`/`x${2,}y`/`x${1,2}y` 永不匹配
     rc1）；溢出（maxrep>32767）→ 小写错误 rc2 无警告（`x${32768}y`、
     `x${2,32768}y`、`x${32768}`）。无效 → 字面量化断链（`x${2x}y`、
     `a${999...}b` rc1）。双锚 `x$$y` 永不匹配 rc1。
   - 警告时序：多模式按模式序发警告；`die`（小写错误）即停——实测
     `-e {2} -e {32768}` → 2 警告+错误 rc2；`-e {32768} -e {2}` → 1 警告
     +错误 rc2；stage-1 致命（`-e {2} -e a{2,1}`）→ 仅错误无警告（包装
     差异 D9）。
7. **模式去重**（src/grep.c update_patterns 哈希表）：字节相同模式仅首现
   保留——实测 `-e '{2}' -e '{2}'` → 1 警告；`-e '{2}' -e '{3}'` → 2；
   `-P -e x -e x` 不触单模式错误、`-P -f f -f f` 触 PCRE2 计数错误
   （M4-T1 已登记）。内联模式先按 `'\n'` 拆分再去重。
8. **BRE/-F 不归一化**：花括号/操作符均字面量（实测 `-G -e '{2}'` 匹配
   字面 `{2}` 行、无警告；`-F` 同）；BRE 无 RE_INTERVALS/INDEP_OPS。
9. **glibc getopt_long 缩写规则**（C 测试程序 gt.c/gt2.c 实测 + GNU
   long_options 表核对）：精确名优先；否则前缀按表序收集——全部匹配同
   (val, has_arg)（等价类：color≡colour、fixed-regexp≡fixed-strings、
   quiet≡silent）→ 归首项；否则歧义：`{argv0}: option '--{完整token}' is
   ambiguous; possibilities: '--n1' '--n2' ...`（列表=排除与首匹配等价项；
   token 含 `=值`：`--excl=x` → `option '--excl=x' is ambiguous`；空前缀
   `--=x` → 全表 50 项）+Usage/Try 行+rc2。缺参：`option '--{解析后全名}'
   requires an argument`（`--max-c` → `'--max-count'`）；no_argument+附加
   值：`option '--{全名}' doesn't allow an argument`（`--count=1`）。
   required_argument 消费下一 argv（dash-like 亦消费：`--label -n` →
   label="-n"）；optional_argument（color/colour）仅 `=` 形式。歧义候选
   实例：`--c` → context/color/colour/count；`--f` → fixed-regexp/file/
   files-with-matches/files-without-match（fixed-strings 等价省略）；
   `--i` → include/ignore-case/initial-tab/invert-match；`--l` →
   label/line-buffered/line-number/line-regexp；`--d` →
   devices/directories/dereference-recursive；`--r` → recursive/regexp；
   `--w` → with-filename/word-regexp；`--bin` → binary-files/binary。
   唯一前缀：`--q`
   （quiet）、`--s`（silent）、`--rec`、`--byte`、`--colo`（≡color）、
   `--fix`（≡fixed-regexp）、`--fixed-s`（fixed-strings）、`--no-mess`、
   `--max-c`、`--lab`、`--incl`、`--direc`、`--unix-by`。
10. **`-u`/`--unix-byte-offsets` 遗留选项**（src/grep.c case 'u'）：每次
    出现发一条 `{prog}: warning: --unix-byte-offsets (-u) is obsolete`；
    `-s`/`-q` 不抑制；无其他效果（实测 `-uu` → 2 条；`-u --version` →
    警告+版本 rc0；无模式 `-u` → 警告+Usage rc2）。
11. **`-d/--directories` argmatch**（lib/argmatch.c 源码 + 实测）：值按
    前缀匹配表序 [read, recurse, skip]——精确优先返回；唯一前缀采用
    （`-d rec`/`-d rea` → read 仅前缀/`-d s`/`-d ski`）；多前缀 →
    `ambiguous argument`（`-d r`/`-d ""`/`-d re`）；零 → `invalid
    argument`（`-d bogus`/`-d READ` 大小写敏感）；空值前缀命中全部 →
    ambiguous。消息：`{argv0}: {kind} argument {引用值} for {引用选项}` +
    `Valid arguments are:\n  - 'read'\n  - 'recurse'\n  - 'skip'` +
    Usage/Try + rc1（`-D` 与 `--binary-files` 无 argmatch 前缀、仅精确，
    文案 `unknown devices method`/`unknown binary-files type` rc2）。
12. **quotearg locale 引用**（lib/quotearg.c 源码 + od 字节核对）：外
    quote 随 locale_charset()——UTF-8（不区分大小写比较）→ `‘`（U+2018）/
    `’`（U+2019）；否则 ASCII `'` 两侧。值内：右 quote 子序列 → `\`+右
    quote（ASCII `'` 在 UTF-8 locale 非右 quote → 原样）；`\\` → `\\`；
    `\a\b\f\n\r\t\v` → 命定转义；其他不可打印 → 三位八进制 `\ooo`（逐
    字节）；单字节 locale（C/POSIX）：0x20–0x7e 原样、控制/DEL/≥0x80
    一律八进制（实测 `é` → `\303\251`；UTF-8 locale → 原样 `‘é’`，合法
    多字节序列 iswprint 可打印假设——病态控制宽字符分叉登记）；非法/
    不完整 UTF-8 序列 → 逐字节八进制。GB18030 codeset → a1ae/a1af
    （本机未安装，登记）。
13. **诊断前缀/Usage 行**：错误消息前缀 = argv[0] 原样（全路径）；
    Usage/Try 行程序名 = basename(argv[0])（getprogname；实测
    `exec -a /x/y/grep` → 前缀 `/x/y/grep:`、Usage `grep`）——本方 lib.rs
    已按此渲染（差分归一化 @PROG@ 覆盖两者）。
14. **大区间展开性能**：`a{2,32767}` 两端行为一致（rc0 命中 "aa"，手动
    核对）但 GNU 树展开超差分 harness 10s 超时——不入自动矩阵（D16 登记）。
15. **断言量化族**（D16 细化，M4-T4 复核——探测批次 probeL7/probeL8/ctest
    glibc 双路径 + 源码核对 src/dfasearch.c GEAcompile/dfasupported、
    lib/dfa.c closure/epsclosure）：未分组 `\b`/`\B`（GNU LIMWORD/
    NOTLIMWORD）紧随 `*`/`?`/`+`/`{...}`。**GNU 引擎按 locale 分叉**：
    - C locale：自有 DFA 树语义——`{1}`/`{2}` 展开空 ≡ 裸断言（`x\b{1}`
      于 "x" rc0）、`*`/`?` ≡ ε 移除（`x\b*` 于 "xy" rc0）、`+` ≡ required
      （`x\b+` 于 "xy" rc1）、`{0}` ≡ ε 移除（解析期 LIMWORD 离树 →
      dfasupported=true 双 locale 皆走自有 DFA → `{0}` 族双端一致）。
    - UTF-8/多字节 locale：LIMWORD 在树 → `dfasupported=false` → glibc
      回退（`re_set_syntax(RE_SYNTAX_EGREP)` + `re_compile_pattern`——
      ctest 双路径实测：REG_EXTENDED 拒 `\b{op}` rc13 "Invalid preceding
      regular expression"，RE_SYNTAX_EGREP 接受）：`*?+` ≡ required 断言
      （`x\b*` 于 "xy" rc1）、有效区间恒死（re_search 全 -1：`{1}`/`{2}`/
      `{0,1}`/`{0,2}`/`{,3}`/`{1,}`/`\B{1}` 等）、溢出 dfaerror 小写。
    grep-rs 对齐 glibc/多字节语义（normalize_ere 断言量化族处置）：
    - `*`/`?`/`+` → 剥离量词保留断言（required；`+` 双端一致，`*`/`?`
      GNU-C ≡ ε 分叉登记）。
    - `{0}`/`{0,0}` → ε 移除（断言随区间消失——双端一致）。
    - 其余有效区间 → 死片段 `$0`（`$` 恒锚——其后字面量永不匹配，全模式
      死；GNU-C ≡ 裸断言/ε 分叉登记）。
    - 溢出 → too_big 小写消息路径（保留断言 + 字面量化 `\{`；裸
      `x{99999999999}` 走 glibc ESIZE **大写**——断言后小写，不同源实测
      可辨）。
    - 无效形态（`{}`、`{n>m}`、`{n,m}` 后非 `}`、含非数字、未闭合）→
      保留断言 + 字面量化 `\{`（无警告；**`\b` 前缀翻转 `{}` 命运**——裸
      `x{}` dfaerror rc2 "Invalid content"、`x\b{}`/前导 `\b{}` 字面化
      rc1；GNU-UTF8 中段 `x\b{2x}`/前导 `\b{}` dead、GNU-C 字面量之分叉
      登记）。
    - `\b`/`\B` 不清 laststart（GNU lex 实测）：前导 `\b*`/`\b?`/`\b+`/
      `\b{0}`/`\b{1}` 照常告警（操作符/`{...}` at start of expression；
      `\b**` 逐 token 两警告）。
    - 分组 `(\b){op}`/`((\b)){1}` 不属本族（glibc 接受、双端 + 本实现
      一致：`*`/`?` ≡ ε、`+` ≡ required、`{0}` ≡ ε、`{1}` ≡ required
      断言；`(`…`)` 边界清断言链）。
    - 死模式族行为（`$0` 片段）实测全模式一致：-v 反转选中一切 rc0、
      -c 计 0 rc1、-o/-l/-L/-q/-C/-w/-i/--color/多模式 dead+live（live
      生效）均自然一致。
    - 差分固化：AQ01–AQ15（C locale 双端一致形态）+ AQ20–AQ30
      （en_US.utf8 分叉形态，本端 == GNU-UTF8 目标）；分叉且双 GNU
      引擎不一致形态（`x\b{}` 于 "x{}" 等）不入差分（本登记）。

## BRE 归一化与 stage-1 错误发射实测语义基线（GNU grep 3.11，2026-12-22 探测批次 probe10–probe13 + 源码核对 lib/regcomp.c、src/grep.c、src/dfasearch.c）

1. **文案表逐码一致**：GNU bundled regcomp.c 消息表（RE_BADPAT
   "Invalid regular expression"、RE_ESCCHAR "Trailing backslash"、
   RE_BADREF "Invalid back reference"、RE_BRACK "Unmatched [, [^, [:, [.,
   or [="、RE_LPAREN "Unmatched ( or \\("、RE_BRACE "Unmatched \\{"、
   RE_BADBR "Invalid content of \\{\\}"、RE_RANGE "Invalid range end"、
   RE_BADRPT "Invalid preceding regular expression"、RE_END "Premature end
   of regular expression"、RE_ESIZE "Regular expression too big"、RE_ERPAREN
   "Unmatched ) or \\)"）与 glibc regerror 码 0–16 **字节一致**（C 探针
   gliberr.c 全表实测 + 源码核对）→ 直接透传、无需映射；包装前缀移除。
2. **stage-1 错误发射时序**：按模式序发出**全部**错误后 exit(2)（3 坏行
   `-f` 文件 → `:1:`/`:2:`/`:3:` 三条；`-e 'a(' -e 'b[' -e 'c\'` → 三条
   按序）；任一 stage-1 错误则 stage-2 警告/too-big **全部不发**（实测
   `-e '{2}' -e 'a('` 与反序均仅错误一条）；`-s`/`-q` 不抑制模式错误
   （实测）。
3. **`-f` 前缀机制**（grep.c pattern_file_name/update_patterns 源码核对 +
   probe13 实测）：patloc 记录（lineno, filename, fileline）区间；
   `new_lineno = lineno − patloc[i-1].lineno + patloc[i-1].fileline` ≡
   「模式在其来源文件内的 1 基行号」（含空行）；去重保留首现**及其
   origin**——`-e 'a(' -f fbad3` → 内联 a( 裸消息、文件 a(（行 1）被去重、
   b(/c( 保留原行号 `fbad3:2:`/`fbad3:3:`；反序 `-f fbad3 -e 'a('` →
   `:1:`/`:2:`/`:3:`（内联去重）。命令行/`-e` 模式 filename="" → 裸消息；
   `-f -` → `-`。
4. **BRE 分叉根因**：GNU RE_SYNTAX_GREP = POSIX_BASIC & ~(
   INVALID_INTERVAL_ORD | CONTEXT_INVALID_DUP)（regcomp.c 源码）；glibc
   REG_BASIC 保留 INVALID_DUP → 已处理重复 T1（`*`、`\{…\}`、`\+`、`\?`）
   后随 T2 ∈ {`*`, `\{…\}`} 报 BADRPT rc13（C 探针 glibcp：`a**`、
   `a\{2\}*`、`a\{2\}\{3\}`、`a\?\{2\}`、`x\{2\}*` 全 rc13；`a\{2\}\+`
   rc0——T2=`\+` 不触发）；GNU 允许嵌套（stage-1 fallthrough + stage-2
   dfa closure 自然嵌套：`a**` ≡ a*、`a\{2\}\{3\}` ≡ a{6}，fa/fa6 实测
   rc0）。
5. **F1 段首 `\{` → 字面量 `{`**：GNU parse_expr OP_OPEN_DUP_NUM 案例因
   INVALID_DUP 清除且无 INDEP_OPS → fallthrough CHARACTER（字面 `{`、
   无警告——安装版实测 `x\ y`/`\ q`/`\{2\}` 均无告警）；余部照常解析
   （`\{2\}` ≡ 字面 "{2}"，文件 "{2}" 实测 rc0）。段首（es）= parse_expr
   首 token：模式首、`\|` 后、`\(` 后、锚后——`^` 锚判据 = GNU lasttok ∈
   {END, LPAREN, OR}（连续第二个 `^` 为字面量，`^^x` 于 "^x" 实测 rc0）；
   `$` 锚按位置（模式末或下一字符（跨反斜杠一位）为 `)`/`|`）；组闭 `\)`
   后 es=假（dup 循环语境）。非段首 `\{` = 区间 token（两端同核，原样）。
6. **F2 包裹**：T2 触发时对 [atom 起点, T1 终点] 外插 `\(`…`\)`（`]` 落入
   两重复之间即避开 glibc INVALID_DUP 的相邻 token 检查——检查集仅
   ASTERISK/OPEN_DUP_NUM）：`a**` → `\(a*\)*`、`a\{2\}\{3\}` →
   `\(a\{2\}\)\{3\}`、`\(ab\)**` → `\(\(ab\)*\)*`、`a***` →
   `\(\(a*\)*\)*`。**BRE 组必须 `\(`/`\)` 转义形式——裸 `(`/`)` 是字面量**
   （首版实现误用裸括号 → 语义分叉 `a**` rc1，探测暴露后修正）。es 下
   `*`/`\+`/`\?` 为字面量原子（fallthrough，`\|^*x` 于 "*x" 实测 rc0）。
7. **F3 深度 0 `\)`**：GNU parse_expr RPAREN 案例 → REG_ERPAREN
   "Unmatched ) or \)"（RE_SYNTAX_GREP 无 RE_UNMATCHED_RIGHT_PAREN_ORD）；
   glibc → REG_EPAREN "Unmatched ( or \("。修正判据 = glibc 消息恰为
   "Unmatched ( or \(" 且深度扫描发现深度 0 `\)`（`\(`→+1、`\)`→深度 0
   命中否则 -1；类内容/其他转义跳过 2 字节；尾部孤立 `\` 不计——EESCAPE）
   ——按消息判据对平台码值差异不敏感。未闭合组 `\(a`、`\(a\)\(b` 两端
   均 EPAREN（不修正）；类内 `[\)]` 不算深度 0 闭合符。
8. **`-P` 错误无前缀**：`-P -f` 坏文件 → 裸 pcre2 消息（实测）；`-P` 多
   模式计数检查先于编译错误（保持，`-P -e x( -e y[` → 计数错误）。
9. **NUL 模式**：GNU `-f` 文件 NUL 模式正常处理（rc0/1）；本方报
   NulInPattern（D6 另行处置；前缀格式适用）。

## locale 与 Unicode 实测语义基线（GNU grep 3.11，2026-12-22/23 探测批次 probeL1–L5 + 补测约 170 点；源码核对 localeinfo.c/dfa.c/grep.c）

1. **locale 机制**：`setlocale(LC_ALL, "")` 接线（差分两侧同 `LC_ALL`
   子进程环境）；多字节判定 = `MB_CUR_MAX > 1`（localeinfo.c:89）。本机
   可用 locale：C、C.utf8、en_US.utf8、POSIX；测试默认 LC_ALL=C。
2. **-i 正则路径折叠矩阵**（glibc REG_ICASE ≡ GNU counterpart 集，
   probeL3/L4 全矩阵）：é~É、ı~i、ſ~s、µ~Μ/μ、ς~σ 折叠（rc0）；İ≁i、
   K(kelvin)≁k、ß≁s 不折叠（rc1，折叠不对称）；C.utf8 与 en_US.utf8
   一致；C locale 字节比较不折叠。GNU 算法（localeinfo.c:132
   case_folded_counterparts）：uc=towupper(c)、lc=towlower(uc)；uc≠c 则
   收 uc；lc≠uc∧lc≠c∧towupper(lc)==uc 则收 lc；lonesome 表 19 字符
   （0x00B5/0x0131/0x017F/0x01C5/0x01C8/0x01CB/0x01F2/0x0345/0x03C2/
   0x03D0/0x03D1/0x03D5/0x03D6/0x03F0/0x03F1/0x03F2/0x03F5/0x1E9B/
   0x1FBE）逐个判定收录。本方 `uni::folded_counterparts` 逐行镜像，
   经 C 垫片 towupper/towlower 取同 libc 表。
3. **-iF 固定串路径**（GNU fgrep_icase 机制 grep.c:2240-2340）：模式
   判据 `fgrep_icase_charlen`——单字节字符且全部 counterpart 为单字节
   → 字节路径（ASCII 折叠）；多字节字符且**无任何** counterpart → 字节
   路径（toupper 字节稳定性近似，登记）；否则 → 字符级 DFA。本方
   `engine::fixed::CompiledPat` 镜像：`len==1 → counterparts 全 <0x80`
   走 Bytes；`len>1 → counterparts 空`走 Bytes；否则 Chars（`fold_set`
   逐字符）。实测：é/É、ı/i、ſ/s、µ/Μ、ς/σ 折叠；İ、kelvin、ß 不折叠；
   C locale 不折叠（U30–U41）。
4. **-w 词构成**（GNU dfa.c:156/831：iswalnum + `_`；sbctowc 无效 →
   非词）：en_US.utf8 实测 é/中/µ/ß/ñ/Ⅷ/ı/İ/ſ/K/ς/Σ 为词构成字符，
   ²/½/₀ 非；无效字节非词（`-w x` 于 "\xffx" 命中+D15 消息，U56）；
   单字节 locale 逐字节（C：≥0x80 非词 → `-w é` 于 "é" rc0，U60）。
   glibc iswalnum 数据与 GNU 一致（wcd 探针 15 码点全等）。
5. **-w 零宽与字符边界对齐**：GNU DFA 字符对齐——空模式候选仅在
   字符边界且边界有效处命中：`-w ''` 于 "²\n" rc0（² 非词构成 →
   两侧边界有效）、"中\n" rc1（词构成）、"a\n" rc1；中缝字节位置候选
   拒绝（本方 `uni::is_char_boundary`：回扫 lead 字节+前向解码恰止于
   pos；非零宽有效模式不可能起于中缝——lead ≥0xC0 与延续字节 0x80-0xBF
   不相交；无效字节 BACKREF 模式两侧字节级一致）。零宽计入选择（rc0）
   但 `-o` 不输出（word_all 过滤，推进 start+1——T11 规则）。旧断言
   「零宽恒不满足」系 ASCII 文件特例，probeL2/L5 修正。
6. **D15 编码错误模型**（命中判定与抑制/消息分层）：
   - 判定：mbrtowc/imbrlen 扫描（EILSEQ/EINVAL，含行尾截断序列
     "x\xc3\n" → 非法）；本方垫片 `grs_line_valid` 带 `MB_CUR_MAX<=1`
     门 → C locale 恒合法。**C locale 不检查以实测行为为准**：GNU 3.11
     源码 unibyte_mask 分析暗示 C locale 检查生效，但安装二进制实测
     C locale 原样输出无消息——观测行为优先于源码推断。
   - 抑制：选中且编码非法 → 行模式抑制整行输出；`-o` 逐区间检查
     （`print_line_head` 只看 match span——grep.c:1245-1251：坏 span →
     该行全部区间放弃；有效 span 照发，U75/U76/U87）。
   - 消息：该输入全部 stdout 之后（EOF 时机）stderr
     `{prog}: {name}: binary file matches`；仅 Binary 模式；`-q/-c/-l`
     不置位；`-I` 无消息；`-a`/Text 不检查；`-s` 不抑制；NUL+编码文件
     → 单条消息（共享 bin_msg）；多文件 → 每文件一条；stdin →
     `(standard input)`。
   - rc：经选中贡献（坏命中行 → rc0）；`-c` 计数不受影响（无消息）。
   - **上下文粘滞语义**（GNU prline/prpending 内部，grep.c:1296-1396）：
     坏 trailing 行 → Context action 抑制+置位、cursor 粘滞（lastout
     不更新）、该组全部后续 trailing 行丢弃（推入 pending 窗口）；坏
     match 行 → 无 Match action、lastout 粘滞；下一组分隔符经陈旧
     lastout（`s_start > lastout+1`）或 `used` 标志（首组全抑制时
     lastout=0 → `p != lastout` 恒真 → 分隔符照发）；坏 leading 行 →
     发射时快照检查（p.bytes），调用方推进（无粘滞）。本方
     `context.rs` stalled/used 状态镜像（drive_bad 单测 4 例 + U77/U78）。
   - 命中级矩阵（GNU ≡ glibc 全形状）：`a`/`a|b`/`.`/`[ab]`/`\w`/`b`/
     `^a` 于 "a\xffb" → rc0+抑制+消息；`ab`/`a.b`/`a$` → rc1；`-c` →
     "1"；`-o 'a|b'` → 区间 a+b。旧登记「多 token 不命中」系探针夹具
     字节错误误判，已纠正。
   - `-P` 路径：PCRE2 负 rc → 无命中 → rc1 静默；GNU -P 同走 PCRE2 →
     两侧一致（U04 保持）。
7. **-P 折叠**：CASELESS+UTF（无 UCP）下 é~É 折叠（GNU ≡ 本方 rc0——
   PCRE2 UTF 模式 caseless 无需 UCP；U08 旧注「GNU 实测 rc1」系夹具
   字节错误误判，probeL3 复核纠正）；`\w` 属性类仍 ASCII-only（U02/
   U06：é 不匹配 `\w`，GNU 同）。
8. **字符类/区间**：`[[:alnum:]]` 中∈（rc0）/²∉（rc1）；`[.ch.]` 排序
   元素命中 ch；`[a-é]` 多字节端点区间怪癖——端点 a/é 命中（rc0）而
   区间内 z 不命中（rc1）**两侧一致**（GNU dfa known_bracket_exp=false →
   BACKREF 路径，机制未完全阐明；一致性锁定 U93/U94）。
9. **登记边界**：toupper 字节稳定性对「多字节无 counterpart 字符」未
   建模（GNU bm 字节路径近似；C/UTF-8 系恒等，exotic locale 未探测）；
   `-m`×编码组合病态路径（limit_reached 分支未建模粘滞）；GNU 内部
   快速路径谓词不可观测（行为级锁定）；非 UTF 多字节 locale（如
   Shift-JIS）不可本机探测；macOS（Apple grep）locale 行为全部 VERIFY。

## color 输出实测语义基线（GNU grep 3.11，2026-12-23 探测批次 probeC1–C3 约 70 点 + 源码核对 src/grep.c color 区块、lib/colorize-posix.c）

1. **WHEN 值集**（大小写不敏感，c_strcasecmp）：`always/yes/force` → 恒着色；
   `never/no/none` → 恒不；`auto/tty/if-tty`（及无值）→ auto；非法 →
   `show_help` → 帮助 + rc0（解析错误仍优先——`--color=bogus --bogus` →
   rc2）。auto 判定 = `possibly_tty && should_colorize() &&
   isatty(STDOUT)`：possibly_tty = 非 `-q` 且 fstat(1) 字符设备且非
   /dev/null 同 inode；should_colorize = TERM 已设且 ≠ "dumb"（**空 TERM
   → true**——C96 实测；未设 → false——C95）。pty 内管道（stdout 非
   tty）→ 关（C99）；`TERM=dutch` → 开（仅 dumb 特殊——C100）。
2. **SGR 序列**：start = `\x1b[<色>m\x1b[K`、end = `\x1b[m\x1b[K`
   （`\x1b[K` = erase-to-EOL；`ne` 能力去之——C17/C92）。**空色串不发
   序列**（C18）；序列可**失衡**（tail 空时 line_color start 无配对 end
   ——C13/C73 quirk 照实复现）。默认：ms=mc=`01;31`、fn=`35`、ln=`32`、
   bn=`32`、se=`36`、sl/cx=空。
3. **GREP_COLORS 语法**（GNU parse_grep_colors 镜像）：`名[=值][:名[=值]…]`；
   值仅 `;`/数字（**非法字符 → 整体中止**——当前段不应用、后续忽略，
   C22/C23）；`=` 在名首或段内第二个 → 整体中止（C20/C21/C22）；名内
   字符不校验（未知名跳过——C19）；空名段忽略（C117）；空值合法
   （`ms=` → 无色——C18；`ms=;` → `;`——C116）。能力：`mt`（赋值后 fct
   复制至 mc——顺序敏感 C91）、`ms/mc/fn/ln/bn/se/sl/cx`、`rv`（fct：
   color_option=-1——着色开且 -v 时 sl/cx 互换；无值也执行 C25）、`ne`。
4. **legacy GREP_COLOR**（单数）：非空且整串仅 `;`/数字才采纳（置 ms/mc；
   `;`、`01;31;`、`12` 采纳——C78–C80；`x`、`1x` 不采纳——C28）。弃用
   警告判据 = GNU 指针相等（`selected == userval || context == userval`）
   的等价形式：**legacy 采纳且 GREP_COLORS 未置 mt** → stderr
   `{prog}: warning: GREP_COLOR='<值>' is deprecated; use
   GREP_COLORS='mt=<值>'`（`-s` 不抑制——C76；`--color=never` 无警告
   ——C77；GREP_COLORS 置 mt → 无警告——C30）。
5. **着色位点**（全部 color_option 门控）：
   - 头（print_line_head）：fn 包名字；se 包分隔符（`-Z` 时 NUL 原始
     无 se——C56）；ln/bn 包数字（`-T` 宽度填充在序列内）；`-T` tab 仅
     **内容非空**时发（GNU `len != 0`——空行 `1:\n` 无 tab，实测）；
     `-o` 每区间发全头（C118b）。
   - 体（print_line_middle/tail，行模式）：matching = (sep==SELECTED) ^
     out_invert；line_color = 同式 ^ (rv) ? sl : cx；match_color =
     SELECTED ? ms : mc。匹配段：line_color start（无 end）+ 前缀原始 +
     匹配色包裹；段尾 tail（line_color start/内容/end，排除 eol 与前一
     `\r`——GNU 读取层恒补 eol，故 tail 边界 = len+1-eol_size）。
     **mid 回绕等价**：GNU 零宽 mid 记忆/回绕在最左最长枚举下与本方
     顺序扫描逐字节一致（无缝隙证明：零宽仅在最长即零宽处出现 → 前一段
     终点 = mid；tail 起点同）。零宽计入选择但 -o/着色体不发。
   - `-v` 上下文行（REJECTED + invert → matching=true）：mc 着色 + cx
     前缀（C73/C74）；`-v` 选中行：matching=false → 仅 sl/cx tail
     （C25/C26：rv 互换 sl/cx）。
   - `-o`：每区间 head + 匹配色（invert → mc——病态组合无输出，登记）
     + 区间 + eolbyte（C40/C41/C86）。
   - 组分隔：se 包分隔文本 + 换行原始（C70）；`-c`：fn 名 + se ':' +
     计数原始（C50）；`-l/-L`：fn 名 + 终止符原始（C51）。
   - D15/NUL 交互：坏行抑制先于任何色序列（head 检查——C84/C113）；
     `-o` 逐区间检查（有效区间照发色——C85）；NUL 默认二进制 → 消息
     抑制照旧（C90/C111）；`-a`/text → 不检查原样（C83/C110/C119）。
6. **`-T` 对齐宽度**（print_offset `%*`，独立于 color）：常规文件 →
   位数(st_size + (-n?1:0))（C81：251+1 → 3；C115：1006+1 → 4）；
   **非常规（管道/设备/fifo）→ 位数(INTMAX_MAX) = 19**（实测管道 18
   空格——C48 形态；本方 fstat 同判据）。
7. **dev_null_output**（stdout=/dev/null 同 inode）：GNU → out_quiet
   （正常输出/消息抑制、-l/-L/-c 禁用、done_on_match 早退）；rc 与
   正常输出实测不变（输出不可见）——本方仅门控 stderr 消息（binary/
   encoding），其余登记（不可观测差异）。
8. **登记边界**：`-v -o` 病态组合两侧皆无输出（未锁 rc 细节）；混合
   empty/非 empty 多模式的 GNU mid 序列以等价算法覆盖（无缝隙证明），
   exotic locale 大小写对应集未逐一探测；pty 差分依赖 script(1)
   （缺失软跳过）且 script 不传播子进程 rc（命令内嵌 `echo GREP_RC=$?`
   比较）；pty 下 GNU 行缓冲 vs 本方 BufWriter——混合流用例禁入 pty 组
   （交织语义由管道组覆盖）；着色区间行模式逐记录重算（性能登记
   M5-T4）。macOS（Apple grep --color）全部 VERIFY。

## Apple grep 实测语义基线（macOS，2026-12-22 批次 Y 探测）

参照：Apple `/usr/bin/grep` = BSD grep 2.6.0-FreeBSD（身份见顶部表）。
证据：源码基线 apple-oss-distributions/text_cmds（grep.c/grep.h/file.c/
queue.c/util.c 通读）+ C 探针（regc/regc2 系统 regex、enh REG_ENHANCED
开/关差异电池、codeset nl_langinfo）+ shell 电池（probe_apple 行为矩阵、
cmp_apple 23 对齐点并排、cmp_fixtures 18 夹具并排 18/18）。探测工作区
`/tmp/grs-probe-m1/`（仓库外，可复跑）。

### 系统 regex（regcomp/regexec）平台事实

1. **REG_ENHANCED=0400**（"Additional (non-POSIX) features"）：ERE 反向
   引用需此 flag（缺省时 `\1` 为八进制转义 0x01——判别例 `(ab)\1` 于
   "ab\001" 裸模式误命中、ENH 下按反向引用语义不中）；BRE 反向引用
   本平台原生支持（ENH 前后一致）；ENH 另启用惰性量词（`a{1,2}?`）、
   `\s`、`\b` 词边界等扩展——与 Apple grep 一致（其 Apple 平台 cflags
   基=REG_NOSUB|REG_NEWLINE+REG_ENHANCED，grep.c 源码核对）。错误文案
   与区间上限 ENH 前后全表一致（enh 电池 C 组）。
2. **空模式恒被拒**：rc14 "empty (sub)expression"（BRE/ERE 同）；
   Apple grep 以 matchall 全局标志绕过 regcomp（空模式命中一切记录）。
3. **REG_STARTEND=00004** 支持；STARTEND 范围内 `.` 匹配 NUL（与 GNU
   `-a` 一致、与 glibc 默认相反——D5 平台列；regc2 探针）。
4. **重复上限 255**：rc18 "maximum repetition exceeds 255"（glibc
   RE_DUP_MAX=32767——`a{255}` OK / `a{256}` 拒）。
5. **错误文案 BSD 风格**（Apple grep 直接透传 regerror，`grep: {文案}`
   rc2）："brackets ([ ]) not balanced"（rc7）/"parentheses not
   balanced"（rc8）/"invalid repetition count(s)"（rc10）/"repetition-
   operator operand invalid"（rc13）/"trailing backslash (\)"（rc5）/
   "empty (sub)expression"（rc14）/"maximum repetition exceeds 255"
   （rc18）。GNU bundled 文案表（D9）仅适用于 Linux。
6. **REG_NEWLINE**（Apple grep 置位）：`$` 匹配换行前、`.` 不匹配 `\n`。
   本方不置位——行模式记录已去 `\n` 行为等价；`-z` 记录含 `\n` 的病态
   组合未测（登记）。
7. **nl_langinfo**：CODESET=0（macOS 宏，SDK `_langinfo.h` 实读；
   glibc 的 14 在 macOS 是 ABDAY_1 星期名）；UTF-8 locale → "UTF-8"、
   C → "US-ASCII"（codeset 探针；本方平台常量已修）。

### Apple grep 行为实测要点（对齐/分歧）

- **与 GNU 模型一致（对齐确认）**：`-e ''` 全命中/`-v -e ''` rc1/`-e '' -o`
  零宽不输出/`-x ''` 只中空行；ERE/BRE 反向引用（ENH 后本方一致）；
  `-w foo` 最左边界；`-5` 数字=上下文简写；getopt_long 唯一前缀缩写
  （`--line-n`）；`-C` 无值 rc2+usage；include/exclude 最后规则赢；
  `--null` 记录按 `\0` 切分（T14 夹具一致）；退出码聚合
  `exit(matched ? (file_err ? (qflag?0:2) : 0) : (file_err ? 2 : 1))`。
- **分歧（本方保持 GNU 模型，D17 登记）**：
  1. `-w ''` 恒不中（rc1，含空行记录也不中；GNU 模型=边界有效处命中，
     probeL2 实测）；Apple -w=事后边界检查+retry(so+1)、与 -x 同用被禁。
  2. `-L` 不反转 matched（rdar 88986027）：发名文件后 rc 停 1；GNU rc0。
  3. `-m0` 输出命中行 rc1（GNU：短路静默 rc1 无输出）；`-m -1` 同型。
  4. 二进制：首 32KB（MAXBUFSIZ）窗口含 NUL → 整文件 binary；消息
     "Binary file %s matches" 走 **stdout** 无 prog 前缀；`-c` 计段；
     二进制文件匹配时切 C locale（rdar 10462853）。GNU 模型（本方）：
     stderr+prog 前缀+窗口 98304+行级粘滞。
  5. `-r`/`-R` 均默认 LINK_SKIP（rdar 25930963）：实测 -r/-R/-rp/-rO
     四形态输出全同（符号链接目录/文件均不跟随）；源码：-O=
     FTS_COMFOLLOW|FTS_PHYSICAL、-p=PHYSICAL、-S=LOGICAL。GNU `-R`
     跟随符号链接。
  6. `-Z` = 输入解压（GNU `-Z`=NUL 分隔——**同名反义**）：gzip=zdopen/
     bzip2=BZ2（魔数错→lseek(0) 回落，管道 ESPIPE）/xz/lzma；实测
     `-Z` gz 文件命中、损坏魔数普通文件回落原样读（无命中 rc1）、
     管道损坏魔数 rc1。实现为 dlopen 式库链接（zlib/libbz2/liblzma），
     非外部命令。**已对齐（批次 AA-5 落地，2026-12-23）**：本方
     `-Z`/`-J`/`-M`/`-X` 以 cfg(apple) 门控实现同名解压语义——见
     「本方对齐措施」第 6 条与 probe5 电池（54/54）详情。
  7. GREP_OPTIONS 被支持（空格分隔、无反斜杠转义）；GNU 3.11 忽略。
  8. `--color` 仅 GREP_COLOR 环境变量、非法值 errx rc2（GNU=帮助+rc0
     怪癖）；无 GREP_COLORS 全语法。
  9. ERE 前导操作符（`+a` 等）：regcomp 直接拒 rc2（GNU=stage-2 警告
     +退化，本方 GNU 模型）。
  10. 选项子集：无 `--exclude-from`/`-T`/`-P`/`-N`/`--group-separator`；
      `-y`=-i 弃用别名；usage 文本 BSD 风格。

### 本方对齐措施（批次 Y 落地，Linux 路径零改动）

1. 垫片 `native/posix.c`：Apple 平台 cflags 加 REG_ENHANCED
   （`#if defined(__APPLE__) && defined(REG_ENHANCED)`）——对齐 Apple
   grep；ERE 反向引用/`\s`/`\b`/惰性与 Apple 一致，与 GNU 的分歧属
   平台差异（上表）。
2. 空模式合成（`src/engine/posix.rs`，`cfg!(target_vendor = "apple")`
   门控）：合成零宽匹配对齐 Apple grep matchall 语义（GNU 语义同向）；
   glibc 路径不变（regcomp 接受空模式自然命中）。
3. PCRE2 dlopen 平台候选（`src/engine/pcre.rs::pcre2_candidates`）：
   macOS 依次 `libpcre2-8.0.dylib`、`/opt/homebrew/lib/`、
   `/usr/local/lib/`、`/opt/local/lib/` 前缀（brew pcre2 10.49 实测
   加载成功）；Linux 保持单 SONAME（错误文案逐字不变）。
4. `nl_langinfo` CODESET 平台常量（macOS=0 / 其余=14）。
5. 测试平台门控：glibc 专属断言（`.` 不匹配 NUL、GNU 文案表）
   `cfg(not(target_vendor = "apple"))`；新增 Apple 侧断言
   （dot_matches_nul_apple、regcomp_error_bsd_text_apple）。
6. **解压管线（批次 AA-5 落地，2026-12-23，`native/decomp.c` +
   `src/decompress.rs`，`cfg(target_vendor="apple")` 门控）**：
   `-Z`=gzip / `-J`=bzip2 / `-M`=lzma / `-X`=xz（filebehave last-wins
   与 Apple 赋值语义一致；`-Z --mmap`→MMAP 生效、`--mmap -Z`→GZIP 生效、
   `-u`=MMAP；全局 filebehave 逐文件一致应用）。C 垫片逐行复刻 file.c
   grep_open/refill/dread：GZ=`gzdopen`+gzread **直通**（非 gz 原样字节含
   NUL）、BZ=`BZ2_bzdopen`+`BZ_DATA_ERROR_MAGIC`→close+plain 粘滞+
   `lseek(fd,0)` 原样读（管道 ESPIPE→"Illegal seek" 诊断+rc1 链）、
   XZ=`lzma_stream_decoder(UINT64_MAX,LZMA_CONCATENATED)` 多流、
   LZMA=`lzma_alone_decoder`；open 时早 refill 失败=open 失败（Apple
   "catches errors early"，裸 strerror 诊断）；EOF 尾巴块（-c 计数/-l/-L
   发名/二进制消息）无条件照发（fgetln NULL 与 len==0 同 break）。
   **errno 影子机制**：Apple warn 打印粘滞残值 errno、Rust 运行时扰动
   live errno → 垫片内 syscall 失败点记录残值 + `grs_dnote` 外源注记
   （traverse metadata Err 臂/目录短路 EISDIR/runner open 竞态臂）；
   进程起始影子=0（"Undefined error: 0" 全等）。**stdin-only rc**
   （grep.c __APPLE__ L795-801：无文件操作数且非递归→`exit(!matched)`
   完全忽略 file_err、rc∈{0,1}）。SDK 无 lzma.h → 自声明 ABI（布局源自
   brew XZ 5.8.4 头、append-only 旧库安全；abi_probe 实测：系统 liblzma
   经 dyld shared cache 兼容、STREAM_END 后 FINISH 良性→无尾换行尾行
   存活）。grep_close 不调库级清理（与 Apple 自身泄漏净效果一致）。
   豁免登记：包装名（zgrep）检测、stdout 写失败 `err(2,"stdout")` 文案、
   模式内嵌 NUL。验证：probe5 电池 54/54 + 回归 battery3 61 / AA-2 49 /
   probe4 系 112 全绿 + lib 188/cli 40。

### 未测项（保持 VERIFY）

余未测：`-z` 记录含 `\n` 的病态组合（REG_NEWLINE 基础语义已由 AA-2
`-z` 电池 7 例实测）、非 UTF-8 路径诊断、`-d/-D` 动作矩阵全组、长选项
歧义消息文案、包装名（zgrep）检测（豁免登记）。批次 AA-1..AA-5 已实测
移出本清单：`--label`（仅 stdin——AA-4）、color 输出细节（仅
GREP_COLOR——AA-4 全族两侧字节一致）、GREP_OPTIONS 注入解析（AA-1
对照一致）、UTF-8 locale 重点组（AA-3 双 locale 电池：折叠/词构成/
非法字节 NOMATCH/-F 非法模式 rc2）、`-Z` CONCATENATED 多流（AA-5
probe5 MULTI_XZ）、SIGPIPE 141（AA 调研确认对齐）、`-T`（Apple 选项
子集无此项——批次 Y 实测）。差分套件（逐字节 GNU 对照）本机不可跑
（无 GNU 参照——设计基线，参照缺失必须失败）——归 Linux CI。
