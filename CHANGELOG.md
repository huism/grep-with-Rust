# 变更日志（Changelog）

本文件格式基于 [Keep a Changelog](https://keepachangelog.com/)，版本号尽力
遵循语义化版本。项目处于开发阶段（0.1.0，未发布）；以下按里程碑汇总，
逐批次详细记录见 [docs/PROGRESS.md](docs/PROGRESS.md) 历史简记。

## [未发布] —— 0.1.0（开发中）

### 新增

- **M0 基线**：仓库骨架（`cc` 分支）、参照身份校验（GNU grep 3.11，md5
  固化）、进度文档三件套（PROGRESS/ROADMAP/COMPATIBILITY）、最小可运行
  CLI 与首批真实测试；FFI 方案（`native/posix.c` 垫片 + `build.rs` +
  libc，不用 regex crate 作主引擎）。
- **M1 核心搜索**：标准输入/文件/多模式/固定字符串/BRE/ERE/基本输出/退出
  码；完整 GNU getopt 兼容解析（排列/连写/缩写/冲突检测）；多输入模型与
  前缀规则；上下文状态机（分组分隔/文件边界/`-m` 交互）；`-q/-c/-l/-L`
  优先级与早停；退出码聚合。
- **M2 输出与控制**：前缀（`-H/-h/--label/-T/-Z`）、统计、上下文、提前结
  束、缓冲、错误优先级；`--color` 效果全组（SGR 序列、GREP_COLORS 语法
  镜像、legacy GREP_COLOR + 弃用警告、auto 三条件判定；pty 差分 harness）。
- **M3 平台与文件系统**：递归遍历（`-r/-R/-d/-D`、include/exclude 过滤、
  环检测）、符号链接语义、二进制检测（窗口 98304 实测）、非 UTF-8 诊断
  名字节精确化、模式 LF 拆分。macOS 已实测（2026-12-22 批次 Y，本机
  Apple Silicon）：Apple grep 参照基线固化（身份 BSD grep 2.6.0-FreeBSD、
  选项矩阵、系统 regex 平台事实）、18 夹具与 23 对齐点对照一致、平台
  分歧登记 D17（本方保持 GNU 模型）；对齐修复：垫片 REG_ENHANCED、
  空模式合成匹配、PCRE2 dlopen 平台候选、nl_langinfo CODESET 平台
  常量（Linux 路径零改动）。
- **M4 语义补齐**：locale 与 Unicode（`-iF` 折叠、`-w` 词构成、编码错误
  抑制/消息分层、上下文粘滞语义）；`-P` PCRE2（dlopen 系统库）；stage-1
  错误文案对齐（glibc regerror ≡ GNU bundled 表逐码一致）与 `-f` 来源
  前缀；ERE 花括号/操作符两阶段管线归一化（normalize_ere/normalize_bre）；
  D16 复核（断言量化族、多锚链模型、组内 es 段首形状处置；回退触发面与
  `-o` 分支首退化区间登记）；固定种子模糊测试基建 + 长记录差分用例
  （LR01–LR11）。
- **M5 验收（本机部分完成）**：M5-T1 CI 矩阵落地（4 原生 OS + 显式差分 +
  MSRV + actionlint + dependabot；已推送，首跑进行中）；M5-T2 文档组
  （README、man/grep-rs.1、CONTRIBUTING、SECURITY、CHANGELOG、
  THIRD-PARTY、文档示例入冒烟测试、D10 帮助复核）；M5-T3 供应链审计
  （cargo audit/deny 实测 rc=0 + deny.toml + CI supply-chain job）；
  M5-T4 性能报告（tools/bench.py 8 工作负载 + docs/PERFORMANCE.md）；
  M5-T5 恢复演练（仓库内模拟，如实记录）；M5-T6 候选构建
  （tools/make_candidate.py，授权前只生成候选）；§6 内存安全工具实测
  （Miri 纯 Rust 层 + ASAN 垫片边界）。
- 许可证：MIT（用户决定 2026-12-23——LICENSE 文件 + Cargo.toml
  `license` 字段；deny.toml 原 private.ignore 例外按到期条款撤销）。

### 已知差异（登记）

- 帮助/版本文本如实报告本项目身份，有意不冒充 GNU 全文（D10）。
- 完整差异登记（D1–D17）与病理边界：见
  [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md)。

### 待办

- macOS 余项收口：矩阵 VERIFY 行（UTF-8 locale 全组、遍历/SIGPIPE/
  `-T`/color 细节等）按需实测；M3-T7 `-Z` 解压实现决策（本批仅探测
  登记，D17）；D17 分歧追平决策待用户。man 渲染已验证（mandoc）。
- CI：批次 Y 修复（actionlint cd 根因 + macOS 源码修复 + brew
  pcre2 步骤）待推送后 run #4 验证；arm 两 job 失败日志待用户提供。
- 对外发布需独立授权（当前仅候选产物）。