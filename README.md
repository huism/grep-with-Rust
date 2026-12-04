# grep with Rust

**本项目仅学习Rust使用**

学习 `GNU grep` 命令功能特性，并用 Rust 从头实现命令行程序 `rgrep`，最终兼容 Debian 的`/usr/bin/grep`。

## 开发任务

类比实现Debian中`/usr/bin/grep`命令的所有参数功能特性。

[man grep](https://man7.org/linux/man-pages/man1/grep.1.html)

## 开发进度

- [x] 从标准输入或多个文件搜索普通文本（非正则文本）`-F`
- [ ] 显示匹配的原始行号 `-n`
- [ ] 显示未匹配的原始行号 `-vn`
- [ ] 统计匹配的行数 `-c`
- [ ] 显示/不显示匹配的文件名 `-H` `-h`
- [ ] ....

## 编译运行

```bash
cargo build
```

```bash
./target/debug/rgrep Rust tests/data/lines.txt tests/data/lines2.txt -

./target/debug/rgrep -F '[ok]' tests/data/lines.txt
```

## 单元测试

```bash
cargo test
```

