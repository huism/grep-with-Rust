//! 二进制文件检测（M3-T3）：窗口预扫描与首读回放。
//!
//! GNU grep 3.11 实测模型（探测证据与完整规则集见 docs/COMPATIBILITY.md
//! 「二进制检测实测语义基线」）：
//!
//! - **R1 窗口**：输入的首次单读（至多 [`WINDOW`] 字节）内含 NUL → 全文件
//!   二进制（追溯性：NUL 之前的行也被抑制，X20/P24 实测）。窗口边界实测
//!   恰为 98304 字节：NUL@98303 → 二进制（B2-98303/X20），NUL@98304 →
//!   非追溯（B-98304/X19）。
//! - **单读语义**如实复现 GNU 的短读行为：文件通常读满窗口；管道得到
//!   「读取时刻已可用」的字节（时序相关；GNU 同样表现——Z92 实测：stdin
//!   NUL@98300..98303 非追溯而文件追溯）。
//! - **R2 行级粘滞标志**在 runner 实现（含 NUL 的行 → 标志自该行起生效，
//!   X14/Z50 实测：标志后块/行的命中同样被抑制）。
//! - `-z`（记录以 NUL 分隔，记录恒不含 NUL）与 `-a`/`--binary-files=text`
//!   禁用检测（P45/Z71/Z12 实测）。

use std::io::{Read, Result};

/// 窗口预扫描字节数（GNU grep 3.11 文件实测边界：98304）。
///
/// 其他 GNU 版本是否同值未验证（登记于 COMPATIBILITY D12）；macOS 基线
/// （Apple grep）行为不同，保持 VERIFY。
pub const WINDOW: usize = 98_304;

/// Apple grep 检测窗口（批次 AA-3）：`MAXBUFSIZ = 32*1024`（file.c
/// grep_open L351-358——open 时一次性首读 ≤32768 内 memchr NUL）。
/// probe-aa3 实测边界：NUL@32767 → 检测（消息）；NUL@32768 → 不检测
/// （文本处理、行发出）。与 GNU 的 [`WINDOW`] 不同值；仅 Apple 使用。
#[cfg(target_vendor = "apple")]
pub const APPLE_WINDOW: usize = 32_768;

/// 首读回放包装：先回放窗口预扫描读到的字节，再读底层输入的其余部分。
///
/// 预扫描（[`crate::runner`] 内联实现）只消费首读字节；本类型保证记录
/// 读取层看到完整输入流。
pub struct PeekStream<R> {
    /// 窗口预扫描读到的字节
    pub front: Vec<u8>,
    /// 当前回放位置
    pub pos: usize,
    /// 底层输入
    pub rest: R,
}

impl<R: Read> Read for PeekStream<R> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        if self.pos < self.front.len() {
            let avail = self.front.len() - self.pos;
            let n = avail.min(buf.len());
            buf[..n].copy_from_slice(&self.front[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        } else {
            self.rest.read(buf)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn peek_stream_replays_front_then_rest() {
        let mut p = PeekStream {
            front: b"abc".to_vec(),
            pos: 0,
            rest: Cursor::new(b"def"),
        };
        let mut buf = [0u8; 16];
        let n = p.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"abc");
        let n = p.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"def");
        assert_eq!(p.read(&mut buf).unwrap(), 0);
    }

    #[test]
    fn peek_stream_partial_reads_and_boundary() {
        let mut p = PeekStream {
            front: b"hello".to_vec(),
            pos: 0,
            rest: Cursor::new(b"world"),
        };
        let mut buf = [0u8; 4];
        assert_eq!(p.read(&mut buf).unwrap(), 4);
        assert_eq!(&buf[..4], b"hell");
        // front 仅剩 1 字节 → 短读
        assert_eq!(p.read(&mut buf).unwrap(), 1);
        assert_eq!(&buf[..1], b"o");
        // 回放完后透传底层
        let mut all = Vec::new();
        p.read_to_end(&mut all).unwrap();
        assert_eq!(all, b"world");
    }

    #[test]
    fn peek_stream_empty_front() {
        let mut p = PeekStream {
            front: Vec::new(),
            pos: 0,
            rest: Cursor::new(b"xyz"),
        };
        let mut buf = [0u8; 8];
        let n = p.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"xyz");
    }

    #[test]
    fn window_constant_is_probed_boundary() {
        // 探测登记：NUL@98303 → 二进制；NUL@98304 → 非追溯（文件实测）。
        assert_eq!(WINDOW, 98_304);
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn apple_window_constant_is_probed_boundary() {
        // probe-aa3 登记：NUL@32767 → 检测；NUL@32768 → 不检测（文件实测）。
        assert_eq!(APPLE_WINDOW, 32_768);
    }
}
