//! Owned handles to Debian's glibc and PCRE2-8 matchers. Subjects are byte slices.
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    ops::Range,
    ptr::{self, NonNull},
    sync::Mutex,
};
// The native calls borrow slice pointers only for the duration of the call.
// Compiled patterns and match data have one owning handle and are freed in Drop.
unsafe extern "C" {
    fn rg_compile(
        p: *const u8,
        n: usize,
        ere: c_int,
        fold: c_int,
        err: *mut *const c_char,
    ) -> *mut c_void;
    fn rg_find(
        re: *mut c_void,
        p: *const u8,
        n: usize,
        start: usize,
        limit: usize,
        span: *mut usize,
    ) -> c_int;
    fn rg_free(re: *mut c_void);
}
#[link(name = "libpcre2-8.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn pcre2_compile_8(
        p: *const u8,
        n: usize,
        flags: u32,
        err: *mut i32,
        pos: *mut usize,
        ctx: *mut c_void,
    ) -> *mut c_void;
    fn pcre2_code_free_8(re: *mut c_void);
    fn pcre2_match_data_create_from_pattern_8(re: *mut c_void, ctx: *mut c_void) -> *mut c_void;
    fn pcre2_match_data_free_8(data: *mut c_void);
    fn pcre2_get_ovector_pointer_8(data: *mut c_void) -> *const usize;
    fn pcre2_match_8(
        re: *mut c_void,
        p: *const u8,
        n: usize,
        start: usize,
        flags: u32,
        data: *mut c_void,
        ctx: *mut c_void,
    ) -> i32;
    fn pcre2_get_error_message_8(err: i32, p: *mut u8, n: usize) -> i32;
    fn pcre2_config_8(key: u32, buf: *mut c_void) -> i32;
}
#[derive(Debug)]
pub(crate) struct MatchError(String);
impl std::fmt::Display for MatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for MatchError {}
pub(crate) fn match_error(s: String) -> std::io::Error {
    std::io::Error::other(MatchError(s))
}
fn bytes(b: &[u8]) -> *const u8 {
    if b.is_empty() {
        c"".as_ptr().cast()
    } else {
        b.as_ptr()
    }
}
pub fn pcre_version() -> String {
    const PCRE2_CONFIG_VERSION: u32 = 11;
    let size = unsafe { pcre2_config_8(PCRE2_CONFIG_VERSION, ptr::null_mut()) };
    if size <= 0 {
        return "unknown".into();
    }
    let mut b = vec![0u8; size as usize];
    if unsafe { pcre2_config_8(PCRE2_CONFIG_VERSION, b.as_mut_ptr().cast()) } < 0 {
        return "unknown".into();
    }
    String::from_utf8_lossy(b.split(|x| *x == 0).next().unwrap()).into_owned()
}
fn pcre_error(code: i32) -> String {
    let mut b = [0u8; 256];
    let n = unsafe { pcre2_get_error_message_8(code, b.as_mut_ptr(), b.len()) };
    if n < 0 {
        format!("PCRE2 error {code}")
    } else {
        String::from_utf8_lossy(&b[..n as usize]).into_owned()
    }
}
pub struct Posix(NonNull<c_void>);
impl Posix {
    pub fn new(p: &[u8], ere: bool, icase: bool) -> Result<Self, String> {
        static SYNTAX: Mutex<()> = Mutex::new(());
        let _guard = SYNTAX.lock().unwrap_or_else(|e| e.into_inner());
        let mut err = ptr::null();
        let r = unsafe { rg_compile(bytes(p), p.len(), ere.into(), icase.into(), &mut err) };
        NonNull::new(r).map(Self).ok_or_else(|| {
            unsafe { CStr::from_ptr(err) }
                .to_string_lossy()
                .into_owned()
        })
    }
    pub fn find(
        &self,
        line: &[u8],
        start: usize,
        end: usize,
    ) -> Result<Option<Range<usize>>, String> {
        let mut span = [0usize; 2];
        let r = unsafe {
            rg_find(
                self.0.as_ptr(),
                bytes(line),
                line.len(),
                start,
                end,
                span.as_mut_ptr(),
            )
        };
        match r {
            0 => Ok(Some(span[0]..span[1])),
            -1 => Ok(None),
            -3 => Err("input record exceeds the glibc regex offset limit".into()),
            _ => Err("regular expression search failed".into()),
        }
    }
}
impl Drop for Posix {
    fn drop(&mut self) {
        unsafe { rg_free(self.0.as_ptr()) }
    }
}
pub struct Perl {
    re: NonNull<c_void>,
    data: NonNull<c_void>,
}
impl Perl {
    pub fn new(p: &[u8], icase: bool, utf: bool) -> Result<Self, String> {
        let mut err = 0;
        let mut pos = 0;
        const PCRE2_CASELESS: u32 = 0x8;
        const PCRE2_DOLLAR_ENDONLY: u32 = 0x10;
        const PCRE2_UTF: u32 = 0x80000;
        const PCRE2_MATCH_INVALID_UTF: u32 = 0x4000000;
        let flags = PCRE2_DOLLAR_ENDONLY
            | if icase { PCRE2_CASELESS } else { 0 }
            | if utf {
                PCRE2_UTF | PCRE2_MATCH_INVALID_UTF
            } else {
                0
            };
        let re = NonNull::new(unsafe {
            pcre2_compile_8(
                bytes(p),
                p.len(),
                flags,
                &mut err,
                &mut pos,
                ptr::null_mut(),
            )
        })
        .ok_or_else(|| pcre_error(err))?;
        let data = NonNull::new(unsafe {
            pcre2_match_data_create_from_pattern_8(re.as_ptr(), ptr::null_mut())
        })
        .ok_or_else(|| {
            unsafe { pcre2_code_free_8(re.as_ptr()) };
            "memory exhausted".to_owned()
        })?;
        Ok(Self { re, data })
    }
    pub fn find(&self, line: &[u8], start: usize) -> Result<Option<Range<usize>>, String> {
        let n = unsafe {
            pcre2_match_8(
                self.re.as_ptr(),
                bytes(line),
                line.len(),
                start,
                0,
                self.data.as_ptr(),
                ptr::null_mut(),
            )
        };
        if n == -1 {
            return Ok(None);
        }
        if n < 0 {
            return Err(pcre_error(n));
        }
        let v = unsafe {
            std::slice::from_raw_parts(pcre2_get_ovector_pointer_8(self.data.as_ptr()), 2)
        };
        Ok(Some(v[0]..v[1]))
    }
}
impl Drop for Perl {
    fn drop(&mut self) {
        unsafe {
            pcre2_match_data_free_8(self.data.as_ptr());
            pcre2_code_free_8(self.re.as_ptr());
        }
    }
}
