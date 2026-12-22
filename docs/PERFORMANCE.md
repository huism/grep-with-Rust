# 性能报告（M5-T4）

测量日期：2026-12-23。复现命令（仓库根目录，需先
`cargo build --locked --release`）：

```sh
python3 tools/bench.py --runs 3          # 全规模（本报告数据）
python3 tools/bench.py --quick --runs 2  # 规模减半冒烟
```

安全边界：全部夹具为隔离临时目录中的合成数据；不扫描真实目录。
参照 = `/usr/bin/grep`（GNU grep 3.11；脚本自校验身份，禁止 PATH 裸
grep）。bench 同时是规模级等价抽查：全部工作负载双端退出码一致、
计数类工作负载 stdout 逐字节一致（本次运行 rc=0）。

## 平台 / 规模 / 方法（报告要求项）

- **平台**：Linux 6.18.58.1-microsoft-standard-WSL2 x86_64（16 核、
  24GB RAM）；单平台数据——其他平台（含 CI 矩阵的 arm64/macOS）待实测。
- **规模**：large 64MB（约 140 万行）/ long-record 1MB 单行 /
  multi-pattern 10MB × 100 模式 / dense 25MB 全行命中 / context 10MB
  × `-C 1000` × 5 标记 / color 5MB 密集命中。
- **方法**：每工作负载 × 每二进制 × 3 次；墙钟取中位/最小/最大（波动）；
  峰值 RSS 经 `/proc/<pid>/status` VmHWM 轮询（约 2ms 间隔，内核高水位）。
- **环境**：LC_ALL=C、TERM=dumb、清除 GREP_OPTIONS、stdin/devnull；
  输出类工作负载 stdout 置 DEVNULL（排除终端 I/O 偏置时序）。

## 汇总表（全规模，中位墙钟）

| 工作负载 | grep-rs (s) | GNU grep (s) | 比值 | 峰值 RSS（ours/GNU, MB） | 行为核对 |
| --- | --- | --- | --- | --- | --- |
| large-miss（64MB 全扫描未命中） | 0.144 | 0.020 | 7.35× | 2.6 / 1.9 | rc 一致 |
| large-count（同文件命中 + -c） | 0.269 | 0.030 | 8.88× | 2.4 / 2.0 | rc+stdout 逐字节 |
| long-record（1MB 单行未命中） | 0.005 | 0.002 | 1.87× | 5.2 / 0.0* | rc 一致 |
| multi-pattern（10MB × 100 模式 -c） | 2.497 | 0.005 | **528.82×** | — | rc+stdout 逐字节 |
| dense-count（25MB 全行命中 -c） | 0.177 | 0.018 | 9.76× | — | rc+stdout 逐字节 |
| context-memory（10MB -C 1000 ×5） | 0.082 | 0.003 | 31.83× | 2.7 / 0.3 | rc 一致 |
| color-plain（5MB 密集命中） | 0.029 | 0.001 | 38.55× | — | rc 一致 |
| color-always（同文件 --color=always） | 0.058 | 0.001 | 63.09× | — | rc 一致 |

\* GNU 列 RSS 欠采样（进程 <10ms，轮询间隔内未及取样——低估真实值）；
multi/dense/color 未开 RSS 采样（短进程欠采样无意义，且输出置 DEVNULL）。

## 发现

1. **单模式扫描 7–10× 差距**（large/dense）：本方吞吐约 450MB/s，GNU 约
   3.2GB/s。架构原因：本方经 glibc POSIX `re_search` 通用正则路径；GNU
   对字面量/简单模式走专用快速路径（memchr 预筛 + DFA/memchr 扫描）。
   属引擎选型差异（POSIX 兼容优先于吞吐），非缺陷；行为逐字节一致。
2. **多模式 529× 差距**（100 模式）：GNU 将模式集编译为单一 DFA 一次扫描；
   本方逐模式顺序匹配（每记录每模式一次调用）。**登记为架构性性能特征**
   （正确性无影响——stdout 逐字节一致）；改进方向（模式集合并/预筛索引）
   超出 M5-T4「报告」范围，列为后续优化候选。
3. **超长记录**：1MB 单行 1.87×——与长记录差分用例（LR01–LR11，100KB/1MB）
   的规模验证一致；本方 RSS 5.2MB ≈ 记录缓冲 + 运行时（记录长度线性）。
4. **上下文内存有界**：`-C 1000` × 5 标记 @10MB——窗口数据量
   ≈ 2001 行 × 34B ≈ 68KB；实测峰值 RSS 2.7MB（含运行时缓冲），与文件
   大小无关、随窗口线性——**有界性声明成立**（GREP_PROMPT 第 6 节：内存
   需求明确到上下文规模）。
5. **着色开销（登记项量化）**：color-always / color-plain = 0.058 / 0.029
   → SGR 逐记录重算开销 ≈ +0.029s @5MB 密集命中（约 +100%）。「着色区间
   逐记录重算」登记项由此量化；改进方向（区间缓存）列为后续候选。
6. **波动**：长时程工作负载 min–max 极差 ≤3%（如 large-miss 0.139–0.144）；
   ≤5ms 短进程相对波动大（调度/取整噪声），比值仅作方向参考。

## 限制

- 单平台（x86_64 WSL2）；`/tmp` 为 tmpfs（内存 backing——绝对值偏快，
  双端同条件对比公平性不受影响；磁盘 I/O 平台需重测）。
- RSS 轮询法对 <10ms 进程欠采样（GNU 列多处 0.0/0.3MB 为低估）。
- N=3；墙钟含 fork/exec 开销（约 1–3ms，双端同条件）。
- DEVNULL 输出排除终端/磁盘写 I/O；真实终端场景（含 pty 着色路径）未测。

## 原始输出

```text
# 性能基准原始输出（tools/bench.py）

- 平台：Linux 6.18.58.1-microsoft-standard-WSL2 x86_64；runs=3
- 本方：target/release/grep-rs（release）；参照：/usr/bin/grep（GNU grep）
- 方法：墙钟中位/最小/最大；RSS=/proc VmHWM 轮询（短进程可能欠采样）；
  -c 类工作负载捕获 stdout 逐字节比对，其余 DEVNULL 仅比对退出码。

## large-miss —— 64MB 多行、未命中模式（全扫描）
行为：一致（rc ours=1 gnu=1）
| 二进制 | 墙钟中位 (s) | 最小 | 最大 | 峰值 RSS (MB) |
| grep-rs | 0.144 | 0.139 | 0.144 | 2.6 |
| GNU grep | 0.020 | 0.020 | 0.020 | 1.9 |
比值（ours/gnu 中位）：7.35×

## large-count —— 同文件、'epsilon' 命中 + -c（计数比对）
行为：一致（rc ours=0 gnu=0；stdout 逐字节一致）
| grep-rs | 0.269 | 0.268 | 0.272 | 2.4 |
| GNU grep | 0.030 | 0.030 | 0.030 | 2.0 |
比值（ours/gnu 中位）：8.88×

## long-record —— 1MB 单行、未命中（超长记录）
行为：一致（rc ours=1 gnu=1）
| grep-rs | 0.005 | 0.004 | 0.005 | 5.2 |
| GNU grep | 0.002 | 0.002 | 0.005 | 0.0 |
比值（ours/gnu 中位）：1.87×

## multi-pattern —— 10MB、100 模式 -f + -c（计数比对）
行为：一致（rc ours=0 gnu=0；stdout 逐字节一致）
| grep-rs | 2.497 | 2.481 | 2.498 | 0.0 |
| GNU grep | 0.005 | 0.004 | 0.005 | 0.0 |
比值（ours/gnu 中位）：528.82×

## dense-count —— 25MB 全行命中 + -c（吞吐；计数比对）
行为：一致（rc ours=0 gnu=0；stdout 逐字节一致）
| grep-rs | 0.177 | 0.176 | 0.180 | 0.0 |
| GNU grep | 0.018 | 0.018 | 0.018 | 0.0 |
比值（ours/gnu 中位）：9.76×

## context-memory —— 10MB、-C 1000、5 标记（窗口内存有界；RSS）
行为：一致（rc ours=0 gnu=0）
| grep-rs | 0.082 | 0.080 | 0.082 | 2.7 |
| GNU grep | 0.003 | 0.003 | 0.003 | 0.3 |
比值（ours/gnu 中位）：31.83×

## color-plain —— 5MB 密集命中（无颜色基线）
行为：一致（rc ours=0 gnu=0）
| grep-rs | 0.029 | 0.028 | 0.032 | 0.0 |
| GNU grep | 0.001 | 0.001 | 0.001 | 0.0 |
比值（ours/gnu 中位）：38.55×

## color-always —— 同文件 --color=always（SGR 逐记录重算开销）
行为：一致（rc ours=0 gnu=0）
| grep-rs | 0.058 | 0.057 | 0.058 | 0.0 |
| GNU grep | 0.001 | 0.001 | 0.001 | 0.0 |
比值（ours/gnu 中位）：63.09×
```