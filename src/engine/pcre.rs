//! PCRE2 引擎（`-P`，M4-T1）：dlopen 运行时垫片 + 手写 extern 声明
//! （D2 处置策略：无 pcre2 开发头文件，运行库按平台候选名 dlopen——
//! Linux `libpcre2-8.so.0` / macOS dylib 名 + 常见安装位置绝对路径
//! （`PCRE_LIB_NAMES`，keg-only 不在 dyld 默认搜索路径）；不引入构建期
//! 链接依赖，缺失时明确报错（PcreUnavailable）。Apple grep 本身无 -P，
//! macOS 上 -P 为超出兼容目标的扩展；单测在库缺失时优雅 SKIP
//! （CI macos-15-intel 实测 runner 未预装；CI 侧 brew install pcre2 步骤）。
//!
//! GNU grep 3.11 实测模型（探测批次：probe2/3/4 C 探针 + GNU shell 探针，
//! 固化于 COMPATIBILITY「-P PCRE2 实测语义基线」）：
//! - 编译选项：CASELESS（`-i`）| UTF（生效 locale 的 codeset 为 UTF-8 时）。
//!   UCP/MULTILINE/DOTALL/UNGREEDY 均不置位（实测：UTF-8 locale 下 `\w+`
//!   不匹配 é；`-z` 记录内 `^` 不匹配换行后；`-x` 为锚定覆盖语义）。
//! - `-x`：匹配期 ANCHORED|ENDANCHORED——覆盖语义（最左优先回溯至覆盖：
//!   `'a|ab'` 于 `"ab"` → `"ab"`；等价 wrap 模型但不改写模式）。
//! - 左端优先（PCRE 原生）：`-Po 'a|ab'` 于 `"ab"` → `"a"`（与 POSIX
//!   最左最长不同，GNU 实测一致）。
//! - UTF 模式非法主语 → pcre2_match 负 rc（实测 -23）；GNU 按无匹配处理
//!   （rc1 静默）——本实现一致（负 rc → None）。
//! - `$`/`\Z` 尾随换行规则 PCRE2 原生（实测 `$` 匹配尾随 `\n` 前；记录
//!   字节模型与 POSIX 路径一致，无需主语裁剪）。
//! - 编译失败 → `{prog}: {pcre2 原文}` rc2（pcre2_get_error_message 与 GNU
//!   同库同文，字节一致）；多模式计数检查在 runner 层先行（GNU 实测）。
//! - 选项位经验识别（无头文件，probe 电池逐位验证）：
//!   CASELESS=0x08、UTF=0x80000、ANCHORED=0x80000000、ENDANCHORED=0x20000000；
//!   （另识别 UCP=0x20000、MULTILINE=0x400、DOTALL=0x20、UNGREEDY=0x40000，
//!   GNU -P 不使用）。
//! - UTF 检测钩子：glibc `nl_langinfo(14)`（CODESET）——实测 C/POSIX →
//!   "ANSI_X3.4-1968"，C.utf8/en_US.utf8 → "UTF-8"。

use super::{EngineError, Match};
use std::ffi::{CStr, c_void};
use std::sync::OnceLock;

/// PCRE2 选项位（经验识别，见模块注释；无头文件环境不假定常量名）。
pub const CASELESS: u32 = 0x0000_0008;
pub const UTF: u32 = 0x0008_0000;
/// 匹配期选项（`-x` 覆盖语义）。
pub const ANCHORED: u32 = 0x8000_0000;
pub const ENDANCHORED: u32 = 0x2000_0000;

/// nl_langinfo CODESET 索引（平台常量实测）：glibc 枚举值 14；macOS/BSD
/// 为宏 `CODESET 0`（SDK `_langinfo.h` 实读；索引 14 在 macOS 是
/// `ABDAY_1` 星期名——误用恒非 "UTF-8"，codeset.c 探针实测）。
/// libc 类型 nl_item = c_int。
#[cfg(target_vendor = "apple")]
const NL_CODESET: libc::nl_item = 0;
#[cfg(not(target_vendor = "apple"))]
const NL_CODESET: libc::nl_item = 14;

type CompileFn =
    unsafe extern "C" fn(*const u8, usize, u32, *mut i32, *mut usize, *mut c_void) -> *mut c_void;
type MatchFn = unsafe extern "C" fn(
    *const c_void,
    *const u8,
    usize,
    usize,
    u32,
    *mut c_void,
    *mut c_void,
) -> i32;
type MdataCreateFn = unsafe extern "C" fn(*const c_void, *mut c_void) -> *mut c_void;
type OvectorFn = unsafe extern "C" fn(*const c_void) -> *const usize;
type FreeCodeFn = unsafe extern "C" fn(*mut c_void);
type FreeMdFn = unsafe extern "C" fn(*mut c_void);
type ErrMsgFn = unsafe extern "C" fn(i32, *mut u8, usize) -> usize;

struct Rt {
    compile: CompileFn,
    match_: MatchFn,
    mdata_create: MdataCreateFn,
    ovector: OvectorFn,
    code_free: FreeCodeFn,
    md_free: FreeMdFn,
    err_msg: ErrMsgFn,
}

static RT: OnceLock<Result<Rt, String>> = OnceLock::new();

fn dlsym_checked(handle: *mut c_void, name: &str) -> Result<*mut c_void, String> {
    let c = std::ffi::CString::new(name).map_err(|e| e.to_string())?;
    // SAFETY: dlsym 为 glibc 动态链接接口；handle 来自已校验的 dlopen；
    // 符号名为静态 ASCII 常量。
    let p = unsafe { libc::dlsym(handle, c.as_ptr()) };
    if p.is_null() {
        // SAFETY: dlerror 返回线程局部静态字符串（可能为 null）。
        let msg = unsafe { libc::dlerror() };
        let text = if msg.is_null() {
            "unknown symbol".to_string()
        } else {
            // SAFETY: dlerror 非空时指向有效 NUL 结尾字符串。
            unsafe { CStr::from_ptr(msg) }
                .to_string_lossy()
                .into_owned()
        };
        return Err(format!("dlsym {name}: {text}"));
    }
    Ok(p)
}

/// PCRE2 运行库候选名（按序尝试，首个成功者胜；批次 Z-远程表结构 +
/// 本地批次 Y 绝对路径候选合并——Apple silicon brew 在 /opt/homebrew、
/// Intel brew 在 /usr/local/opt（keg-only 安装均不在 dyld 默认搜索路径）、
/// MacPorts 在 /opt/local；库名实测：brew pcre2 10.49 提供
/// `libpcre2-8.0.dylib` 与开发符号链接 `libpcre2-8.dylib`。
/// Linux：系统 SONAME `libpcre2-8.so.0`（参照环境实测存在，dlopen 默认
/// 搜索路径可达；单候选保持既有错误文案）。用户可见文案（posix.rs
/// Display）同随本表，不硬编码 Linux soname；库缺失时单测优雅 SKIP
/// （Apple grep 本身无 -P——macOS 上为超出兼容目标的扩展）。
#[cfg(target_vendor = "apple")]
pub(crate) const PCRE_LIB_NAMES: &[&str] = &[
    "libpcre2-8.0.dylib",
    "libpcre2-8.dylib",
    "/opt/homebrew/lib/libpcre2-8.0.dylib",
    "/opt/homebrew/opt/pcre2/lib/libpcre2-8.0.dylib",
    "/usr/local/lib/libpcre2-8.0.dylib",
    "/usr/local/opt/pcre2/lib/libpcre2-8.0.dylib",
    "/opt/local/lib/libpcre2-8.0.dylib",
];
#[cfg(not(target_vendor = "apple"))]
pub(crate) const PCRE_LIB_NAMES: &[&str] = &["libpcre2-8.so.0"];

fn init_runtime() -> Result<Rt, String> {
    let mut last_err = String::from("no candidates");
    for name in PCRE_LIB_NAMES {
        let c_name = std::ffi::CString::new(*name).map_err(|e| e.to_string())?;
        // SAFETY: dlopen 参数为 NUL 结尾库名；RTLD_NOW 立即解析符号。
        let handle = unsafe { libc::dlopen(c_name.as_ptr(), libc::RTLD_NOW) };
        if !handle.is_null() {
            return build_rt(handle);
        }
        // SAFETY: dlerror 返回线程局部静态字符串（可能为 null）；
        // 非空时指向有效 NUL 结尾字符串。
        let msg = unsafe { libc::dlerror() };
        last_err = if msg.is_null() {
            "unknown".to_string()
        } else {
            // SAFETY: dlerror 非空时指向有效 NUL 结尾字符串。
            unsafe { CStr::from_ptr(msg) }
                .to_string_lossy()
                .into_owned()
        };
    }
    Err(format!(
        "dlopen {} (all candidates failed): {last_err}",
        PCRE_LIB_NAMES.join(", ")
    ))
}

fn build_rt(handle: *mut c_void) -> Result<Rt, String> {
    macro_rules! sym {
        ($name:expr, $ty:ty) => {{
            let p = dlsym_checked(handle, $name)?;
            // SAFETY: PCRE2 8 位 API 签名与上方类型声明一致（pcre2.h 公开
            // ABI，自 10.0 稳定）；符号存在性已由 dlsym 校验。
            unsafe { std::mem::transmute::<*mut c_void, $ty>(p) }
        }};
    }
    Ok(Rt {
        compile: sym!("pcre2_compile_8", CompileFn),
        match_: sym!("pcre2_match_8", MatchFn),
        mdata_create: sym!("pcre2_match_data_create_from_pattern_8", MdataCreateFn),
        ovector: sym!("pcre2_get_ovector_pointer_8", OvectorFn),
        code_free: sym!("pcre2_code_free_8", FreeCodeFn),
        md_free: sym!("pcre2_match_data_free_8", FreeMdFn),
        err_msg: sym!("pcre2_get_error_message_8", ErrMsgFn),
    })
}

fn runtime() -> Result<&'static Rt, EngineError> {
    let res = RT.get_or_init(init_runtime);
    match res {
        Ok(rt) => Ok(rt),
        Err(msg) => Err(EngineError::PcreUnavailable(msg.clone())),
    }
}

/// pcre2 错误文案（与 GNU 输出同库同文）。缓冲区不足时按长度截断。
fn pcre_error_text(rt: &Rt, code: i32) -> String {
    let mut buf = [0u8; 512];
    // SAFETY: err_msg 为已解析的 pcre2_get_error_message_8；buf 为栈上 512
    // 字节；返回长度为文案字节数（不含 NUL），下方防御性补 NUL 后读取。
    let n = unsafe { (rt.err_msg)(code, buf.as_mut_ptr(), buf.len()) };
    let n = std::cmp::min(n, buf.len() - 1);
    buf[n] = 0;
    // SAFETY: buf[..=n] 为 NUL 结尾（防御性写入保证）。
    unsafe { CStr::from_ptr(buf.as_ptr().cast()) }
        .to_string_lossy()
        .into_owned()
}

/// 生效 locale 是否 UTF-8（codeset 实测钩子；setlocale 已由 lib.rs
/// 入口完成）。glibc/macOS 实测：UTF-8 locale 下 CODESET 均返回
/// "UTF-8"（macOS C locale 为 "US-ASCII"，与 glibc "ANSI_X3.4-1968"
/// 同判非 UTF-8）；其余平台/异常回退 false（字节模式，登记）。
pub fn locale_is_utf8() -> bool {
    // SAFETY: nl_langinfo 返回指向静态/线程局部文案的指针（可能为 null）；
    // 索引为平台 CODESET 常量（glibc 14 / macOS 0，均经探针验证在界内，
    // 不扫描任意索引——越界索引行为平台未定义）。
    let s = unsafe { libc::nl_langinfo(NL_CODESET) };
    if s.is_null() {
        return false;
    }
    unsafe { CStr::from_ptr(s) }.to_string_lossy() == "UTF-8"
}

/// PCRE2 编译结果（单模式；GNU 实测 -P 仅支持单模式，计数检查在 runner）。
pub struct PcreMatcher {
    rt: &'static Rt,
    code: *mut c_void,
    md: *mut c_void,
    anchored: bool,
}

// 原始指针字段：手动 Debug（指针值对测试无意义）。
impl std::fmt::Debug for PcreMatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PcreMatcher")
            .field("anchored", &self.anchored)
            .finish_non_exhaustive()
    }
}

impl PcreMatcher {
    pub fn new(
        pattern: &[u8],
        icase: bool,
        anchored: bool,
        utf8: bool,
    ) -> Result<Self, EngineError> {
        let rt = runtime()?;
        let mut options = 0u32;
        if icase {
            options |= CASELESS;
        }
        if utf8 {
            options |= UTF;
        }
        let mut ec: i32 = 0;
        let mut eo: usize = 0;
        // SAFETY: compile 签名与 Rt::compile 一致；pattern 为只读字节缓冲
        // （长度显式传递，可含 NUL——GNU -f 字节语义一致）；错误出参为栈变量。
        let code = unsafe {
            (rt.compile)(
                pattern.as_ptr(),
                pattern.len(),
                options,
                &mut ec,
                &mut eo,
                std::ptr::null_mut(),
            )
        };
        if code.is_null() {
            return Err(EngineError::Pcre(pcre_error_text(rt, ec)));
        }
        let md = unsafe { (rt.mdata_create)(code, std::ptr::null_mut()) };
        if md.is_null() {
            // SAFETY: code 为本次分配的成功句柄。
            unsafe { (rt.code_free)(code) };
            return Err(EngineError::OutOfMemory);
        }
        Ok(Self {
            rt,
            code,
            md,
            anchored,
        })
    }

    fn match_opts(&self) -> u32 {
        if self.anchored {
            ANCHORED | ENDANCHORED
        } else {
            0
        }
    }

    /// 起始 ≥ from 的最左匹配（PCRE 左端优先）。负 rc（引擎错误，如非法
    /// UTF-8 主语）按无匹配处理（GNU 实测：rc1 静默）。
    pub fn find_from(&self, rec: &[u8], from: usize) -> Option<Match> {
        if from > rec.len() {
            return None;
        }
        // SAFETY: code/md 为本对象持有的有效句柄；rec 为只读主语（pcre2 不
        // 修改主语字节）；ovector 指针指向 match_data 内部数组（rc>0 时
        // 前两项有效）。
        let rc = unsafe {
            (self.rt.match_)(
                self.code,
                rec.as_ptr(),
                rec.len(),
                from,
                self.match_opts(),
                self.md,
                std::ptr::null_mut(),
            )
        };
        if rc > 0 {
            let ov = unsafe { (self.rt.ovector)(self.md) };
            let start = unsafe { *ov };
            let end = unsafe { *ov.add(1) };
            Some(Match::new(start, end))
        } else {
            None
        }
    }

    /// `-o` 区间：自左向右不重叠；零宽不输出但前进（GNU 实测 t11 模型一致：
    //  零宽 → start+1，非零宽 → end；`-Po ''` 无输出 rc0）。锚定（-x）时
    /// 至多一个覆盖区间。
    pub fn find_all(&self, rec: &[u8]) -> Vec<Match> {
        if self.anchored {
            return self.find_from(rec, 0).into_iter().collect();
        }
        let mut out = Vec::new();
        let mut from = 0usize;
        while from <= rec.len() {
            let m = match self.find_from(rec, from) {
                Some(m) => m,
                None => break,
            };
            if m.is_empty() {
                from = m.start + 1;
            } else {
                out.push(m);
                from = m.end;
            }
        }
        out
    }
}

impl Drop for PcreMatcher {
    fn drop(&mut self) {
        // SAFETY: code/md 为本对象持有的非空句柄，各释放一次。
        unsafe {
            (self.rt.md_free)(self.md);
            (self.rt.code_free)(self.code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 运行库可用性探测：缺失（PcreUnavailable）→ 打印 SKIP、调用方跳过
    /// （macOS runner 未预装 pcre2；Apple grep 本身无 -P——超出兼容目标
    /// 的扩展，CI macos-15-intel 实测）。
    fn matcher(pat: &[u8], ere: bool, anchored: bool, utf: bool) -> Option<PcreMatcher> {
        match PcreMatcher::new(pat, ere, anchored, utf) {
            Ok(m) => Some(m),
            Err(EngineError::PcreUnavailable(msg)) => {
                eprintln!("SKIP: pcre2 runtime unavailable: {msg}");
                None
            }
            Err(e) => panic!("unexpected error: {e:?}"),
        }
    }

    #[test]
    fn basic_leftmost_first() {
        let Some(m) = matcher(b"a|ab", false, false, false) else {
            return;
        };
        assert_eq!(m.find_from(b"ab", 0), Some(Match::new(0, 1)));
        let Some(m2) = matcher(b"a+", false, false, false) else {
            return;
        };
        assert_eq!(m2.find_from(b"aaa", 0), Some(Match::new(0, 3)));
    }

    #[test]
    fn anchored_coverage() {
        let Some(m) = matcher(b"a|ab", false, true, false) else {
            return;
        };
        assert_eq!(m.find_from(b"ab", 0), Some(Match::new(0, 2)));
        let Some(m2) = matcher(b"a", false, true, false) else {
            return;
        };
        assert_eq!(m2.find_from(b"ab", 0), None);
    }

    #[test]
    fn invalid_utf8_subject_is_no_match() {
        let Some(m) = matcher(b".", false, false, true) else {
            return;
        };
        assert_eq!(m.find_from(b"\xff\xfe", 0), None);
        assert_eq!(m.find_from("\u{e9}".as_bytes(), 0), Some(Match::new(0, 2)));
    }

    #[test]
    fn find_all_nonoverlapping_zero_width() {
        let Some(m) = matcher(b"a", false, false, false) else {
            return;
        };
        let spans = m.find_all(b"aba");
        assert_eq!(spans, vec![Match::new(0, 1), Match::new(2, 3)]);
        let Some(e) = matcher(b"", false, false, false) else {
            return;
        };
        assert!(e.find_all(b"ab").is_empty());
        assert!(e.find_from(b"ab", 0).is_some());
    }

    #[test]
    fn compile_error_text() {
        let err = PcreMatcher::new(b"(", false, false, false).unwrap_err();
        match err {
            EngineError::Pcre(text) => {
                assert!(text.contains("parenthesis"), "text={text}");
            }
            EngineError::PcreUnavailable(msg) => {
                eprintln!("SKIP: pcre2 runtime unavailable: {msg}");
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn nul_in_pattern_ok() {
        // GNU -f 字节语义：模式含 NUL 可编译（长度显式传递）
        let Some(m) = matcher(b"a\0b", false, false, false) else {
            return;
        };
        assert_eq!(m.find_from(b"a\0b", 0), Some(Match::new(0, 3)));
    }
}
