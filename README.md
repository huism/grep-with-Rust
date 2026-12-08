# grep with Rust

**本项目仅学习Rust使用**

学习 `GNU grep` 命令功能特性，并用 Rust 从头实现命令行程序 `rgrep`，最终兼容 Debian 的`/usr/bin/grep`。

## 开发任务

类比实现Debian中`/usr/bin/grep`命令的所有参数功能特性。

### 实现功能参照

[man grep](https://man7.org/linux/man-pages/man1/grep.1.html)

[GNU grep 与 macOS BSD grep 参数行为对照表](./docs/FUNCTIONS.md)

## 开发进度

[任务进度详情](./PROGRESS.md)

- [x] 从标准输入或多个文件搜索普通文本（非正则文本）`-F`
- [x] 显示匹配的原始行号 `-n` `--line-number`
- [x] 支持反向选行 `v` `--invert-match`
- [x] 统计匹配的行数 `-c`
- [x] 显示/不显示匹配的文件名 `-H/--with-filename` `-h/--no-filename`
- [x] 自定义标准输入的标签 `--label=LABEL`
- [x] 列出匹配行/不匹配行的输入 `-L/--files-without-match` `-l/--files-with-matches`
- [ ] ....

## 代码结构

[怎样在 rgrep 中添加选项](docs/ARCHITECTURE.md) 以文件列表模式为例，说明各模块的职责、选项组合的处理位置和回归测试方法。

## 静态检查

```bash
cargo fmt --check
cargo clippy --offline --all-targets -- -D warnings
```

## 编译运行

```bash
cargo build
```

```bash
./target/debug/rgrep Rust tests/data/lines.txt tests/data/lines2.txt -

./target/debug/rgrep -nF '[ok]' tests/data/lines.txt
```

## 单元测试

```bash
cargo test
# 栈跟踪测试
RUST_BACKTRACE=1 cargo test
```

## 阅读历史

在项目根目录执行 `git log --oneline --reverse`，按主题中的任务号定位提交，用`git show <提交号>`阅读当时的代码和文档。