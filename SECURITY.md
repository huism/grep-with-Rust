# 安全策略（SECURITY）

## 支持版本与平台

本项目处于开发阶段（0.1.0，未发布、无正式发布线）。主要平台目标：
Linux（glibc）x86_64/arm64；macOS 代码可移植但行为待实测（相应矩阵条目
VERIFY）。不存在受支持的旧版本——安全修复随开发线进行。

## 威胁边界

- **不可信输入**：命令行参数（含 argv[0]）、正则模式、文件名/路径、文件
  内容、环境变量（GREP_COLORS/GREP_COLOR/LC_*/GREP_RS_* 等）、
  `-f`/`--exclude-from` 文件内容与 PR 代码，一律视为不可信输入。
- **测试数据边界**：测试只用隔离临时目录与合成数据；不扫描真实敏感目录、
  不读真实设备；FIFO 夹具用临时目录内合成 `mkfifo`。
- **输出边界**：保留程序应输出的原始字节；测试日志与探测记录转义控制
  字符，不把任意输入直接送入终端与 CI 日志。
- **资源边界**：计数/偏移/容量用受检运算；超大数值、巨大模式、无分隔符
  输入与极长行有专门用例（LR01–LR11：100KB/1MB 记录、CRLF、无尾换行）；
  正则展开有上界——RE_DUP_MAX 溢出走 too_big 错误路径，不把超限伪装成
  未命中；避免无限重试、递归爆栈与零宽死循环。

## 已知限制

详见 [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) 差异登记表（D1–D16）与
边界登记（累计清单）。要点：

- `-P` 依赖系统 `libpcre2-8`（dlopen；失败文案自定、不冒充 GNU）。
- 非 UTF-8 / 多字节 locale 路径为近似（单字节路径近似；GB18030 引用未
  安装待测）。
- readdir 竞态、非 UTF-8 argv[0] 前缀 lossy、树内字符设备需 root 等按
  平台/病理边界登记。
- GNU 侧病理行为（`-o` 零宽区间、大区间展开缓慢等）登记为差异而非修复
  （参照行为，不复制）。

## 披露与修复流程

本仓库当前为本地/私有仓库、**未配置公开远程**——不存在可验证的外部联络
渠道（按约定不虚构邮箱）。若将来建立远程，此处更新为平台的私密漏洞报告
流程（如 GitHub private vulnerability reporting），并仅保留可验证渠道。

修复流程（最小失败转回归）：差分/模糊失败 panic 携带完整复现上下文
（seed/idx/pattern/record/args）；修复后复跑全套件与门禁（fmt / clippy
`-D warnings` / release 构建 / fixtures 18 例 / 模糊多种子扫），平台相关
结论记入 PROGRESS 检查点；未实测平台保持待验证，不以降低断言强度的方式
通过。

## 供应链

- dependabot：cargo + github-actions 每周更新（仅产生 PR，不自动合并；
  合并前本地测试 + 差分复核）。
- Actions 固定到核实来源的完整 commit SHA 并旁注版本；actionlint 按官方
  release sha256 校验后安装；工作流顶层 `permissions: contents: read`
  （最小权限）；禁止占位 SHA / 永远成功的脚本。
- `cargo audit` / `cargo deny`（RustSec 公告、来源、许可、禁用依赖）：
  已落地（M5-T3）——本地实测均 rc=0（audit：1683 条公告 × 5 依赖无命中；
  deny：advisories/bans/licenses/sources 全 ok，配置 `deny.toml` 最小
  白名单；自有 crate 许可证已定为 MIT（2026-12-23——原
  private.ignore 例外按到期条款撤销，恢复全量检查）；CI `supply-chain` job 随
  PR/push 与每周定时运行（公告库更新后审计）。
- 夹具、进度记录与上传产物中不放凭据、用户数据、完整环境变量或私有路径。