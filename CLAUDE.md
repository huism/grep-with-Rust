# grep-rs（Rust 重写 grep）

## 继续开发 grep

接到“继续开发”后先读 `GREP_PROMPT.md`、`docs/PROGRESS.md`、`docs/ROADMAP.md` 和 `docs/COMPATIBILITY.md`。
检查 Git 工作树，再复测检查点。保留用户改动。从未完成任务继续，先补测试，再实现并复测。
每个可验证步骤后更新检查点，记录下一条命令。未实测的平台保持待验证。完成一项后继续下一项。

## 项目概况

- 用 Rust 重写 grep，默认兼容目标：Linux 对齐 GNU grep 3.11，macOS 对齐 Apple `/usr/bin/grep`（待实测）。
- 二进制名 `grep-rs`；库层可注入读写器；CLI 层薄。
- 正则方案：BRE/ERE 走 libc 的 POSIX `regcomp/regexec`（支持反向引用与最左最长），`-F` 纯 Rust；`-P` 暂未实现（明确报错，见路线图 M4-T1）。
- 参照程序：Linux 用 `/usr/bin/grep`（本机 PATH 上的 `grep` 是 ugrep，禁止当基线）。

## 常用命令（仓库根目录）

```sh
cargo build --locked                 # 调试构建
cargo test --locked --workspace      # 单元 + CLI 集成测试（不依赖系统 grep）
cargo test --locked --test differential  # 差分测试（需要 GNU grep 参照，见下）
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
python3 tools/verify_fixtures.py     # 在参照 grep 上复核 18 个固定夹具
```

差分测试参照程序定位：环境变量 `GREP_RS_REF_GREP`（绝对路径）或自动探测
`/usr/bin/grep`、`/bin/grep`，并校验 `--version` 含 "GNU grep"。
找不到参照时差分测试必须失败（CI 中参照恒存在）。

## 安全边界

- 未获用户授权：不提交、不推送、不发布、不改仓库权限、不安装全局软件；保留本地修改。
- 不覆盖系统 grep、不改全局 PATH。
- 测试只用隔离临时目录与合成数据；不扫描真实敏感目录、不读真实设备。
- 生产代码不得调用外部 grep、不得 shell 搜索、不得按夹具硬编码答案。