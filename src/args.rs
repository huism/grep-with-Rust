use std::{
    ffi::{OsStr, OsString},
    io::{self, Read},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
};

pub const USAGE: &str =
    "Usage: rgrep [OPTION]... PATTERNS [FILE]...\nTry 'rgrep --help' for more information.";
// Order is observable in getopt's ambiguity diagnostics. Aliases share a key.
const BINARY_FILES: u8 = 1;
const COLOR: u8 = 2;
const EXCLUDE: u8 = 3;
const EXCLUDE_FROM: u8 = 4;
const EXCLUDE_DIR: u8 = 5;
const GROUP_SEPARATOR: u8 = 6;
const HELP: u8 = 7;
const INCLUDE: u8 = 8;
const LABEL: u8 = 9;
const LINE_BUFFERED: u8 = 10;
const NO_IGNORE_CASE: u8 = 11;
const NO_GROUP_SEPARATOR: u8 = 12;
const OPTIONS: &[(&str, u8)] = &[
    ("basic-regexp", b'G'),
    ("extended-regexp", b'E'),
    ("fixed-regexp", b'F'),
    ("fixed-strings", b'F'),
    ("perl-regexp", b'P'),
    ("after-context", b'A'),
    ("before-context", b'B'),
    ("binary-files", BINARY_FILES),
    ("byte-offset", b'b'),
    ("binary", b'U'),
    ("context", b'C'),
    ("color", COLOR),
    ("colour", COLOR),
    ("count", b'c'),
    ("devices", b'D'),
    ("directories", b'd'),
    ("exclude", EXCLUDE),
    ("exclude-from", EXCLUDE_FROM),
    ("exclude-dir", EXCLUDE_DIR),
    ("file", b'f'),
    ("files-with-matches", b'l'),
    ("files-without-match", b'L'),
    ("group-separator", GROUP_SEPARATOR),
    ("help", HELP),
    ("include", INCLUDE),
    ("ignore-case", b'i'),
    ("initial-tab", b'T'),
    ("invert-match", b'v'),
    ("label", LABEL),
    ("line-buffered", LINE_BUFFERED),
    ("line-number", b'n'),
    ("line-regexp", b'x'),
    ("max-count", b'm'),
    ("no-ignore-case", NO_IGNORE_CASE),
    ("no-filename", b'h'),
    ("no-group-separator", NO_GROUP_SEPARATOR),
    ("no-messages", b's'),
    ("null", b'Z'),
    ("null-data", b'z'),
    ("only-matching", b'o'),
    ("quiet", b'q'),
    ("recursive", b'r'),
    ("dereference-recursive", b'R'),
    ("regexp", b'e'),
    ("silent", b'q'),
    ("text", b'a'),
    ("unix-byte-offsets", b'u'),
    ("version", b'V'),
    ("with-filename", b'H'),
    ("word-regexp", b'w'),
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKind {
    WithMatches,
    WithoutMatches,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Syntax {
    #[default]
    Basic,
    Extended,
    Fixed,
    Perl,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Binary {
    #[default]
    Detect,
    Text,
    Ignore,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Directory {
    #[default]
    Read,
    Skip,
    Recurse,
}
#[derive(Default)]
pub struct Args {
    pub patterns: Vec<Vec<u8>>,
    pub files: Vec<PathBuf>,
    pub syntax: Syntax,
    pub line_number: bool,
    pub invert_match: bool,
    pub count: bool,
    pub quiet: bool,
    pub no_messages: bool,
    pub show_filename: Option<bool>,
    pub label: Option<OsString>,
    pub list: Option<ListKind>,
    pub insensitive: bool,
    pub word: bool,
    pub whole: bool,
    pub only: bool,
    pub offset: bool,
    pub tab: bool,
    pub null_name: bool,
    pub null_data: bool,
    pub line_buffered: bool,
    pub limit: Option<u64>,
    pub before: Option<usize>,
    pub after: Option<usize>,
    pub context: Option<usize>,
    pub separator: Option<Vec<u8>>,
    pub binary: Binary,
    pub directory: Directory,
    pub follow: bool,
    pub skip_devices: Option<bool>,
    pub rules: Vec<(bool, Vec<u8>)>,
    pub exclude_dirs: Vec<Vec<u8>>,
    pub auto_color: bool,
    pub color: Option<bool>,
    pub help: bool,
    pub version: bool,
}
#[derive(Debug)]
pub struct ArgError {
    pub message: Vec<u8>,
    pub status: u8,
    pub raw: bool,
}
impl From<String> for ArgError {
    fn from(s: String) -> Self {
        Self {
            message: s.into_bytes(),
            status: 2,
            raw: false,
        }
    }
}
impl From<&str> for ArgError {
    fn from(s: &str) -> Self {
        s.to_owned().into()
    }
}
fn usage() -> String {
    USAGE.replace("rgrep", &crate::invocation_name().to_string_lossy())
}
fn usage_error(msg: String) -> ArgError {
    format!("{msg}\n{}", usage()).into()
}
fn needs(key: u8) -> bool {
    matches!(
        key,
        BINARY_FILES
            | EXCLUDE
            | EXCLUDE_FROM
            | EXCLUDE_DIR
            | GROUP_SEPARATOR
            | INCLUDE
            | LABEL
            | b'A'
            | b'B'
            | b'C'
            | b'D'
            | b'd'
            | b'e'
            | b'f'
            | b'm'
    )
}
fn long(arg: &[u8]) -> Result<(u8, &str, Option<&[u8]>), ArgError> {
    let (name, value) = arg.split_once_byte(b'=');
    let name = String::from_utf8_lossy(name);
    let matches: Vec<_> = OPTIONS
        .iter()
        .filter(|(n, _)| n.starts_with(name.as_ref()))
        .collect();
    let chosen = matches
        .iter()
        .find(|(n, _)| *n == name)
        .copied()
        .or_else(|| {
            matches
                .first()
                .copied()
                .filter(|(_, key)| matches.iter().all(|o| o.1 == *key))
        });
    if let Some(&(n, k)) = chosen {
        if value.is_some() && !needs(k) && k != COLOR {
            return Err(usage_error(format!(
                "option '--{n}' doesn't allow an argument"
            )));
        }
        return Ok((k, n, value));
    }
    if matches.is_empty() {
        return Err(usage_error(format!(
            "unrecognized option '--{}'",
            String::from_utf8_lossy(arg)
        )));
    }
    let mut keys = Vec::new();
    let mut list = Vec::new();
    for (n, k) in matches {
        if keys.is_empty() || keys[0] != *k {
            keys.push(*k);
            list.push(format!("'--{n}'"));
        }
    }
    Err(usage_error(format!(
        "option '--{name}' is ambiguous; possibilities: {}",
        list.join(" ")
    )))
}
trait SplitByte {
    fn split_once_byte(&self, b: u8) -> (&[u8], Option<&[u8]>);
}
impl SplitByte for [u8] {
    fn split_once_byte(&self, b: u8) -> (&[u8], Option<&[u8]>) {
        self.iter()
            .position(|v| *v == b)
            .map_or((self, None), |i| (&self[..i], Some(&self[i + 1..])))
    }
}
fn read_patterns(name: &[u8]) -> Result<Vec<Vec<u8>>, ArgError> {
    let mut data = Vec::new();
    let res = if name == b"-" {
        io::stdin().lock().read_to_end(&mut data)
    } else {
        std::fs::File::open(OsStr::from_bytes(name)).and_then(|mut f| f.read_to_end(&mut data))
    };
    res.map_err(|e| ArgError {
        message: [name, b": ", crate::reason(&e).as_bytes()].concat(),
        status: 2,
        raw: false,
    })?;
    if data.is_empty() {
        return Ok(Vec::new());
    }
    Ok(data
        .strip_suffix(b"\n")
        .unwrap_or(&data)
        .split(|b| *b == b'\n')
        .map(<[u8]>::to_vec)
        .collect())
}
impl Args {
    pub fn parse(argv: impl IntoIterator<Item = OsString>) -> Result<Self, ArgError> {
        let mut opt = Self {
            separator: Some(b"--".to_vec()),
            ..Self::default()
        };
        let mut operands = Vec::new();
        let mut options = true;
        let mut explicit = false;
        let mut syntax = None;
        let mut iter = argv.into_iter();
        let posix = std::env::var_os("POSIXLY_CORRECT").is_some();
        while let Some(arg) = iter.next() {
            let bytes = arg.as_bytes();
            if !options || bytes == b"-" || !bytes.starts_with(b"-") {
                operands.push(arg);
                if posix {
                    options = false
                }
                continue;
            }
            if bytes == b"--" {
                options = false;
                continue;
            }
            let mut idx = 1;
            while idx < bytes.len() {
                let mut param = None;
                let (k, spelling) = if bytes.starts_with(b"--") {
                    let (k, n, v) = long(&bytes[2..])?;
                    idx = bytes.len();
                    param = v.map(ToOwned::to_owned);
                    (k, format!("--{n}"))
                } else {
                    let k = bytes[idx];
                    if k < 32 {
                        return Err(usage_error(format!(
                            "invalid option -- '{}'",
                            char::from(k)
                        )));
                    }
                    idx += 1;
                    if k.is_ascii_digit() {
                        let start = idx - 1;
                        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                            idx += 1
                        }
                        opt.context = Some(parse_context(&bytes[start..idx])?);
                        continue;
                    }
                    if needs(k) && idx < bytes.len() {
                        param = Some(bytes[idx..].to_vec());
                        idx = bytes.len()
                    }
                    (k, format!("-{}", char::from(k)))
                };
                if needs(k) && param.is_none() {
                    param = Some(
                        iter.next()
                            .ok_or_else(|| {
                                usage_error(if spelling.starts_with("--") {
                                    format!("option '{spelling}' requires an argument")
                                } else {
                                    format!("option requires an argument -- '{}'", char::from(k))
                                })
                            })?
                            .as_bytes()
                            .to_vec(),
                    )
                }
                let v = param.as_deref().unwrap_or_default();
                match k {
                    b'G' | b'E' | b'P' | b'F' => {
                        let m = match k {
                            b'G' => Syntax::Basic,
                            b'E' => Syntax::Extended,
                            b'P' => Syntax::Perl,
                            _ => Syntax::Fixed,
                        };
                        if syntax.is_some_and(|x| x != m) {
                            return Err("conflicting matchers specified".into());
                        }
                        syntax = Some(m);
                        opt.syntax = m;
                    }
                    b'e' => {
                        explicit = true;
                        opt.patterns
                            .extend(v.split(|b| *b == b'\n').map(<[u8]>::to_vec))
                    }
                    b'f' => {
                        explicit = true;
                        opt.patterns.extend(read_patterns(v)?)
                    }
                    b'i' | b'y' => opt.insensitive = true,
                    NO_IGNORE_CASE => opt.insensitive = false,
                    b'w' => opt.word = true,
                    b'x' => opt.whole = true,
                    b'n' => opt.line_number = true,
                    b'v' => opt.invert_match = true,
                    b'c' => opt.count = true,
                    b'q' => opt.quiet = true,
                    b's' => opt.no_messages = true,
                    b'H' => opt.show_filename = Some(true),
                    b'h' => opt.show_filename = Some(false),
                    b'l' => opt.list = Some(ListKind::WithMatches),
                    b'L' => opt.list = Some(ListKind::WithoutMatches),
                    LABEL => opt.label = Some(OsStr::from_bytes(v).into()),
                    b'o' => opt.only = true,
                    b'b' => opt.offset = true,
                    b'T' => opt.tab = true,
                    b'Z' => opt.null_name = true,
                    b'z' => opt.null_data = true,
                    LINE_BUFFERED => opt.line_buffered = true,
                    b'A' => opt.after = Some(parse_context(v)?),
                    b'B' => opt.before = Some(parse_context(v)?),
                    b'C' => opt.context = Some(parse_context(v)?),
                    GROUP_SEPARATOR => opt.separator = Some(v.to_vec()),
                    NO_GROUP_SEPARATOR => opt.separator = None,
                    b'm' => {
                        let s = std::str::from_utf8(v)
                            .unwrap_or("")
                            .trim_start_matches(|c: char| c.is_ascii_whitespace());
                        if s.trim_start_matches(['-', '+']).is_empty()
                            || !s
                                .strip_prefix(['-', '+'])
                                .unwrap_or(s)
                                .bytes()
                                .all(|c| c.is_ascii_digit())
                        {
                            return Err("invalid max count".into());
                        }
                        opt.limit = if s.starts_with('-') && s[1..].bytes().all(|c| c == b'0') {
                            Some(0)
                        } else if s.starts_with('-') {
                            None
                        } else {
                            Some(s.parse().unwrap_or(u64::MAX))
                        };
                    }
                    b'a' => opt.binary = Binary::Text,
                    b'I' => opt.binary = Binary::Ignore,
                    BINARY_FILES => {
                        opt.binary = match v {
                            b"binary" => Binary::Detect,
                            b"text" => Binary::Text,
                            b"without-match" => Binary::Ignore,
                            _ => return Err("unknown binary-files type".into()),
                        }
                    }
                    b'd' => {
                        let candidates: Vec<_> = ["read", "recurse", "skip"]
                            .into_iter()
                            .filter(|s| s.as_bytes().starts_with(v))
                            .collect();
                        opt.directory = match candidates.as_slice() {
                            ["read"] => Directory::Read,
                            ["recurse"] => Directory::Recurse,
                            ["skip"] => Directory::Skip,
                            _ => {
                                let why = if candidates.is_empty() {
                                    "invalid"
                                } else {
                                    "ambiguous"
                                };
                                return Err(ArgError{message:format!(
                                        "{why} argument '{}' for '--directories'\nValid arguments are:\n  - 'read'\n  - 'recurse'\n  - 'skip'\n{USAGE}",
                                        String::from_utf8_lossy(v),USAGE=usage()
                                    ).into_bytes(),
                                    status:1,raw:false,
                                });
                            }
                        }
                    }
                    b'r' | b'R' => {
                        opt.directory = Directory::Recurse;
                        opt.follow = k == b'R'
                    }
                    b'D' => {
                        opt.skip_devices = Some(match v {
                            b"read" => false,
                            b"skip" => true,
                            _ => return Err("unknown devices method".into()),
                        })
                    }
                    EXCLUDE | INCLUDE => opt.rules.push((k == INCLUDE, v.to_vec())),
                    EXCLUDE_DIR => opt
                        .exclude_dirs
                        .push(v.strip_suffix(b"/").unwrap_or(v).to_vec()),
                    EXCLUDE_FROM => opt
                        .rules
                        .extend(read_patterns(v)?.into_iter().map(|p| (false, p))),
                    COLOR => match param.as_deref() {
                        None | Some(b"auto" | b"tty" | b"if-tty") => opt.color = None,
                        Some(b"always" | b"yes" | b"force") => opt.color = Some(true),
                        Some(b"never" | b"no" | b"none") => opt.color = Some(false),
                        _ => opt.help = true,
                    },
                    HELP => opt.help = true,
                    b'V' => opt.version = true,
                    b'U' => {}
                    b'u' => {
                        crate::diagnostic(b"warning: --unix-byte-offsets (-u) is obsolete");
                    }
                    _ => {
                        return Err(usage_error(format!(
                            "invalid option -- '{}'",
                            char::from(k)
                        )));
                    }
                }
                if k == COLOR && opt.color.is_none() {
                    opt.auto_color = true;
                }
            }
        }
        let mut operands = operands.into_iter();
        if !explicit && !opt.help && !opt.version {
            let p = operands.next().ok_or(ArgError {
                message: usage().into_bytes(),
                status: 2,
                raw: true,
            })?;
            opt.patterns
                .extend(p.as_bytes().split(|b| *b == b'\n').map(<[u8]>::to_vec));
        }
        opt.files = operands.map(PathBuf::from).collect();
        Ok(opt)
    }
}
fn parse_context(v: &[u8]) -> Result<usize, ArgError> {
    let s = String::from_utf8_lossy(v);
    if !v.is_empty() && v.iter().all(u8::is_ascii_digit) {
        Ok(s.parse().unwrap_or(usize::MAX))
    } else {
        Err(format!("{s}: invalid context length argument").into())
    }
}
