//! 流式目录遍历展开（M3-T1/T2；GNU grep 3.11 实测模型，探测证据与完整
//! 规则集见 docs/COMPATIBILITY.md「目录遍历实测语义基线」）。
//!
//! 关键语义（全部实测登记）：
//! - 操作数按 argv 顺序展开；目录操作数动作 = `-d`/`-r`/`-R` 后者优先
//!   （H23/H91/H93/H94 实测：显式 `-d read` 在 `-r` 之后 → 诊断不遍历）。
//! - `-r -R` 同用：`-R`（跟随符号链接）优先，与顺序无关（H70 实测）。
//! - 遍历为流式（目录下降与文件处理交错）：`-q` 可在到达不可读目录之前
//!   终止（H69 实测：无诊断发出）。
//! - `-r`：lstat 语义——符号链接/fifo/socket/设备条目静默跳过
//!   （H01/H03–H05 实测）；`-R`：stat 跟随——断链/ELOOP → 诊断 + rc2
//!   （T02/H25）；目录环 → (dev,ino) 祖先栈检测 →
//!   `warning: recursive directory loop`（不影响 rc、`-s` 可抑制，
//!   T02/H12/H24）；非常规条目 → `-D` 动作（read → 交输入处理，fifo 阻塞/
//!   socket ENXIO 诊断如实复现，H13/H13b/H26；skip → 静默，H13）。
//!   Apple 批次 AA-4（F4/F7）分叉：linkbehave 模型（rdar 25930963）——
//!   `-r`/`-R` 均 lstat（LINK_SKIP，树内符号链接静默跳过、显式符号链接
//!   操作数静默跳过）；仅 `-S`（LINK_READ → FTS_LOGICAL）树内跟随（断链 →
//!   诊断 + rc2）；环警告词序 `warning: {path}: recursive directory loop`
//!   且无 `-s` 门（util.c L193-196）；隐式 cwd 帧条目带 `./` 前缀
//!   （fts(wd=".")，F5）。
//! - 过滤器（include/exclude/exclude-from/exclude-dir）按 **basename** 匹配
//!   （fnmatch、大小写敏感、不跨路径——G02/G16 实测）：include/exclude 族
//!   只作用于文件（目录下降不被阻挡，H21/H41/G01；对显式文件操作数同样
//!   生效，G06/G07/H60/H61）；exclude-dir 只作用于目录（含目录操作数，
//!   H16/G08）。exclude/exclude-from 优先于 include（G04）。
//! - `-D` 作用于非常规显式操作数（fifo/socket/设备）：缺省 read（打开：
//!   fifo 阻塞 H26/设备挂起 F04/socket ENXIO 诊断 H13b），skip → 静默
//!   （H38/F05/F06）；对常规文件与目录无效（H58/H59/H62）。
//! - 无操作数且递归 → 遍历 cwd（F12 实测：相对名无前缀）。
//! - readdir 顺序保留（不排序）；"."/".." 跳过；深度无限制（F09 实测 120 层）。
//! - 文件名前缀规则（H65b/H67/H79/H86 实测）：show_name = 操作数 > 1 ||
//!   （递归 && 存在目录操作数）；-h/-H 覆盖（在 runner 计算）。

use crate::args::{DirAction, LinkBehave, Settings};
use crate::runner::{file_diag, os_strerror};
// Apple 批次 AA-4（F7）：环警告词序分叉（Apple `warning: {path}: ...` vs
// GNU `{path}: warning: ...`）专用诊断。
#[cfg(target_vendor = "apple")]
use crate::runner::loop_diag;
// Apple 批次 AA-5：errno 残值影子注记（复刻 Apple warn 粘滞残值链——
// probe-aa5 P9 实测：目录/缺失操作数的失败 errno 会链入后续库错误诊断）。
#[cfg(target_vendor = "apple")]
use crate::decompress;
use std::ffi::{CString, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;

/// 输入规格：标准输入或文件路径（runner 消费）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputSpec {
    Stdin,
    File(OsString),
}

/// 诊断上下文：遍历内部诊断经此发出（文案与 runner 文件诊断一致；
/// 顺序保持：诊断前刷新 stdout——GNU 合并序语义，D14 处置）。
/// out/err 用 dyn Write（runner 两路 writer 类型参数独立）。
pub struct Ctx<'a> {
    pub out: &'a mut dyn std::io::Write,
    pub err: &'a mut dyn std::io::Write,
    pub prog: &'a str,
    pub suppress: bool,
    pub error: &'a mut bool,
}

/// fnmatch glob 匹配（GNU 实测：basename 匹配、大小写敏感、flags=0）。
/// argv/readdir 字节串恒不含 NUL；防御性返回 false。
pub fn glob_match(pattern: &[u8], name: &[u8]) -> bool {
    let Ok(pat) = CString::new(pattern) else {
        return false;
    };
    let Ok(nm) = CString::new(name) else {
        return false;
    };
    // SAFETY: fnmatch 为 glibc 导出的纯匹配函数（无副作用、无线程状态）；
    // 参数为合法 NUL 结尾字符串（CString 保证）。
    let rc = unsafe { libc::fnmatch(pat.as_ptr(), nm.as_ptr(), 0) };
    rc == 0
}

/// 过滤器集合（runner 预读 `--exclude-from` 文件后构造）。
#[derive(Default)]
pub struct Filters {
    pub includes: Vec<Vec<u8>>,
    pub excludes: Vec<Vec<u8>>,
    pub exclude_dirs: Vec<Vec<u8>>,
    pub exclude_from: Vec<Vec<u8>>,
}

impl Filters {
    /// 文件条目是否允许（include 非空 → 须命中至少一条；exclude 族命中 →
    /// 拒绝；exclude 优先于 include，G04 实测）。
    pub fn file_allowed(&self, name: &[u8]) -> bool {
        if !self.includes.is_empty() && !self.includes.iter().any(|p| glob_match(p, name)) {
            return false;
        }
        let excluded = self
            .excludes
            .iter()
            .chain(self.exclude_from.iter())
            .any(|p| glob_match(p, name));
        !excluded
    }

    /// 目录条目是否被排除（仅 exclude-dir；G05/G19/H16/G08 实测）。
    pub fn dir_excluded(&self, name: &[u8]) -> bool {
        self.exclude_dirs.iter().any(|p| glob_match(p, name))
    }
}

/// 一个目录帧：路径 + 待处理条目名（readdir 顺序）+ 环检测祖先栈。
struct Frame {
    path: OsString,
    entries: Vec<Vec<u8>>,
    pos: usize,
    /// (dev, ino) 栈（含自身；仅 -R 跟随时有意义，T02 实测环检测基准）
    ancestors: Vec<(u64, u64)>,
}

pub struct Traversal<'s> {
    s: &'s Settings,
    filters: Filters,
    operands: Vec<OsString>,
    op_pos: usize,
    frames: Vec<Frame>,
    /// -R（跟随符号链接）；`-r -R` 同用时 -R 优先（H70 实测，与顺序无关）
    follow: bool,
    /// 隐式 cwd 操作数（F12：递归且无操作数）
    cwd_implicit: bool,
    cwd_done: bool,
    /// 隐式 stdin 操作数（无文件操作数且非递归 → 读 stdin，既有行为）
    implicit_stdin: bool,
    stdin_done: bool,
}

impl<'s> Traversal<'s> {
    pub fn new(s: &'s Settings, filters: Filters) -> Self {
        // F12 实测：递归且无操作数 → 遍历 cwd（相对名、无前缀）；
        // 非递归且无操作数 → 隐式 stdin（既有行为，I 系实测）。
        let cwd_implicit = s.files.is_empty() && s.directories == DirAction::Recurse;
        Self {
            s,
            filters,
            operands: s.files.clone(),
            op_pos: 0,
            frames: Vec::new(),
            // Apple 批次 AA-4（F4）：Apple linkbehave 模型（rdar 25930963，
            // grep_tree util.c L149-170）——-r/-R/-d recurse 默认 LINK_SKIP
            //（FTS_PHYSICAL：树内符号链接 lstat 静默跳过）；仅显式 -S
            //（LINK_READ → FTS_LOGICAL）树内跟随；-O（Explicit）仅顶层操作数
            // 跟随（COMFOLLOW），树内仍 PHYSICAL。GNU：-R 跟随语义（H70/H70b
            // 实测：粘滞 Some(true)）。
            follow: if cfg!(target_vendor = "apple") {
                s.link == LinkBehave::Read
            } else {
                s.recursive == Some(true)
            },
            cwd_implicit,
            cwd_done: false,
            implicit_stdin: s.files.is_empty() && !cwd_implicit,
            stdin_done: false,
        }
    }

    /// 取下一个输入（流式：诊断/下降与文件产出交错）。None = 全部完成。
    pub fn next(&mut self, ctx: &mut Ctx<'_>) -> Option<InputSpec> {
        loop {
            if self.frames.is_empty() {
                if self.cwd_implicit && !self.cwd_done {
                    self.cwd_done = true;
                    self.push_cwd_frame(ctx);
                    continue;
                }
                if self.op_pos >= self.operands.len() {
                    if self.implicit_stdin && !self.stdin_done {
                        self.stdin_done = true;
                        return Some(InputSpec::Stdin);
                    }
                    return None;
                }
                if let Some(item) = self.expand_operand(ctx) {
                    return Some(item);
                }
            }
            if let Some(item) = self.step_frame(ctx) {
                return Some(item);
            }
            // 顶帧耗尽 → 弹栈（父帧/下一操作数继续）
            self.frames.pop();
        }
    }

    /// 展开一个显式操作数（argv 顺序；返回 Some = 直接作为输入）。
    fn expand_operand(&mut self, ctx: &mut Ctx<'_>) -> Option<InputSpec> {
        let op = self.operands[self.op_pos].clone();
        self.op_pos += 1;
        if op.as_bytes() == b"-" {
            return Some(InputSpec::Stdin);
        }
        // Apple 批次 AA-4（F3）：LINK_SKIP + 递归 → 显式操作数符号链接
        // 静默跳过（grep_tree FTS_PHYSICAL → FTS_SL/FTS_SLNONE → 安静
        // break；rdar 25930963；probe4b #23/#25、probe4c #16、probe4e #5
        // 实测：rc1 无输出无诊断）。-S（Read）/-O（Explicit，COMFOLLOW
        // 顶层跟随）不受影响——下方 stat 语义即两侧一致行为。
        #[cfg(target_vendor = "apple")]
        {
            if self.s.directories == DirAction::Recurse
                && self.s.link == LinkBehave::Skip
                && std::fs::symlink_metadata(&op)
                    .map(|m| m.is_symlink())
                    .unwrap_or(false)
            {
                return None;
            }
        }
        // GNU 实测：操作数 stat 跟随符号链接（T03/T05/T06/H09/H10/H11）
        let md = match std::fs::metadata(&op) {
            Ok(m) => m,
            Err(e) => {
                // Apple AA-5：失败 errno 注记影子（Apple stat/open 失败 →
                // grep_open warn 残值链同源；诊断文本仍用 live e）。
                #[cfg(target_vendor = "apple")]
                if let Some(code) = e.raw_os_error() {
                    decompress::note_errno(code);
                }
                if !ctx.suppress {
                    file_diag(ctx.out, ctx.err, ctx.prog, op.as_bytes(), &os_strerror(&e));
                }
                *ctx.error = true;
                return None;
            }
        };
        if md.is_dir() {
            // exclude-dir 作用于目录操作数（H16/G08 实测：静默跳过）
            if self.filters.dir_excluded(base_name(op.as_bytes())) {
                return None;
            }
            match self.s.directories {
                DirAction::Read => {
                    // 默认/显式 read：目录按普通文件打开 → EISDIR 诊断
                    // （H22/H23/T10 实测；当前消息与既有行为一致）
                    // Apple AA-5：Apple 走 grep_open → read(dirfd) EISDIR
                    // 自然置 errno（残值链源）——本短路等价注记。
                    #[cfg(target_vendor = "apple")]
                    decompress::note_eisdir();
                    if !ctx.suppress {
                        file_diag(ctx.out, ctx.err, ctx.prog, op.as_bytes(), "Is a directory");
                    }
                    *ctx.error = true;
                    None
                }
                DirAction::Skip => None, // H09/T08/H95：静默跳过
                DirAction::Recurse => {
                    self.push_frame(op, &md, &[], ctx);
                    None
                }
            }
        } else {
            // 文件操作数：过滤器生效（G06/G07/H60/H61 实测）
            if !self.filters.file_allowed(base_name(op.as_bytes())) {
                return None;
            }
            // 非常规操作数（fifo/socket/设备）：-D 动作（H26/F02–F06/H38）
            if !md.is_file() && self.s.devices == DirAction::Skip {
                return None;
            }
            Some(InputSpec::File(op))
        }
    }

    /// 顶帧推进：返回下一个文件输入；顶帧耗尽返回 None（调用方弹栈）。
    fn step_frame(&mut self, ctx: &mut Ctx<'_>) -> Option<InputSpec> {
        loop {
            if self.frames.is_empty() {
                return None;
            }
            let idx = self.frames.len() - 1;
            // 短借用：取条目名、帧基路径、祖先栈（避免后续变更借用冲突）
            let (name, fpath, ancestors, exhausted) = {
                let f = &self.frames[idx];
                if f.pos >= f.entries.len() {
                    (Vec::new(), OsString::new(), Vec::new(), true)
                } else {
                    (
                        f.entries[f.pos].clone(),
                        f.path.clone(),
                        f.ancestors.clone(),
                        false,
                    )
                }
            };
            if exhausted {
                return None;
            }
            self.frames[idx].pos += 1;
            if name == b"." || name == b".." {
                continue;
            }
            let path = join_os(&fpath, &name);
            // -R：stat 跟随（断链/ELOOP → 诊断 + rc2，T02/H25 实测）；
            // -r：lstat（符号链接不跟随 → 下方非常规分支静默跳过）。
            let md = if self.follow {
                match std::fs::metadata(&path) {
                    Ok(m) => m,
                    Err(e) => {
                        if !ctx.suppress {
                            file_diag(
                                ctx.out,
                                ctx.err,
                                ctx.prog,
                                path.as_bytes(),
                                &os_strerror(&e),
                            );
                        }
                        *ctx.error = true;
                        continue;
                    }
                }
            } else {
                match std::fs::symlink_metadata(&path) {
                    Ok(m) => m,
                    // readdir 竞态条目消失：静默跳过（登记，非 GNU 实测点）
                    Err(_) => continue,
                }
            };
            if md.is_dir() {
                if self.filters.dir_excluded(&name) {
                    continue;
                }
                if self.follow {
                    let cur = (md.dev(), md.ino());
                    if ancestors.contains(&cur) {
                        // 环警告（T02/H12 实测：不影响 rc；H24 实测：-s 可
                        // 抑制）。Apple 批次 AA-4（F7）：Apple FTS_DC 警告
                        // 无 sflag 门（util.c L193-196——实测 -s 仍发警告；
                        // GNU H24 分叉）。仅 LINK_READ 树可达（Skip 下
                        // 符号链接早跳，无环可检测）。
                        #[cfg(not(target_vendor = "apple"))]
                        if !ctx.suppress {
                            file_diag(
                                ctx.out,
                                ctx.err,
                                ctx.prog,
                                path.as_bytes(),
                                "warning: recursive directory loop",
                            );
                        }
                        #[cfg(target_vendor = "apple")]
                        loop_diag(ctx.out, ctx.err, ctx.prog, path.as_bytes());
                        continue;
                    }
                }
                self.push_frame(path, &md, &ancestors, ctx);
                continue;
            }
            if md.is_file() {
                if !self.filters.file_allowed(&name) {
                    continue;
                }
                return Some(InputSpec::File(path));
            }
            // 非常规条目（fifo/socket/设备）：
            if self.follow {
                // -R：-D 动作（H13 skip 静默 / H13b read 打开：fifo 阻塞、
                // socket ENXIO 诊断——由输入处理层如实复现）
                if self.s.devices == DirAction::Skip {
                    continue;
                }
                if !self.filters.file_allowed(&name) {
                    continue;
                }
                return Some(InputSpec::File(path));
            }
            // -r：符号链接/fifo/socket/设备静默跳过（H01/H03–H05 实测）
        }
    }

    fn push_frame(
        &mut self,
        path: OsString,
        md: &std::fs::Metadata,
        parent_anc: &[(u64, u64)],
        ctx: &mut Ctx<'_>,
    ) {
        let entries = match self.read_names(&path, ctx) {
            Some(v) => v,
            None => return,
        };
        let mut anc = parent_anc.to_vec();
        if self.follow {
            anc.push((md.dev(), md.ino()));
        }
        self.frames.push(Frame {
            path,
            entries,
            pos: 0,
            ancestors: anc,
        });
    }

    /// 隐式 cwd 帧（F12）：条目来自 "."。Apple 批次 AA-4（F5）：fts(wd=".")
    /// 条目路径带 "./" 前缀（probe4 #34 实测 "./sub/deep.txt"）；GNU F12
    /// 实测：裸名（基路径空，连接名时无分隔符）。
    fn push_cwd_frame(&mut self, ctx: &mut Ctx<'_>) {
        let path = OsString::from(".");
        let entries = match self.read_names(&path, ctx) {
            Some(v) => v,
            None => return,
        };
        let mut anc = Vec::new();
        if self.follow {
            if let Ok(md) = std::fs::metadata(&path) {
                anc.push((md.dev(), md.ino()));
            }
        }
        #[cfg(target_vendor = "apple")]
        let frame_path = OsString::from(".");
        #[cfg(not(target_vendor = "apple"))]
        let frame_path = OsString::new();
        self.frames.push(Frame {
            path: frame_path,
            entries,
            pos: 0,
            ancestors: anc,
        });
    }

    fn read_names(&self, path: &OsString, ctx: &mut Ctx<'_>) -> Option<Vec<Vec<u8>>> {
        match std::fs::read_dir(path) {
            Ok(rd) => {
                let mut names = Vec::new();
                // readdir 单条目失败：静默跳过（登记，非 GNU 实测点）
                for e in rd.flatten() {
                    names.push(e.file_name().as_bytes().to_vec());
                }
                Some(names)
            }
            Err(e) => {
                if !ctx.suppress {
                    file_diag(
                        ctx.out,
                        ctx.err,
                        ctx.prog,
                        path.as_bytes(),
                        &os_strerror(&e),
                    );
                }
                *ctx.error = true;
                None
            }
        }
    }
}

/// 路径连接：dir 为空 → 直接返回 name（F12 相对名）；dir 以 '/' 结尾不重复
/// 添加（H27 实测："root/" + 名 → "root/名"）；其余加单个 '/'（H28 实测：
/// "./root" 前缀保留）。
fn join_os(dir: &OsString, name: &[u8]) -> OsString {
    let dir_b = dir.as_bytes();
    if dir_b.is_empty() {
        return OsStringExt::from_vec(name.to_vec());
    }
    let mut v = dir_b.to_vec();
    if *dir_b.last().unwrap() != b'/' {
        v.push(b'/');
    }
    v.extend_from_slice(name);
    OsStringExt::from_vec(v)
}

/// 操作数 basename（过滤器匹配用；尾随斜杠剥离，H27 语义）。
fn base_name(path: &[u8]) -> &[u8] {
    let mut p = path;
    while p.last() == Some(&b'/') {
        p = &p[..p.len() - 1];
    }
    if p.is_empty() {
        return p;
    }
    match p.iter().rposition(|&b| b == b'/') {
        Some(i) => &p[i + 1..],
        None => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_basics() {
        assert!(glob_match(b"*.c", b"a.c"));
        assert!(glob_match(b"*.c", b"b.c"));
        assert!(!glob_match(b"*.c", b"a.h"));
        assert!(!glob_match(b"*.C", b"a.c")); // 大小写敏感（G09）
        assert!(glob_match(b"*", b"anything")); // G10
        assert!(!glob_match(b"src/*", b"b.c")); // basename 匹配（G02）
        assert!(glob_match(b"s*", b"src")); // G19
        assert!(!glob_match(b"", b"x")); // 空 glob 只匹配空名
        assert!(glob_match(b"", b""));
    }

    #[test]
    fn filters_semantics() {
        let f = Filters {
            includes: vec![b"*.c".to_vec()],
            excludes: vec![b"b.c".to_vec()],
            ..Default::default()
        };
        assert!(f.file_allowed(b"a.c"));
        assert!(!f.file_allowed(b"b.c")); // exclude 优先（G04）
        assert!(!f.file_allowed(b"a.h")); // include 未命中
        let f2 = Filters {
            exclude_dirs: vec![b"src".to_vec()],
            ..Default::default()
        };
        assert!(f2.dir_excluded(b"src"));
        assert!(!f2.dir_excluded(b"other"));
        assert!(f2.file_allowed(b"src")); // include/exclude 不作用于目录（H21/H41）
    }

    #[test]
    fn join_and_basename() {
        assert_eq!(join_os(&OsString::new(), b"f.txt"), OsString::from("f.txt"));
        assert_eq!(
            join_os(&OsString::from("root/"), b"f.txt"),
            OsString::from("root/f.txt")
        );
        assert_eq!(
            join_os(&OsString::from("./root"), b"f.txt"),
            OsString::from("./root/f.txt")
        );
        assert_eq!(base_name(b"root/f.txt"), b"f.txt");
        assert_eq!(base_name(b"root/"), b"root");
        assert_eq!(base_name(b"plain"), b"plain");
    }
}
