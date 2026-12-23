//! Apple 输入解压适配（批次 AA-5）：`native/decomp.c` C 垫片复刻 file.c
//! `grep_open`/`grep_refill` 解压语义（gzip 直通 / bzip2 魔数回落 / xz
//! CONCATENATED 多流 / lzma alone），Rust 侧薄封装：
//! - 初始化（`Decomp::open`）或 open 时早 refill（`Decomp::probe`，
//!   file.c L347-349 "also catches errors early"）失败 = `grep_open` NULL
//!   → runner 裸 strerror 诊断 + `file_err`（util.c L358-363）；
//! - 中途失败 = `grep_fgetln` NULL → 静默截断（runner 记录循环 Err 臂
//!   映射为 EOF 语义——util.c L407-409 错误与 len==0 同 break、EOF 尾巴
//!   块照发）。
//!
//! `FILE_MMAP`（`-u`/`--mmap`）不在解压路径：grep_refill 对 FILE_MMAP
//! 早退（file.c L86-87），mmap 读与原样读无可观测差异；filebehave
//! last-wins（`-Z --mmap` → MMAP 生效）由 args 层赋值语义保证。
//!
//! fd 生命周期：`DecompRead` 持有 `std::fs::File`（stdin 为 `None`，fd 0
//! 借用）保活——Drop 顺序先垫片（`grs_dclose` 不关 fd）、后 File（关
//! fd），与 Apple `grep_close` 净效果一致。

use std::io::{Read, Result};
use std::os::raw::c_void;

use crate::args::FileBehave;

unsafe extern "C" {
    fn grs_dopen(fd: libc::c_int, kind: libc::c_int) -> *mut c_void;
    fn grs_drefill(h: *mut c_void) -> libc::c_int;
    fn grs_dread(h: *mut c_void, out: *mut u8, n: usize) -> isize;
    fn grs_dclose(h: *mut c_void);
    fn grs_derrno() -> libc::c_int;
    fn grs_dnote(code: libc::c_int);
}

/// 解压失败的 errno 来源：**影子残值**（decomp.c `grs_derrno`——垫片内
/// syscall 失败点记录，库错误路径保持）。复刻 Apple warn 的粘滞残值协议
/// （probe-aa5 P9：目录 EISDIR 后接垃圾 xz → 第二条诊断 "Is a directory"）；
/// Rust 运行时扰动 live errno（实测清零），不可用 `last_os_error`。
pub fn last_error() -> std::io::Error {
    std::io::Error::from_raw_os_error(unsafe { grs_derrno() })
}

/// 影子残值注记：垫片外失败 syscall 的 errno 原始码（Apple warn 残值链
/// 同源——traverse metadata/open 失败、目录操作数短路等）。仅 Apple。
pub fn note_errno(code: libc::c_int) {
    // SAFETY: grs_dnote 只写影子 int。
    unsafe { grs_dnote(code) };
}

/// 目录操作数短路（traverse `DirAction::Read` 臂硬编码 "Is a directory"）
/// 的 errno 等价注记：Apple 走 grep_open → read(dirfd) EISDIR → 残值链。
pub fn note_eisdir() {
    note_errno(libc::EISDIR);
}

const KIND_GZIP: libc::c_int = 1;
const KIND_BZIP: libc::c_int = 2;
const KIND_XZ: libc::c_int = 3;
const KIND_LZMA: libc::c_int = 4;

/// 解压路径激活判定（filebehave ∈ 四种解压；Stdio/Mmap 不进解压）。
pub fn active(behave: FileBehave) -> bool {
    matches!(
        behave,
        FileBehave::Gzip | FileBehave::Bzip2 | FileBehave::Xz | FileBehave::Lzma
    )
}

/// 解压句柄（grs_dcomp 不透明指针）。Drop → `grs_dclose`（只释放结构；
/// fd 由持有效果归 `DecompRead.file`）。
pub struct Decomp {
    h: *mut c_void,
}

impl Decomp {
    /// 解压初始化（file.c L314-345）：gzdopen/BZ2_bzdopen/decoder-init。
    /// NULL → `None`（errno 保留残值——调用点 `last_os_error` 读取；
    /// 实际仅 OOM 可达）。`Stdio`/`Mmap` 不可达（调用方先 `active` 判定）。
    pub fn open(fd: libc::c_int, behave: FileBehave) -> Option<Decomp> {
        let kind = match behave {
            FileBehave::Gzip => KIND_GZIP,
            FileBehave::Bzip2 => KIND_BZIP,
            FileBehave::Xz => KIND_XZ,
            FileBehave::Lzma => KIND_LZMA,
            FileBehave::Stdio | FileBehave::Mmap => return None,
        };
        // SAFETY: grs_dopen 只写返回结构；fd 借用（调用方保活）。
        let h = unsafe { grs_dopen(fd, kind) };
        if h.is_null() {
            None
        } else {
            Some(Decomp { h })
        }
    }

    /// open 时早 refill（file.c L347-349）：失败 → `Err`（errno 影子残值
    /// ——与 Apple warn 打印同源，见 [`last_error`]）。成功含空流
    /// （STREAM_END、bufrem=0）。
    pub fn probe(&mut self) -> Result<()> {
        // SAFETY: self.h 由 open 保证非空；grs_drefill 无并发。
        let r = unsafe { grs_drefill(self.h) };
        if r != 0 { Err(last_error()) } else { Ok(()) }
    }
}

impl Drop for Decomp {
    fn drop(&mut self) {
        // SAFETY: h 非空且未释放（Decomp 独占所有权语义）。
        unsafe { grs_dclose(self.h) };
    }
}

/// Read 适配 + File 保活（见模块头 fd 生命周期注释）。
pub struct DecompRead {
    d: Decomp,
    #[allow(dead_code)] // 仅保活（Drop 关 fd），不直接读取
    file: Option<std::fs::File>,
}

impl DecompRead {
    /// 组装：`d`（解压句柄）+ `file`（保活；stdin 为 None）。Drop 顺序：
    /// 字段声明序——先 `d`（grs_dclose 不关 fd）、后 `file`（关 fd）。
    pub fn new(d: Decomp, file: Option<std::fs::File>) -> DecompRead {
        DecompRead { d, file }
    }
}

impl Read for DecompRead {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        if buf.is_empty() {
            // Read 契约：零长缓冲不构成 EOF 信号——直接 0 返回会被调用方
            // 误判 EOF；RecordReader 恒传非空窗口，此臂仅防御。
            return Ok(0);
        }
        // SAFETY: self.d.h 非空；buf 存活至调用返回；n ≤ isize::MAX
        // （usize 平台 64 位下调用方窗口恒 ≪ isize::MAX）。
        let n = unsafe { grs_dread(self.d.h, buf.as_mut_ptr(), buf.len()) };
        if n < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(n as usize)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_matrix() {
        assert!(active(FileBehave::Gzip));
        assert!(active(FileBehave::Bzip2));
        assert!(active(FileBehave::Xz));
        assert!(active(FileBehave::Lzma));
        assert!(!active(FileBehave::Stdio));
        assert!(!active(FileBehave::Mmap));
    }
}
