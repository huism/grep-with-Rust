# grep-with-Rust 已交付功能审查

审查日期为 2026-12-08，代码基线为 `4da65b4`。按 [任务进度](../PROGRESS.md) 的 F01–F06 审查，F05 的文件名前缀与 stdin 标签分开验证。参照程序为 WSL Debian 的 `/usr/bin/grep`（GNU grep 3.11）。本报告记录现状与建议，未修改实现。

本报告的缺陷描述与源码行号对应原审查基线。当前分支已修复这些问题，并实现了下文列为后续的参数；最新结果见[兼容验收报告](COMPATIBILITY.md)。

**建议先修普通搜索将结果追加回输入文件的问题。** 它会改写用户文件，却返回成功。其次是会读错输入、返回错误状态或在管道上一直等待的问题。常用的文本匹配、行号、反选和计数已有良好基础。

## 修复后复验（2026-12-08）

问题 1–8 已在本次工作树中修复。下文保留审查时的现象与 GNU 3.11 的预期结果，供回归时查阅。修复前，新增的 10 个 CLI 回归测试全部失败。修复后，17 个原有 CLI 测试、这 10 个回归测试、1 个读取中途失败的单元测试均通过。文末 480 组对照从 **15 组差异降为 0 组**，按字节比较 stdout、stderr，并检查退出状态。

新增的 [CLI 回归测试](../tests/review.rs) 覆盖同文件及硬链接、原始路径与标签字节、反选空模式、文件列表顺序、开放管道、重复 stdin、目录与缺失文件，以及 stdout/stderr 失败和 SIGPIPE。临时文件按用例隔离，测试不会改写项目数据。单独复跑可使用 `cargo test --offline --test review`；完整复验使用 `cargo test --offline`、`cargo fmt --check` 和 `cargo clippy --offline --all-targets -- -D warnings`。本次运行平台为 WSL Debian；后续功能不计入本轮修复。

## 逐项结果

| 已交付功能 | 本次确认的行为 | 不足或错误 |
| --- | --- | --- |
| F01 普通文本、`-F`、stdin 与多文件 | 字面元字符、换行分隔模式、空模式、空输入、文件与 stdin 混用、末行无换行均有通过用例。普通搜索中，一个文件命中、一个缺失，两种顺序均处理有效文件并返回 2。 | 普通输出可写回输入文件（1）；部分路径被误认作 stdin（2）。 |
| F02 `-n` 原始行号 | `-nH` 正确输出文件名与原始行号，保留 CRLF 的 CR，给无换行末行补换行。已有多文件和 `-vnF` 对照测试。 | 已测文本场景未发现独立的行号错误。文件名前缀受问题 5 影响。 |
| F03 `-v` 反向选行 | 常规反选、重复 `-v`、空输入、与 `-n/-c/-F` 组合的基本行为与基准一致。 | 单个空模式的 GNU 快速退出影响是否打开文件及最终退出码（3）。 |
| F04 `-c` 按输入计数 | 同行多次命中只计一行；多输入分别计数；`-cvn` 按反选结果计数，`-lc/-Lc` 在 GNU 模式正常抑制计数。普通无匹配打印 `0` 并返回 1。 | 单个空模式配合 `-v` 时多打印零（3）；读取目录时少打印零（7）。 |
| F05 `-H/-h` 文件名前缀 | 单输入强制显示、多输入默认显示、强制隐藏、`-hH/-Hh` 最后指定者生效；`-h` 不会抑制 `-l` 的文件名列表。 | 非 UTF-8 路径不能按原字节输出（5）。 |
| F05 `--label` 标准输入标签 | `--label=NAME` 和分开的 `--label NAME` 均有效，重复指定时最后一个值生效；空标签可用，标签不会替换普通文件的名称。 | 非 UTF-8 标签被替换（5）；现有测试对带空格参数的注释容易误导。 |
| F06 `-l/-L` 文件列表 | 单独使用时按选中行决定列名，`-l` 在首次命中后停止当前输入。`-L` 无匹配时列名并返回 1，有匹配时不列名并返回 0。 | 混用列表选项时输出错误（4）；`-L` 等待不必要的 EOF，`-l` 重复 stdin 时可能多列名字（6）；读错误丢失列表结果（7）。 |

**验证范围。** Rust 1.100.1 下，`cargo build --offline`、17 个 CLI 集成测试、`cargo fmt --check` 和 `cargo clippy --offline --all-targets -- -D warnings` 均通过。另在 `LC_ALL=C` 下比较了 480 组命令的 stdout 字节、stderr 字节和退出状态，465 组全部相同。9 组差异来自 `-l/-lc/-lcv` 搭配两次 stdin，6 组来自 `-cv` 搭配单个空模式。下列重定向、坏路径、开着写端的管道等用例是额外的定向检查，未计入 480 组。

### GNU grep 验收约定

以下以 Debian 的 `/usr/bin/grep` 3.11 为实现目标。随包手册（`info grep` 的 `Exit Status` 节）定义一般退出规则：有选中行返回 **0**，无选中行返回 **1**，发生错误通常返回 **2**。`-v` 会改变哪些行被选中。文件名、计数等输出的有无不能用来推导退出码。以下各项的具体字节、诊断与预读行为均用本机二进制验证；特别是问题 3 和 6，应当作为 3.11 的兼容用例。

在 Bash 的临时目录中准备下列输入。表中的 `grep` 指系统程序，诊断省略可执行文件路径前缀时只比较正文。输出列用 `\n` 表示一个换行字节，用 `∅` 表示零字节。除特别说明外，成功与无匹配用例的 stderr 均为空。每个追加写用例都要单独还原输入。

```bash
export LC_ALL=C
unset POSIXLY_CORRECT
cd "$(mktemp -d)" || exit 1
printf 'hit\n' > a
printf 'miss\n' > b
printf 'file hit\n' > ./-
mkdir d
ln a alias  # 与 a 是同一个普通文件
# absent 不存在
```

## 已复现的问题与修复验收

下文的 `rgrep` 指本项目构建的 `target/debug/rgrep`。同文件写入的复现只应使用一次性小文件。下列编号对应上表。

### 1. 高优先级 · 普通搜索可以改写正在读取的文件

`src/lib.rs:56–71` 只打开输入，没有检查 stdout 的目标。临时文件 `f` 仅含一行 `hit` 时，执行 `rgrep hit f >> f` 后变成两行，返回 **0**；GNU 保留一行、给出诊断并返回 **2**。文件较大时还存在边读边追加的风险。

在普通行输出前，对已打开的输入和 stdout 检查文件类型、设备号和 inode。验收应覆盖同一路径、硬链接及不同文件，并同时断言文件内容和退出码。不要一概禁止重定向到同文件，实测 GNU 在这个例子中允许 `-c` 追加计数、`-l` 追加文件名。

**GNU 验收标准。** 下表中的 stdout 都以追加方式打开；即使模式不匹配，普通行输出模式也会先检查同文件冲突。每行独立执行，初始 `a` 都是 `hit\n`。

| 命令 | 执行后 `a` 的字节 | stderr 正文 | 退出 |
| --- | --- | --- | ---: |
| `grep hit a >> a` | `hit\n` | `a: input file is also the output` | 2 |
| `grep none alias >> a` | `hit\n` | `alias: input file is also the output` | 2 |
| `grep -c hit a >> a` | `hit\n1\n` | ∅ | 0 |
| `grep -l hit a >> a` | `hit\na\n` | ∅ | 0 |
| `grep -L none a >> a` | `hit\na\n` | ∅ | 1 |
| `grep hit a - >> a`，stdin 为 `hit\n` | `hit\n(standard input):hit\n` | `a: input file is also the output` | 2 |

最后一例说明应跳过冲突的操作数，并处理后续输入。若后续输入命中，已有错误仍使最终状态为 2。

### 2. `-` 的判断会把其他路径当成标准输入

`src/lib.rs:57` 和 `src/searcher.rs:97–106` 使用 `Path` 相等性，尾随斜杠或 `/.` 会被规范化。当前目录有一个名为 `-` 的普通文件时，执行 `printf 'hit\n' | rgrep -- hit -/` 会读 stdin 并返回 **0**；GNU 尝试打开 `-/`，报告它不是目录并返回 **2**。

在参数层只将原始字节恰好为 `-` 的操作数标记为标准输入，让打开输入和选择显示名称共用这个判断。加入 `-`、`./-`、`-/`、`-/.` 四例，给 stdin 与文件设置不同内容以验证实际来源。

**GNU 验收标准。** 给 stdin 送入 `stdin hit\n`，依次运行 `grep -H -- hit OPERAND`。`--` 结束选项解析，只有原始操作数恰好为 `-` 才读取 stdin。

| OPERAND | stdout | stderr 正文 | 退出 |
| --- | --- | --- | ---: |
| `-` | `(standard input):stdin hit\n` | ∅ | 0 |
| `./-` | `./-:file hit\n` | ∅ | 0 |
| `-/` | ∅ | `-/: Not a directory` | 2 |
| `-/.` | ∅ | `-/.: Not a directory` | 2 |

### 3. 单个空模式配合反选会多输出，甚至改变退出码

`src/lib.rs:14–18` 在搜索前总会遍历输入，`src/searcher.rs:58–63` 在计数模式总会输出计数。`printf 'x\n' | rgrep -vc ''` 输出 `0` 并返回 **1**，GNU 3.11 无输出并返回 **1**。若指定缺失文件，`rgrep -v '' absent` 报错并返回 **2**，GNU 直接返回 **1**，stderr 为空。

按实际模式和输出模式处理这个 GNU 3.11 特例。验收时保留反例：`-vL ''` 仍需列出无选中行的文件，`-Fvc $'x\n'` 在可读文件上仍应打印零。不要把所有“包含空分支”的模式统一短路。

**GNU 3.11 验收标准。** 参数 `''` 是一个零字节的模式参数；Bash 的 `$'x\n'` 则传入两个字节。两者都可能使所有行在反选后被排除，但处理输入文件和输出计数的行为不同。

| 命令 | stdout | stderr 正文 | 退出 |
| --- | --- | --- | ---: |
| `grep -vc '' a` | ∅ | ∅ | 1 |
| `grep -v '' absent` 或 `grep -vl '' absent` | ∅ | ∅ | 1 |
| `grep -vL '' a b` | `a\nb\n` | ∅ | 1 |
| `grep -vL '' absent` | ∅ | `absent: No such file or directory` | 2 |
| `grep -Fvc $'x\n' a` | `0\n` | ∅ | 1 |

### 4. `-l` 和 `-L` 同时出现时会列出错误的文件

`src/args.rs:99–102,112–113` 独立置位两个标志，`src/searcher.rs:65–66` 随后接受任一条件。设 `a` 命中、`b` 不命中，`rgrep -lL hit a b` 列出 `a` 和 `b`，GNU 只列 `b`；长选项反序时 GNU 只列 `a`。这组命令退出码都是 **0**，只检查状态会漏掉错误。

用一个枚举表示“不列名、列有选中行的文件、列无选中行的文件”，长短选项都覆盖前值。测试 `-lL`、`-Ll`、分开的长短选项及与 `-c` 的组合，逐字节断言 stdout。

**GNU 验收标准。** 最后指定的 `-l` 或 `-L` 决定列出哪类输入；两种列表模式都抑制 `-c` 的计数。整个命令的状态仍由所有输入是否有选中行及是否发生错误决定。

| 命令 | stdout | 退出 |
| --- | --- | ---: |
| `grep -lL hit a b` 或 `grep -lLc hit a b` | `b\n` | 0 |
| `grep -Ll hit a b` 或 `grep --files-without-match --files-with-matches -c hit a b` | `a\n` | 0 |
| `grep -L hit a` | ∅ | 0 |
| `grep -L hit b` | `b\n` | 1 |

### 5. 非 UTF-8 文件名和标签在输出中失真

`src/searcher.rs:97–106` 先调用 `to_string_lossy()`。在 `LC_ALL=C` 下，`-l` 输出文件名或 `--label` 配合 `-H` 输出标签时，原字节 `FF` 都变成 `EF BF BD`。GNU 保留 `FF`；脚本按 rgrep 列出的名字重新打开文件可能失败。

保存 `OsStr/OsString`，在 Unix 输出边界使用 `as_bytes()` 与 `write_all`。对真实文件名和标签分别构造包含 `FF` 的参数，验证 `-H`、`-Hc` 和文件列表的原始输出字节。用于展示给人的诊断可单独设计。

**GNU 字节验收标准。** 用 Bash 的 `p=$'p\xff'` 设置变量，再执行 `printf 'hit\n' > "$p"`。文件名是十六进制 `70 ff`。以下各例 stderr 都为空，stdout 用十六进制表示，可直接与 Rust 测试中的 `Vec<u8>` 比较。

| 命令 | stdout 字节 | 退出 |
| --- | --- | ---: |
| `grep -H hit "$p"` | `70 ff 3a 68 69 74 0a` | 0 |
| `grep -Hc hit "$p"` | `70 ff 3a 31 0a` | 0 |
| `grep -l hit "$p"` | `70 ff 0a` | 0 |
| `grep -L none "$p"` | `70 ff 0a` | 1 |

若改从 stdin 输入 `hit\n`，运行 `grep --label="$p" -H hit`、`-Hc hit` 或 `-l hit`，结果分别与上表前三行完全一致。

### 6. 文件列表在开放管道和重复 stdin 上读取行为不一致

- **`-L` 会一直等写端关闭。** `src/searcher.rs:39–44` 在命中后继续读。往管道送入一行 `hit` 与足够多的后续文本并保持写端打开，GNU 在 1 秒内返回 **0**，rgrep 在观察窗口内仍等待，关闭写端后才结束。在 GNU 模式首次选中行后即可结束当前输入，随后继续处理其他文件。保留 BSD 分支独立验证。
- **`-l` 可能重复列出标准输入。** 对短管道执行 `printf 'hit\nx\n\nhit' | rgrep -l hit - -`，rgrep 输出两次 `(standard input)`，GNU 3.11 输出一次，两者均返回 **0**。`src/lib.rs:17–28,56–61` 再次取得共享的 stdin，Rust 缓冲区保留的未消费字节参与了第二次搜索。建议用短管道、跨缓冲区的长输入及可寻址的重定向文件分别对照读位置，再调整读取器生命周期或预读处理。不要无条件忽略第二个 `-`。

**GNU 验收标准。** 对单个 stdin，生产者先发送完整行并刷新管道，保持写端打开。测试应观察 grep 子进程是否已经结束；给测试设置超时即可，无需把某个毫秒数写进产品行为。

| 输入与观察时机 | `grep -l hit` | `grep -L hit` |
| --- | --- | --- |
| 已发送 `hit\n`，未到 EOF | 立即列出 `(standard input)\n`，返回 0 | 不输出，返回 0 |
| 仅发送 `miss\n`，写端仍开着 | 等待后续行 | 等待后续行 |
| 只发送 `miss\n` 后关闭写端 | 不输出，返回 1 | 列出 `(standard input)\n`，返回 1 |

**重复 stdin 的验收夹具。** 两个 `-` 按顺序共享同一个输入位置。使用下表给出的完整字节，分别用管道送入和用普通文件重定向送入。这两种输入方式在本机得到了相同结果，stderr 均为空。表中“列一次”表示一整行 `(standard input)\n`。

| 输入字节（Python 表达式） | `grep -l hit - -` | `grep -L hit - -` |
| --- | --- | --- |
| `b'hit\nx\n\nhit'` | 列一次，返回 0 | 列一次，返回 0 |
| `b'hit\n' + b'x\n' * 524288 + b'hit\n'` | 列两次，返回 0 | 不输出，返回 0 |

短输入在第一次搜索时已被预读，第二次到达 EOF；长输入的末次命中留给第二次搜索。不应从这两个夹具推导一个固定的读取块大小。

### 7. 读取失败时，计数与列名的结尾处理被跳过

`src/searcher.rs:23` 的 `?` 在读错误时跳过汇总，`src/lib.rs:30–33` 直接进入下一输入。对目录 `.`，`rgrep -c hit .` 和 `rgrep -L hit .` 的 stdout 都为空；GNU 分别输出 `0` 和 `.`，双方均报告目录错误并返回 **2**。对根本打不开的缺失文件，双方都没有上述输出。

分别表示打开失败、读取失败与输出失败。可用包含“已选行数、是否命中、读取错误”的结果在已打开的输入上完成适当汇总，同时保留退出码 2。用目录和缺失文件各测一次，再接有效文件验证后续搜索。

**GNU 验收标准。** 打开目录后读取失败，与打开不存在的路径失败有不同的 stdout。两者均向 stderr 诊断，并继续处理下一输入。下表每条命令的退出码都是 **2**，即使后续的 `a` 含选中行。

| 命令 | stdout | stderr 正文 |
| --- | --- | --- |
| `grep -c hit d` | `0\n` | `d: Is a directory` |
| `grep -L hit d` | `d\n` | `d: Is a directory` |
| `grep -c hit d a` | `d:0\na:1\n` | `d: Is a directory` |
| `grep -L hit d a` | `d\n` | `d: Is a directory` |
| `grep -l hit d a` | `a\n` | `d: Is a directory` |
| `grep -c hit absent a` | `a:1\n` | `absent: No such file or directory` |
| `grep -L hit absent a` | ∅ | `absent: No such file or directory` |

### 8. 输出或诊断写入失败时的状态不完全兼容

| 复现条件 | rgrep | GNU grep 3.11 | 优化与验收 |
| --- | --- | --- | --- |
| 正常匹配，stdout 写入 `/dev/full` | 返回 2，诊断把输入文件列为错误来源 | 返回 2，诊断指出写入错误 | `src/lib.rs:28–40` 区分输入、输出错误；持续无法写 stdout 时停止后续处理。 |
| 缺失文件，stderr 写入 `/dev/full` | `eprintln!` 触发 panic，返回 **101** | 返回 **2** | `src/lib.rs:21,31,39`、`src/main.rs:7` 统一处理诊断写入失败。验收时断言原始错误状态仍为 2。 |
| 匹配行写入读端已关闭的管道 | 返回 **2**，打印 Broken pipe | 由 **SIGPIPE** 终止，stderr 为空；Bash 中为 **141** | 在 Unix CLI 入口处理 SIGPIPE；用直接子进程断言终止信号，同时保留 `/dev/full` 的返回 2 用例。 |

**GNU 验收标准。** 用三个独立子进程检查三条路径，避免把管道最后一个程序的状态误当作 grep 的状态。

- `grep hit a > /dev/full` 返回 **2**，stderr 正文为 `write error: No space left on device`。输出设备未接受匹配行；诊断针对写入操作。
- `grep hit absent 2> /dev/full` 返回 **2**，stdout 为空。stderr 的目的地无法接收字节，测试只能断言退出状态和 stdout。
- 让父进程先关闭管道的所有读端，再把子进程的 stdout 接到写端，运行 `grep hit a`。在默认信号处置下，stderr 为空，子进程由 **SIGPIPE（13）** 终止。Rust 的 Unix 测试应断言 `status.signal() == Some(13)`、`status.code() == None`。Bash 表示该终止状态的数值是 **141**；显式返回 141 不会满足子进程信号断言。

## 测试和性能改进

1. **先补行为回归。** 将问题 1–8 的复现纳入 `tests/cli.rs`，每个用例按需断言 stdout、stderr、退出码或终止信号。仅在一次性文件上测试同文件追加；开放管道测试需带超时和子进程清理。`tests/cli.rs:247–248` 可改为传入 `["--label", "God", "-H", "x"]` 的真正测试，带空格的单个参数与 shell 拆成的两个参数含义不同。
2. **让对照测试可复现。** 测试子进程显式设 `LC_ALL=C`，并清除 `POSIXLY_CORRECT`，防止本地化诊断与选项位置规则改变结果。当前 `tests/cli.rs:9–19` 先写完 stdin 才读取输出；扩展大输入或提前退出用例前，改为并发喂入与回收输出，正确处理子进程提前结束时的 BrokenPipe。
3. **度量后再优化匹配。** `src/searcher.rs:15,28–30` 为每个文件重新拆分模式，每行对每个非空模式做滑动窗口比较。先把拆分移到文件循环外；再用长行、大量模式和大量小文件做 release 基准，记录耗时和内存，按数据决定是否引入专用多模式匹配。此次未做性能测量。
4. **明确支持边界。** 本版只交付普通文本和固定字符串。含 NUL 的输入可触发 GNU 的二进制文件提示，本版会输出匹配行原始字节。GNU 长选项缩写（如 `--fixed`）尚未兼容。当前工作树的 `-q` 返回 2（不支持），上次审查的未提交实现已不在这份基线中。以上项目及完整正则语义宜列为后续功能。macOS BSD 未运行，勿将 Debian 的对照结果作为 BSD 验收结论。

### 后续功能的 GNU 参考行为

这些用例用于将来扩展支持范围，单独列出以便与上面的已交付功能区分。

| 功能与输入 | GNU grep 3.11 的可观察结果 |
| --- | --- |
| 静默搜索 `grep -q hit absent a` | stdout 为空，报告 `absent` 缺失；随后命中，最终返回 0。 |
| `grep -q hit a absent` | stdout、stderr 均为空。首个文件已命中，后续文件不再打开，返回 0。 |
| `grep -q hit absent b` | stdout 为空，报告 `absent` 缺失；无选中行，错误使最终状态为 2。 |
| 将字节 `hit\x00x\n` 送入 `grep -F hit` | stdout 为空，stderr 正文为 `(standard input): binary file matches`，返回 0。 |
| 将文本 `[x]\n` 送入 `grep --fixed '[x]'` | stdout 为 `[x]\n`，stderr 为空，返回 0。缩写 `--fi` 在此版本有歧义，会报告可能的选项并返回 2。 |

## 复跑 480 组普通文本对照

从 Debian 项目根目录执行 `cargo build --offline`，再运行以下脚本。它只在自动清理的临时目录里创建输入，用同一个进程名调用两个实现。输出为 `(总数, 差异数)`，审查时为 `(480, 15)`，修复后为 `(480, 0)`。

```bash
python3 - <<'PY'
import itertools, os, pathlib, subprocess, tempfile

rgrep = os.path.abspath("target/debug/rgrep")
env = dict(os.environ, LC_ALL="C")
env.pop("POSIXLY_CORRECT", None)
flags = ["", "n", "v", "c", "H", "h", "l", "L", "nv", "cv",
         "cn", "Hn", "hH", "Hh", "lc", "Lc", "Lcv", "lcv", "F", "vnF"]
patterns = ["hit", "none", "", "hit\nnone"]
sources = [[], ["a"], ["a", "b"], ["-", "b"], ["a", "-", "b"], ["-", "-"]]
with tempfile.TemporaryDirectory() as cwd:
    pathlib.Path(cwd, "a").write_bytes(b"hit hit\r\nx\n\nhit")
    pathlib.Path(cwd, "b").write_bytes(b"x\n")
    total = different = 0
    for flag, pat, files in itertools.product(flags, patterns, sources):
        args = ["rgrep"] + (["-" + flag] if flag else []) + [pat] + files
        def run(exe):
            p = subprocess.run(args, executable=exe, cwd=cwd, env=env,
                               input=b"hit\nx\n\nhit", capture_output=True, timeout=3)
            return p.returncode, p.stdout, p.stderr
        total += 1
        if run(rgrep) != run("/usr/bin/grep"):
            different += 1
            print(repr(args))
    print((total, different))
PY
```
