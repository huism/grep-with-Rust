//! 记录读取器：把字节流按分隔符切成记录，保留原始字节与位置元数据。
//!
//! 设计要点（GREP_PROMPT 第 4 节）：
//! - 不用 `String::from_utf8_lossy` / `.lines()`：记录保留原始字节，
//!   CRLF 的 `\r` 留在记录内（GNU 实测：`x$` 不匹配 `x\r` 行，`$` 锚定
//!   在 `\r` 之后），末行无换行仍产出一条未终止记录（T16）。
//! - 记录内容不含分隔符；元数据给出 0 起始流偏移与是否带终止符。
//! - 复用缓冲：调用方传入 `&mut Vec<u8>`，稳定后每记录零分配。
//! - 分块读取：短读/大块读不改变可观察结果（单元测试验证分块不变性）。

use std::io::{Read, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Separator {
    /// `\n` 分隔（默认行模式）。
    Line,
    /// `\0` 分隔（`-z`）。GNU 实测 T14：分隔符不出现在记录内。
    Nul,
}

impl Separator {
    pub fn byte(self) -> u8 {
        match self {
            Separator::Line => b'\n',
            Separator::Nul => b'\0',
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RecordMeta {
    /// 1 起始的记录序号。
    pub line_no: u64,
    /// 记录起始字节在流中的 0 起始偏移（`-b` 用）。
    pub offset: u64,
    /// 记录后是否跟随分隔符（末行无换行为 false）。
    pub terminated: bool,
}

pub struct RecordReader<R> {
    reader: R,
    sep: u8,
    /// 未消费数据；`buf[0]` 是下一个待处理字节。
    buf: Vec<u8>,
    /// `buf[..scanned]` 已确认不含分隔符（避免对超长无分隔符记录 O(n²) 重扫）。
    scanned: usize,
    line_no: u64,
    /// `buf[0]` 对应的流偏移。
    offset: u64,
    eof: bool,
}

impl<R: Read> RecordReader<R> {
    pub fn new(reader: R, sep: Separator) -> Self {
        Self {
            reader,
            sep: sep.byte(),
            buf: Vec::new(),
            scanned: 0,
            line_no: 0,
            offset: 0,
            eof: false,
        }
    }

    /// 读取下一条记录：`Ok(true)` 时记录写入 `out`、元数据写入 `meta`；
    /// `Ok(false)` 表示流结束（无更多记录）。
    ///
    /// 规则（与 GNU 3.11 实测一致）：
    /// - 每个分隔符终止一条记录；分隔符本身不入记录。
    /// - 流以分隔符结尾时，不再产出额外的空记录。
    /// - 流非空且不以分隔符结尾时，最后产出一条 `terminated=false` 记录。
    /// - 空流产出零条记录；单个 `\n` 产出一条空记录（terminated=true）。
    pub fn read_record(&mut self, out: &mut Vec<u8>, meta: &mut RecordMeta) -> Result<bool> {
        out.clear();
        loop {
            // 1) 在未消费区域找分隔符
            if let Some(rel) = self.buf[self.scanned..].iter().position(|&b| b == self.sep) {
                let i = self.scanned + rel;
                out.extend_from_slice(&self.buf[..i]);
                let consumed = i + 1;
                let rec_offset = self.offset;
                self.buf.drain(..consumed);
                self.scanned = 0;
                self.offset += consumed as u64;
                self.line_no += 1;
                *meta = RecordMeta {
                    line_no: self.line_no,
                    offset: rec_offset,
                    terminated: true,
                };
                return Ok(true);
            }
            // 2) 底层已 EOF：剩余字节（若有）是未终止的末记录
            if self.eof {
                if self.buf.is_empty() {
                    return Ok(false);
                }
                // swap 而非拷贝：复用双方缓冲容量
                std::mem::swap(out, &mut self.buf);
                let rec_offset = self.offset;
                self.offset += out.len() as u64;
                self.scanned = 0;
                self.line_no += 1;
                *meta = RecordMeta {
                    line_no: self.line_no,
                    offset: rec_offset,
                    terminated: false,
                };
                return Ok(true);
            }
            // 3) 追加容量并读取一块（倍增增长，容纳超长记录）
            let want = self.buf.len().saturating_mul(2).max(8192) - self.buf.len();
            let base = self.buf.len();
            self.buf.resize(base + want, 0);
            match self.reader.read(&mut self.buf[base..]) {
                Ok(0) => {
                    self.eof = true;
                    self.buf.truncate(base);
                }
                Ok(n) => {
                    self.buf.truncate(base + n);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// 读取全部记录（内容, 元数据）。
    fn all_records(data: &[u8], sep: Separator) -> Vec<(Vec<u8>, RecordMeta)> {
        let mut r = RecordReader::new(Cursor::new(data), sep);
        let mut out = Vec::new();
        let mut buf = Vec::new();
        let mut meta = RecordMeta::default();
        loop {
            buf.clear();
            match r.read_record(&mut buf, &mut meta).unwrap() {
                true => out.push((buf.clone(), meta)),
                false => break,
            }
        }
        out
    }

    #[test]
    fn basic_lines() {
        let recs = all_records(b"a\nb\n", Separator::Line);
        assert_eq!(recs.len(), 2);
        assert_eq!(
            recs[0],
            (
                b"a".to_vec(),
                RecordMeta {
                    line_no: 1,
                    offset: 0,
                    terminated: true
                }
            )
        );
        assert_eq!(
            recs[1],
            (
                b"b".to_vec(),
                RecordMeta {
                    line_no: 2,
                    offset: 2,
                    terminated: true
                }
            )
        );
    }

    #[test]
    fn no_trailing_newline_t16() {
        let recs = all_records(b"x", Separator::Line);
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].0, b"x");
        assert!(!recs[0].1.terminated);
        assert_eq!(recs[0].1.line_no, 1);
    }

    #[test]
    fn crlf_keeps_cr() {
        let recs = all_records(b"x\r\ny\r\n", Separator::Line);
        assert_eq!(recs[0].0, b"x\r");
        assert_eq!(recs[1].0, b"y\r");
    }

    #[test]
    fn empty_input_no_records() {
        assert!(all_records(b"", Separator::Line).is_empty());
    }

    #[test]
    fn lone_newline_is_one_empty_record() {
        let recs = all_records(b"\n", Separator::Line);
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].0, b"");
        assert!(recs[0].1.terminated);
    }

    #[test]
    fn interior_empty_records_kept() {
        // T04 输入形状 "a\n\n"：两条记录（第二条为空、带终止符）
        let recs = all_records(b"a\n\n", Separator::Line);
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[1].0, b"");
        assert!(recs[1].1.terminated);
    }

    #[test]
    fn trailing_separator_no_extra_record() {
        // "a\0b\0c\0"：三条记录，末尾分隔符不产生额外空记录
        let recs = all_records(b"a\0b\0c\0", Separator::Nul);
        assert_eq!(recs.len(), 3);
        assert_eq!(recs[0].0, b"a");
        assert_eq!(recs[1].0, b"b");
        assert_eq!(recs[2].0, b"c");
        assert!(recs.iter().all(|r| r.1.terminated));
    }

    #[test]
    fn nul_separator_records() {
        // T14 原始形状：a\0 b\nc \0 → 记录 "a" 与 "b\nc"
        let recs = all_records(b"a\0b\nc\0", Separator::Nul);
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].0, b"a");
        assert_eq!(recs[1].0, b"b\nc");
        assert_eq!(recs[1].1.offset, 2);
    }

    /// 每次只读 1 字节的短读包装：验证分块不变性。
    struct OneByteReader(Cursor<Vec<u8>>);
    impl Read for OneByteReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            self.0.read(&mut buf[..1])
        }
    }

    #[test]
    fn chunk_size_invariance() {
        let data = b"alpha\nbeta\n\ngamma\r\ndelta";
        let normal = all_records(data, Separator::Line);
        let mut r = RecordReader::new(OneByteReader(Cursor::new(data.to_vec())), Separator::Line);
        let mut buf = Vec::new();
        let mut meta = RecordMeta::default();
        let mut short: Vec<(Vec<u8>, RecordMeta)> = Vec::new();
        loop {
            buf.clear();
            match r.read_record(&mut buf, &mut meta).unwrap() {
                true => short.push((buf.clone(), meta)),
                false => break,
            }
        }
        assert_eq!(normal, short);
    }

    struct FailingReader;
    impl Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("boom"))
        }
    }

    #[test]
    fn read_error_propagates() {
        let mut r = RecordReader::new(FailingReader, Separator::Line);
        let mut buf = Vec::new();
        let mut meta = RecordMeta::default();
        let err = r.read_record(&mut buf, &mut meta).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Other);
    }

    #[test]
    fn huge_record_without_separator() {
        // 1MB 无分隔符记录：增长缓冲正确产出单条记录
        let data = vec![b'z'; 1024 * 1024];
        let recs = all_records(&data, Separator::Line);
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].0.len(), data.len());
        assert!(!recs[0].1.terminated);
    }
}
