//! 参数解析：GNU getopt 兼容语义，全部规则以参照程序（GNU grep 3.11）实测为准，
//! 证据登记于 docs/COMPATIBILITY.md「参数解析语义」与探测脚本输出。
//!
//! 关键实测规则：
//! - 选项可出现在位置参数之间（排列）；`POSIXLY_CORRECT` 存在（任意值，含空）
//!   时遇第一个非选项即停止解析；`--` 之后全为位置参数。
//! - 短选项簇：`-Fin`、`-ePAT`、`-m1`、`-nA2`；簇中未知字符 →
//!   `invalid option -- 'X'` + Usage + rc2；缺参 → `option requires an
//!   argument -- 'c'` + Usage + rc2。
//! - `-NUM` 简写：首字符为数字即上下文简写（atoi 式取前导数字、忽略尾部杂符），
//!   剩余字符继续按短选项簇处理（实测 `-2n` ≡ `-C2 -n`）。
//! - 长选项：glibc getopt_long 语义（D8 处置，实测 + GNU 3.11 源码核对）：
//!   精确名优先；否则按表序前缀匹配——唯一 → 采用；全部匹配同 handler 同
//!   参数形态（glibc 等价折叠，如 --color/--colour、--fixed-regexp/
//!   --fixed-strings）→ 采用首个；否则
//!   `option '--X' is ambiguous; possibilities: '--a' '--b' ...` + Usage +
//!   rc2（X 为完整 token 含 `=值`；列表排除与首匹配等价项）。
//!   `--opt=v` 或 `--opt v`（值以 '-' 开头也照收）；可选值仅 `=` 形式。
//!   未知 → `unrecognized option '--X'`（完整 token）+ Usage + rc2；
//!   缺参 → `option '--{解析后全名}' requires an argument`；无参选项带值 →
//!   `option '--{全名}' doesn't allow an argument`（均 + Usage + rc2）。
//! - `-u`/`--unix-byte-offsets`：遗留选项，每次出现发
//!   `warning: --unix-byte-offsets (-u) is obsolete`（-s/-q 不抑制）。
//! - 匹配器互斥：{-E,-F,-G,-P} 中两个不同者 → `conflicting matchers specified`
//!   rc2（同标志重复允许）。
//! - `-m` 数值：strtoul 式（前导空白、符号；负数/溢出 → 无限大；尾部杂符 →
//!   `invalid max count`（不回显值）rc2）。`-m0` 特殊：解析后短路，直接 rc1。
//! - `-A/-B/-C` 数值：前导空白可、负数/尾部杂符/空 → `{原参数}: invalid
//!   context length argument` rc2；溢出饱和。解析优先级（实测与位置无关）：
//!   before = -B 若给出，否则 -C；after = -A 若给出，否则 -C。
//! - `-h/-H`、`-l/-L`、`--label`、`--group-separator` 等均后者覆盖前者。
//! - `-d` 非法值 → 富错误消息 + Usage + **rc1**（GNU 自身不一致，如实复现）；
//!   `-D` 非法值 → `unknown devices method` rc2。
//! - `--color=bogus` → 打印帮助 + **rc0**（GNU 怪癖，结构复现；颜色效果 M2-T12）。
//! - `--help`/`-V` 在完整解析成功后才生效（解析错误优先，实测两种顺序均 rc2）。
//! - 模式来源：有 `-e`/`-f` 时所有位置参数都是文件；否则第一个位置参数是模式。
//! - Usage 行用 basename(argv[0])，诊断前缀用完整 argv[0]（实测 pgrep-x 副本）。

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};

use crate::color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 缺省 BRE（GNU grep 默认）。
    Bre,
    /// `-E` ERE。
    Ere,
    /// `-F` 固定字符串。
    Fixed,
    /// `-P` PCRE：dlopen 平台候选 soname（Linux `libpcre2-8.so.0` / macOS
    /// dylib 名 + 常见安装位置绝对路径，清单见 engine/pcre.rs；M4-T1/
    /// 批次 Z-远程）；缺失时明确报错，绝不静默降级。
    Pcre,
}

/// GNU case 'f'/'--file'：解析循环内即读文件内容；失败（缺失/权限/读错）
/// → die `{prog}: {文件字节}: {strerror}` rc2（-s 不抑制、先于 help——
/// 实测 `--help -f nofile` → rc2；`grep -f /tmp` → `Is a directory`）。
fn read_pattern_file(path: &[u8]) -> Result<Vec<u8>, ParseError> {
    std::fs::read(std::ffi::OsStr::from_bytes(path))
        .map_err(|e| ParseError::die_raw(path, &crate::runner::os_strerror(&e)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListMode {
    None,
    /// `-l` 仅列出有选中的文件。
    WithMatch,
    /// `-L` 仅列出无选中的文件。
    WithoutMatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirAction {
    Read,
    Skip,
    Recurse,
}

/// Apple grep 符号链接处置（grep.c case 'p'/'S'/'O' + rdar 25930963；
/// 批次 AA 调研 N6b——仅递归遍历可观测，man 页文档化）：
/// - `Default`：未指定；递归选项（-r/-R/-d recurse）将其转为 `Skip`
///   （rdar 25930963：递归默认跳过全部符号链接）；无递归时遍历不发生。
/// - `Skip`（-p，或递归默认）：fts PHYSICAL——命令行符号链接操作数与遍历中
///   符号链接（含断链 FTS_SLNONE）静默跳过。
/// - `Read`（-S）：fts LOGICAL|NOSTAT——遍历跟随全部符号链接（断链 →
///   诊断 + file_err；目录环 → 警告）。
/// - `Explicit`（-O）：fts COMFOLLOW|PHYSICAL——命令行符号链接操作数跟随，
///   遍历内部符号链接静默跳过。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinkBehave {
    #[default]
    Default,
    Skip,
    Read,
    Explicit,
}

/// Apple grep 输入解压行为（grep.c case 'Z'/'J'/'M'/'X'/'u'/MMAP_OPT；
/// 批次 AA 调研 E/N6a——man 页文档化 -Z/-J/-M/-X/--mmap）。Apple 平台
/// `-Z` 为解压（gzip）而非 GNU 的 null 分隔符；`--null` 承担 null 语义。
/// 解压实现见 AA-5（build.rs C shim + SDK tbd 链接）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileBehave {
    #[default]
    Stdio,
    /// `-Z` / `--decompress`：gzip（gzread 直通语义——非 gz 原样）。
    Gzip,
    /// `-J` / `--bz2decompress`：bzip2（魔数错 → lseek0 全程 plain）。
    Bzip2,
    /// `-M` / `--lzma`：lzma（格式错 → 静默截断）。
    Lzma,
    /// `-X` / `--xz`：xz。
    Xz,
    /// `-u` / `--mmap`：mmap 读取（无可观测差异；man 页「no effect」）。
    Mmap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BinaryFiles {
    /// 缺省：GNU `binary`（行为实现在 M3-T3）。
    #[default]
    Binary,
    Text,
    WithoutMatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupSep {
    Default,
    Custom(Vec<u8>),
    None,
}

/// 模式来源（按 argv 顺序累积）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternSource {
    /// `-e PAT` 或唯一的位置模式。
    Inline(Vec<u8>),
    /// `-f FILE`。GNU 在 getopt 循环内读取文件内容（缺失/读失败 → die
    /// `{prog}: {文件}: {strerror}` rc2，-s 不抑制、先于 help——实测
    /// `--help -f nofile` → rc2），故解析期即读取存 `data`。
    /// `data == None` 为 `-`（stdin；runner 阶段读取——既有时序语义保持）。
    File(OsString, Option<Vec<u8>>),
}

#[derive(Debug, Clone)]
pub struct Settings {
    /// 模式来源（-e/-f）；为空且无位置模式时是 usage 错误。
    pub pattern_sources: Vec<PatternSource>,
    /// 位置参数中未用作模式的部分（文件列表；`-` 表示 stdin）。
    pub files: Vec<OsString>,
    pub kind: Kind,
    pub invert: bool,
    pub ignore_case: bool,
    pub word_regexp: bool,
    pub line_regexp: bool,
    pub null_data: bool,
    pub quiet: bool,
    pub count: bool,
    pub list_mode: ListMode,
    pub only_matching: bool,
    pub line_number: bool,
    pub byte_offset: bool,
    /// `-H`=Some(true)，`-h`=Some(false)，缺省 None=自动（≥2 输入时显示）。
    /// Apple 批次 AA（N1）：`-h` 粘滞——Some(false) 一旦置位，后续 `-H`
    /// 不可覆盖（Apple hflag 恒胜，实测 -h -H / -H -h 均无前缀）。
    pub with_filename: Option<bool>,
    /// Apple 批次 AA（Hflag，grep_full.c case 'r'/'R'/'d'）：递归选项强制
    /// 显示文件名（单操作数也显示；-h 粘滞 Some(false) 仍可压制）。
    /// GNU 侧恒 false。
    pub force_names: bool,
    pub label: Option<Vec<u8>>,
    /// `-m`：Some(0) 为特殊短路；Some(u64::MAX) 等同无限。
    pub max_count: Option<u64>,
    /// Apple 批次 AA（grep_full.c case 'm' + procmatches L296）：`-m` 值
    /// ≤0 → dump 模式（全部行经 printline(sep='-') 输出、lines 恒 0、
    /// rc 公式 → 1；`-c` 加发 "0"、`-q` 仍 dump、`-L` 加发文件名）。
    /// GNU 侧恒 false（Some(0) 走短路 rc1）。
    pub m_dump: bool,
    pub before: u64,
    pub after: u64,
    pub suppress_messages: bool,
    pub binary_files: BinaryFiles,
    pub initial_tab: bool,
    pub null_separator: bool,
    pub line_buffered: bool,
    pub group_sep: GroupSep,
    /// `--color[=WHEN]` 原始值；验证与效果在 M2-T12。
    pub color_when: Option<Vec<u8>>,
    pub directories: DirAction,
    pub devices: DirAction,
    pub recursive: Option<bool>,
    /// Apple 批次 AA（N6b，rdar 25930963 + man 页 -p/-S/-O）：符号链接
    /// 处置状态机。GNU 侧恒 Default（遍历跟随语义走 recursive）。
    pub link: LinkBehave,
    /// Apple 批次 AA（E/N6a，man 页 -Z/-J/-M/-X/--mmap）：输入解压行为。
    /// 解压实现 AA-5；GNU 侧恒 Stdio（-Z 为 null 分隔符，见 null_separator）。
    pub filebehave: FileBehave,
    pub includes: Vec<Vec<u8>>,
    pub excludes: Vec<Vec<u8>>,
    pub exclude_dirs: Vec<Vec<u8>>,
    /// Apple 批次 AA（N6c，man 页文档化 --include-dir）：目录包含模式
    /// （与 exclude_dirs 统一序列表、最后匹配胜、name+path 双查）。
    /// GNU 侧恒空（GNU 无此选项）。
    pub include_dirs: Vec<Vec<u8>>,
    pub exclude_from: Vec<OsString>,
    pub help: bool,
    pub version: bool,
    /// 解析期警告全文（不含 prog 前缀；GNU 实测：-u 遗留选项警告等，
    /// 按出现序，-s/-q 不抑制；由调用层在其余输出前写入 stderr）。
    pub warnings: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pattern_sources: Vec::new(),
            files: Vec::new(),
            kind: Kind::Bre,
            invert: false,
            ignore_case: false,
            word_regexp: false,
            line_regexp: false,
            null_data: false,
            quiet: false,
            count: false,
            list_mode: ListMode::None,
            only_matching: false,
            line_number: false,
            byte_offset: false,
            with_filename: None,
            force_names: false,
            label: None,
            max_count: None,
            m_dump: false,
            before: 0,
            after: 0,
            suppress_messages: false,
            binary_files: BinaryFiles::default(),
            initial_tab: false,
            null_separator: false,
            line_buffered: false,
            group_sep: GroupSep::Default,
            color_when: None,
            directories: DirAction::Read,
            devices: DirAction::Read,
            recursive: None,
            link: LinkBehave::default(),
            filebehave: FileBehave::default(),
            includes: Vec::new(),
            excludes: Vec::new(),
            exclude_dirs: Vec::new(),
            include_dirs: Vec::new(),
            exclude_from: Vec::new(),
            help: false,
            version: false,
            warnings: Vec::new(),
        }
    }
}

/// 解析错误：消息（不含 prog 前缀）、是否附加 Usage 行、退出码、解析期
/// 已发生的警告（GNU：getopt 序内先行发出，错误消息之前）。
#[derive(Debug, Clone)]
pub struct ParseError {
    pub message: String,
    /// 原始字节消息（`Some` 时替代 `message` 输出——D13 原则：非 UTF-8
    /// 路径诊断字节精确；GNU die `%s` optarg 语义）。
    pub raw: Option<Vec<u8>>,
    pub usage: bool,
    pub code: i32,
    pub warnings: Vec<String>,
}

impl ParseError {
    fn msg(message: impl Into<String>, usage: bool) -> Self {
        Self {
            message: message.into(),
            raw: None,
            usage,
            code: 2,
            warnings: Vec::new(),
        }
    }
    /// GNU 专属（Apple -d/-D 无 argmatch rc1 语义）。
    #[cfg(not(target_vendor = "apple"))]
    fn with_code(message: impl Into<String>, usage: bool, code: i32) -> Self {
        Self {
            message: message.into(),
            raw: None,
            usage,
            code,
            warnings: Vec::new(),
        }
    }
    /// GNU die(EXIT_TROUBLE, errno, "%s", optarg) 形态：
    /// `{路径字节}: {strerror}` rc2（-s 不抑制——die 非 suppressible）。
    fn die_raw(path: &[u8], strerror: &str) -> Self {
        let mut raw = path.to_vec();
        raw.extend_from_slice(b": ");
        raw.extend_from_slice(strerror.as_bytes());
        Self {
            message: String::new(),
            raw: Some(raw),
            usage: false,
            code: 2,
            warnings: Vec::new(),
        }
    }
}

/// 解析 argv（不含程序名）。`posixly_correct` 来自环境变量存在性。
pub fn parse(argv: &[OsString], posixly_correct: bool) -> Result<Settings, ParseError> {
    // GNU 实测：getopt 序内警告（如 -u 遗留选项）先于错误消息发出——
    // 无论解析成败，已收集警告随结果带出（调用层先行写 stderr）。
    let mut warnings: Vec<String> = Vec::new();
    let mut result = parse_inner(argv, posixly_correct, &mut warnings);
    match &mut result {
        Ok(s) => s.warnings = std::mem::take(&mut warnings),
        Err(e) => e.warnings = std::mem::take(&mut warnings),
    }
    result
}

fn parse_inner(
    argv: &[OsString],
    posixly_correct: bool,
    warnings: &mut Vec<String>,
) -> Result<Settings, ParseError> {
    let mut s = Settings::default();
    // 原始选项值（解析优先级在结尾统一消解）
    let mut opt_a: Option<u64> = None;
    let mut opt_b: Option<u64> = None;
    let mut opt_c: Option<u64> = None;
    // 匹配器字母集合（冲突检测）
    let mut matcher_letters: Vec<char> = Vec::new();
    let mut positionals: Vec<OsString> = Vec::new();
    let mut opts_done = false;
    // Apple 批次 AA（grep_full.c L704 `lastc = c`）：记录最近处理的短选项
    // 字符，供簇内数字累加判定（N14：j==0 或前一字符非数字 → 重置累加）。
    let mut lastc: u8 = 0;

    let mut i = 0;
    while i < argv.len() {
        // Apple 批次 AA（N15，grep_full.c case 'V' printf+exit(0) 实测）：
        // -V/--version 即时退出——置位后停止解析（后续参数不再处理，
        // 含错误参数；实测 -VQ → version rc0）。GNU 侧保持后置（循环后
        // 检查 help/version）。
        #[cfg(target_vendor = "apple")]
        if s.version {
            break;
        }
        let a = &argv[i];
        let bytes = a.as_bytes();
        if opts_done {
            positionals.push(a.clone());
            i += 1;
            continue;
        }
        if bytes == b"--" {
            opts_done = true;
            i += 1;
            continue;
        }
        if bytes.len() >= 2 && bytes[0] == b'-' {
            if bytes.len() > 2 && bytes[1] == b'-' {
                // 长选项
                i = parse_long(
                    argv,
                    i,
                    &mut s,
                    &mut matcher_letters,
                    &mut opt_a,
                    &mut opt_b,
                    &mut opt_c,
                    warnings,
                )?;
                continue;
            }
            // GNU 专属：前导 `-NUM` 简写（Apple 无此分支——数字进入短簇
            // 由 case '0'-'9' 累加处理，N14；GNU 实测仅前导数字被识别）。
            #[cfg(not(target_vendor = "apple"))]
            if bytes[1].is_ascii_digit() {
                // `-NUM` 简写：atoi 式前导数字，剩余按短簇继续
                let mut j = 1;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                let n = parse_shorthand_digits(&bytes[1..j]);
                opt_c = Some(n);
                if j < bytes.len() {
                    // 剩余字符作为短选项簇继续处理（无前置 '-'）
                    parse_short_cluster(
                        &bytes[j..],
                        &mut s,
                        &mut matcher_letters,
                        &mut lastc,
                        argv,
                        &mut i,
                        &mut opt_a,
                        &mut opt_b,
                        &mut opt_c,
                        warnings,
                    )?;
                }
                i += 1;
                continue;
            }
            // 短选项簇（跳过前置 '-'）
            parse_short_cluster(
                &bytes[1..],
                &mut s,
                &mut matcher_letters,
                &mut lastc,
                argv,
                &mut i,
                &mut opt_a,
                &mut opt_b,
                &mut opt_c,
                warnings,
            )?;
            i += 1;
            continue;
        }
        // 非选项：位置参数
        positionals.push(a.clone());
        if posixly_correct {
            opts_done = true;
        }
        i += 1;
    }

    // --help/--version 不需要模式（GNU 实测：grep --help → 帮助 rc0；
    // 解析错误仍优先——实测 --help --bogus → rc2）
    if s.help || s.version {
        return Ok(s);
    }

    // 模式来源与文件划分（实测：有 -e/-f 时位置参数全为文件）
    if s.pattern_sources.is_empty() {
        if positionals.is_empty() {
            // GNU：无模式 → 仅 Usage + Try 两行，rc2（无附加消息）
            return Err(ParseError {
                message: String::new(),
                raw: None,
                usage: true,
                code: 2,
                warnings: Vec::new(),
            });
        }
        let first = positionals.remove(0);
        s.pattern_sources
            .push(PatternSource::Inline(first.as_bytes().to_vec()));
        s.files = positionals;
    } else {
        s.files = positionals;
    }

    // 匹配器冲突（GNU 实测：两个不同字母即冲突；重复同字母允许）
    let mut distinct: Vec<char> = Vec::new();
    for &c in &matcher_letters {
        if !distinct.contains(&c) {
            distinct.push(c);
        }
    }
    #[cfg(not(target_vendor = "apple"))]
    if distinct.len() >= 2 {
        return Err(ParseError::msg("conflicting matchers specified", false));
    }
    // Apple 批次 AA（N14）：grep_full.c case 'E'/'F'/'G' 为简单赋值（无
    // 冲突检测）——最后出现的字母胜（源码确认；GNU 侧保持冲突报错）。
    let letter = if cfg!(target_vendor = "apple") {
        matcher_letters.last().copied()
    } else {
        distinct.first().copied()
    };
    s.kind = match letter {
        Some('E') => Kind::Ere,
        Some('F') => Kind::Fixed,
        Some('P') => Kind::Pcre,
        _ => Kind::Bre,
    };

    // 上下文数值消解：
    // GNU 实测：-A/-B 优先于 -C，与出现顺序无关。
    // Apple 批次 AA（N13，grep_full.c case 'A'/'B'/'C' 直接赋值）：
    // -A/-B 各自置值、-C 同时置二者、后出现者覆盖先出现者（顺序敏感：
    // 实测 -A1 -C2 → A=B=2，-C2 -A1 → B=2,A=1）。
    let (before, after) = if cfg!(target_vendor = "apple") {
        (opt_b.unwrap_or(0), opt_a.unwrap_or(0))
    } else {
        (opt_b.or(opt_c).unwrap_or(0), opt_a.or(opt_c).unwrap_or(0))
    };
    s.before = before;
    s.after = after;

    Ok(s)
}

/// `-NUM` 简写的数字解析：atoi 式（前导数字已保证；溢出饱和）。
/// GNU 专属（Apple 无此前导数字分支——簇内数字走 case '0'-'9' 累加，N14）。
#[cfg(not(target_vendor = "apple"))]
fn parse_shorthand_digits(digits: &[u8]) -> u64 {
    let mut v: u64 = 0;
    for &d in digits {
        v = v.saturating_mul(10).saturating_add(u64::from(d - b'0'));
    }
    v
}

/// `-u`/`--unix-byte-offsets` 遗留选项警告（GNU 实测：每次出现一条；
/// -s/-q 不抑制；源码 src/grep.c case 'u'）。
const U_OPTION_OBSOLETE: &str = "warning: --unix-byte-offsets (-u) is obsolete";

#[allow(clippy::too_many_arguments)]
fn parse_short_cluster(
    bytes: &[u8],
    s: &mut Settings,
    matcher_letters: &mut Vec<char>,
    lastc: &mut u8,
    argv: &[OsString],
    i: &mut usize,
    opt_a: &mut Option<u64>,
    opt_b: &mut Option<u64>,
    opt_c: &mut Option<u64>,
    warnings: &mut Vec<String>,
) -> Result<(), ParseError> {
    let mut j = 0; // 簇体（不含前置 '-'）
    while j < bytes.len() {
        let c = bytes[j];
        match c {
            b'e' | b'f' | b'm' | b'A' | b'B' | b'C' | b'd' | b'D' => {
                // 带参短选项：簇内剩余或下一个 argv
                let value: Vec<u8> = if j + 1 < bytes.len() {
                    bytes[j + 1..].to_vec()
                } else {
                    *i += 1;
                    if *i >= argv.len() {
                        // Apple 批次 AA（L）：getopt 消息文案——无引号。
                        #[cfg(target_vendor = "apple")]
                        return Err(ParseError::msg(
                            format!("option requires an argument -- {}", c as char),
                            true,
                        ));
                        #[cfg(not(target_vendor = "apple"))]
                        return Err(ParseError::msg(
                            format!("option requires an argument -- '{}'", c as char),
                            true,
                        ));
                    }
                    argv[*i].as_bytes().to_vec()
                };
                j = bytes.len(); // 值已消费整簇剩余
                apply_short_arg(c, &value, s, opt_a, opt_b, opt_c)?;
            }
            b'v' => {
                s.invert = true;
                j += 1;
            }
            b'E' => {
                matcher_letters.push('E');
                s.kind = Kind::Ere;
                j += 1;
            }
            b'F' => {
                matcher_letters.push('F');
                s.kind = Kind::Fixed;
                j += 1;
            }
            b'G' => {
                matcher_letters.push('G');
                s.kind = Kind::Bre;
                j += 1;
            }
            b'P' => {
                matcher_letters.push('P');
                s.kind = Kind::Pcre;
                j += 1;
            }
            b'i' => {
                s.ignore_case = true;
                j += 1;
            }
            b'w' => {
                s.word_regexp = true;
                j += 1;
            }
            b'x' => {
                s.line_regexp = true;
                j += 1;
            }
            b'z' => {
                s.null_data = true;
                j += 1;
            }
            b'n' => {
                s.line_number = true;
                j += 1;
            }
            b'b' => {
                s.byte_offset = true;
                j += 1;
            }
            b'o' => {
                s.only_matching = true;
                j += 1;
            }
            b'c' => {
                s.count = true;
                j += 1;
            }
            b'q' => {
                s.quiet = true;
                j += 1;
            }
            b's' => {
                s.suppress_messages = true;
                j += 1;
            }
            b'H' => {
                // Apple 批次 AA（N1）：-h 粘滞——显式 -h 后 -H 不可覆盖
                // （Apple hflag 恒胜，实测 -h -H / -H -h 均无文件名前缀）。
                if cfg!(target_vendor = "apple") {
                    if s.with_filename != Some(false) {
                        s.with_filename = Some(true);
                    }
                } else {
                    s.with_filename = Some(true);
                }
                j += 1;
            }
            b'h' => {
                s.with_filename = Some(false);
                j += 1;
            }
            b'l' => {
                s.list_mode = ListMode::WithMatch;
                j += 1;
            }
            b'L' => {
                s.list_mode = ListMode::WithoutMatch;
                j += 1;
            }
            b'a' => {
                s.binary_files = BinaryFiles::Text;
                j += 1;
            }
            b'I' => {
                s.binary_files = BinaryFiles::WithoutMatch;
                j += 1;
            }
            b'U' => {
                // Apple 批次 AA（N4）：-U 重置 binbehave 为 BINFILE_BIN
                // （实测 -aU→二进制消息、-Ua→文本、-IU→消息，顺序 last-wins）。
                // GNU 遗留选项：Unix 上实测无效果，接受并忽略。
                if cfg!(target_vendor = "apple") {
                    s.binary_files = BinaryFiles::Binary;
                }
                j += 1;
            }
            b'u' => {
                if cfg!(target_vendor = "apple") {
                    // Apple 批次 AA（M）：case 'u' → FILE_MMAP（man 页
                    // "no effect"），无警告。
                    s.filebehave = FileBehave::Mmap;
                } else {
                    // GNU 实测：遗留选项——每次出现一条警告（-s/-q 不抑制）。
                    warnings.push(U_OPTION_OBSOLETE.to_string());
                }
                j += 1;
            }
            b'T' => {
                s.initial_tab = true;
                j += 1;
            }
            b'Z' => {
                // GNU：-Z = null 分隔符；Apple 批次 AA（E）：-Z = gzip
                // 解压（man 页 -Z，filebehave=Gzip；AA-5 接线解压实现）。
                if cfg!(target_vendor = "apple") {
                    s.filebehave = FileBehave::Gzip;
                } else {
                    s.null_separator = true;
                }
                j += 1;
            }
            #[cfg(target_vendor = "apple")]
            b'J' => {
                s.filebehave = FileBehave::Bzip2;
                j += 1;
            }
            #[cfg(target_vendor = "apple")]
            b'M' => {
                s.filebehave = FileBehave::Lzma;
                j += 1;
            }
            #[cfg(target_vendor = "apple")]
            b'X' => {
                s.filebehave = FileBehave::Xz;
                j += 1;
            }
            b'r' => {
                // GNU 实测（H70/H70b）：`-r -R` 与 `-R -r` 均按 -R（跟随）语义——
                // 跟随标志粘滞：-r 不降级已有的 Some(true)。
                s.recursive.get_or_insert(false);
                s.directories = DirAction::Recurse;
                // Apple 批次 AA（N6b/N7，rdar 25930963）：-r 置 LINK_SKIP
                //（-p/-S/-O 未显式置位时）并强制文件名（Hflag）。
                if cfg!(target_vendor = "apple") {
                    if s.link == LinkBehave::Default {
                        s.link = LinkBehave::Skip;
                    }
                    s.force_names = true;
                }
                j += 1;
            }
            b'R' => {
                s.recursive = Some(true);
                s.directories = DirAction::Recurse;
                if cfg!(target_vendor = "apple") {
                    if s.link == LinkBehave::Default {
                        s.link = LinkBehave::Skip;
                    }
                    s.force_names = true;
                }
                j += 1;
            }
            b'V' => {
                s.version = true;
                // Apple 批次 AA（N15）：-V 即时退出——簇内剩余字符不再
                // 处理（parse_inner 循环顶检查 s.version 跳出）。
                #[cfg(target_vendor = "apple")]
                {
                    return Ok(());
                }
                #[cfg(not(target_vendor = "apple"))]
                {
                    j += 1;
                }
            }
            #[cfg(target_vendor = "apple")]
            b'y' => {
                // Apple 批次 AA（I）：-y 为 -i 的静默别名（忽略大小写）。
                s.ignore_case = true;
                j += 1;
            }
            #[cfg(target_vendor = "apple")]
            b'p' => {
                // Apple 批次 AA（N6b，rdar 25930963）：-p = LINK_SKIP。
                s.link = LinkBehave::Skip;
                j += 1;
            }
            #[cfg(target_vendor = "apple")]
            b'S' => {
                // Apple 批次 AA（N6b）：-S = LINK_READ（跟随符号链接）。
                s.link = LinkBehave::Read;
                j += 1;
            }
            #[cfg(target_vendor = "apple")]
            b'O' => {
                // Apple 批次 AA（N6b）：-O = LINK_EXPLICIT（仅显式操作数）。
                s.link = LinkBehave::Explicit;
                j += 1;
            }
            #[cfg(target_vendor = "apple")]
            b'0'..=b'9' => {
                // Apple 批次 AA（N14，grep_full.c case '0'-'9'）：簇内上下文
                // 数字累加——簇首字符或前一字符非数字 → 重置累加；否则溢出
                // 检查（LLONG_MAX/10-1 → "Result too large"）后累加。
                // Aflag=Bflag 直接赋值（顺序敏感，N13）。
                let d = u64::from(c - b'0');
                if j == 0 || !lastc.is_ascii_digit() {
                    *opt_a = Some(d);
                    *opt_b = Some(d);
                } else {
                    let cur = opt_a.unwrap_or(0);
                    if cur > (i64::MAX as u64) / 10 - 1 {
                        return Err(ParseError::msg("Result too large", false));
                    }
                    // cur ≤ LLONG_MAX/10-1 ⇒ cur*10+d 不溢出 u64。
                    let v = cur * 10 + d;
                    *opt_a = Some(v);
                    *opt_b = Some(v);
                }
                j += 1;
            }
            other => {
                // Apple 批次 AA（L）：getopt 消息文案——无引号。
                #[cfg(target_vendor = "apple")]
                return Err(ParseError::msg(
                    format!("invalid option -- {}", other as char),
                    true,
                ));
                #[cfg(not(target_vendor = "apple"))]
                return Err(ParseError::msg(
                    format!("invalid option -- '{}'", other as char),
                    true,
                ));
            }
        }
        // Apple 批次 AA（grep_full.c L704）：逐字符更新 lastc。
        *lastc = c;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
// Apple 构建：opt_c 恒不写（-C 直接置 A/B，N13）——GNU 构建必需。
#[allow(unused_variables)]
fn apply_short_arg(
    c: u8,
    value: &[u8],
    s: &mut Settings,
    opt_a: &mut Option<u64>,
    opt_b: &mut Option<u64>,
    opt_c: &mut Option<u64>,
) -> Result<(), ParseError> {
    match c {
        b'e' => s
            .pattern_sources
            .push(PatternSource::Inline(value.to_vec())),
        b'f' => {
            let path = value.to_vec();
            // GNU case 'f'：循环内即读（`-` 除外——stdin 归 runner）
            let data = if value == b"-" {
                None
            } else {
                Some(read_pattern_file(&path)?)
            };
            s.pattern_sources
                .push(PatternSource::File(OsStringExt::from_vec(path), data));
        }
        #[cfg(target_vendor = "apple")]
        b'm' => {
            // Apple 批次 AA（A）：≤0 → dump 模式（m_dump）；消息文案与
            // GNU 不同（无 "{value}: invalid..." 前缀）。
            let (mc, dump) = parse_max_count_apple(value)?;
            s.max_count = mc;
            s.m_dump = dump;
        }
        #[cfg(not(target_vendor = "apple"))]
        b'm' => s.max_count = Some(parse_max_count(value)?),
        #[cfg(target_vendor = "apple")]
        b'A' => *opt_a = Some(parse_context_arg_apple(value)?),
        #[cfg(target_vendor = "apple")]
        b'B' => *opt_b = Some(parse_context_arg_apple(value)?),
        #[cfg(target_vendor = "apple")]
        b'C' => {
            // Apple 批次 AA（N13）：-C 同时置 A/B（后覆盖先，顺序敏感）。
            let v = parse_context_arg_apple(value)?;
            *opt_a = Some(v);
            *opt_b = Some(v);
        }
        #[cfg(not(target_vendor = "apple"))]
        b'A' => *opt_a = Some(parse_context_arg(value)?),
        #[cfg(not(target_vendor = "apple"))]
        b'B' => *opt_b = Some(parse_context_arg(value)?),
        #[cfg(not(target_vendor = "apple"))]
        b'C' => *opt_c = Some(parse_context_arg(value)?),
        #[cfg(target_vendor = "apple")]
        b'd' => {
            let act = parse_dir_action_apple(value, "--directories")?;
            s.directories = act;
            // Apple 批次 AA（N7）：-d recurse 强制文件名 + LINK_SKIP（未显式置位时）。
            if act == DirAction::Recurse {
                if s.link == LinkBehave::Default {
                    s.link = LinkBehave::Skip;
                }
                s.force_names = true;
            }
        }
        #[cfg(not(target_vendor = "apple"))]
        b'd' => s.directories = parse_dir_action(value, "--directories")?,
        #[cfg(target_vendor = "apple")]
        b'D' => s.devices = parse_device_action_apple(value)?,
        #[cfg(not(target_vendor = "apple"))]
        b'D' => s.devices = parse_device_action(value)?,
        _ => unreachable!(),
    }
    Ok(())
}

/// 长选项参数形态（GNU long_options 表 has_arg）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArgKind {
    None,
    Required,
    Optional,
}

/// glibc getopt_long 等价折叠单位：同 (canon, kind) 的多个表项在缩写
/// 消解时视为同一选项（GNU 3.11 实测：--col/--colo 解析、--f 歧义列表
/// 排除 fixed-strings——fixed-regexp/fixed-strings 同 val 同形态）。
#[derive(Debug, Clone, Copy)]
struct LongOpt {
    name: &'static str,
    kind: ArgKind,
    canon: &'static str,
}

/// GNU grep 3.11 src/grep.c `long_options` 声明序（源码核对 + 歧义列表
/// 实测互证）。表序仅影响歧义列表枚举序（同列表候选必共享首字符）。
const LONG_OPTS: &[LongOpt] = &[
    LongOpt {
        name: "basic-regexp",
        kind: ArgKind::None,
        canon: "bre",
    },
    LongOpt {
        name: "extended-regexp",
        kind: ArgKind::None,
        canon: "ere",
    },
    LongOpt {
        name: "fixed-regexp",
        kind: ArgKind::None,
        canon: "fixed",
    },
    LongOpt {
        name: "fixed-strings",
        kind: ArgKind::None,
        canon: "fixed",
    },
    LongOpt {
        name: "perl-regexp",
        kind: ArgKind::None,
        canon: "pcre",
    },
    LongOpt {
        name: "after-context",
        kind: ArgKind::Required,
        canon: "after",
    },
    LongOpt {
        name: "before-context",
        kind: ArgKind::Required,
        canon: "before",
    },
    LongOpt {
        name: "binary-files",
        kind: ArgKind::Required,
        canon: "binary-files",
    },
    LongOpt {
        name: "byte-offset",
        kind: ArgKind::None,
        canon: "byte-offset",
    },
    LongOpt {
        name: "context",
        kind: ArgKind::Required,
        canon: "context",
    },
    LongOpt {
        name: "color",
        kind: ArgKind::Optional,
        canon: "color",
    },
    LongOpt {
        name: "colour",
        kind: ArgKind::Optional,
        canon: "color",
    },
    LongOpt {
        name: "count",
        kind: ArgKind::None,
        canon: "count",
    },
    LongOpt {
        name: "devices",
        kind: ArgKind::Required,
        canon: "devices",
    },
    LongOpt {
        name: "directories",
        kind: ArgKind::Required,
        canon: "directories",
    },
    LongOpt {
        name: "exclude",
        kind: ArgKind::Required,
        canon: "exclude",
    },
    LongOpt {
        name: "exclude-from",
        kind: ArgKind::Required,
        canon: "exclude-from",
    },
    LongOpt {
        name: "exclude-dir",
        kind: ArgKind::Required,
        canon: "exclude-dir",
    },
    LongOpt {
        name: "file",
        kind: ArgKind::Required,
        canon: "file",
    },
    LongOpt {
        name: "files-with-matches",
        kind: ArgKind::None,
        canon: "files-with-matches",
    },
    LongOpt {
        name: "files-without-match",
        kind: ArgKind::None,
        canon: "files-without-match",
    },
    LongOpt {
        name: "group-separator",
        kind: ArgKind::Required,
        canon: "group-separator",
    },
    LongOpt {
        name: "help",
        kind: ArgKind::None,
        canon: "help",
    },
    LongOpt {
        name: "include",
        kind: ArgKind::Required,
        canon: "include",
    },
    LongOpt {
        name: "ignore-case",
        kind: ArgKind::None,
        canon: "ignore-case",
    },
    LongOpt {
        name: "no-ignore-case",
        kind: ArgKind::None,
        canon: "no-ignore-case",
    },
    LongOpt {
        name: "initial-tab",
        kind: ArgKind::None,
        canon: "initial-tab",
    },
    LongOpt {
        name: "label",
        kind: ArgKind::Required,
        canon: "label",
    },
    LongOpt {
        name: "line-buffered",
        kind: ArgKind::None,
        canon: "line-buffered",
    },
    LongOpt {
        name: "line-number",
        kind: ArgKind::None,
        canon: "line-number",
    },
    LongOpt {
        name: "line-regexp",
        kind: ArgKind::None,
        canon: "line-regexp",
    },
    LongOpt {
        name: "max-count",
        kind: ArgKind::Required,
        canon: "max-count",
    },
    LongOpt {
        name: "no-filename",
        kind: ArgKind::None,
        canon: "no-filename",
    },
    LongOpt {
        name: "no-group-separator",
        kind: ArgKind::None,
        canon: "no-group-separator",
    },
    LongOpt {
        name: "no-messages",
        kind: ArgKind::None,
        canon: "no-messages",
    },
    LongOpt {
        name: "null",
        kind: ArgKind::None,
        canon: "null",
    },
    LongOpt {
        name: "null-data",
        kind: ArgKind::None,
        canon: "null-data",
    },
    LongOpt {
        name: "only-matching",
        kind: ArgKind::None,
        canon: "only-matching",
    },
    LongOpt {
        name: "quiet",
        kind: ArgKind::None,
        canon: "quiet",
    },
    LongOpt {
        name: "recursive",
        kind: ArgKind::None,
        canon: "recursive",
    },
    LongOpt {
        name: "dereference-recursive",
        kind: ArgKind::None,
        canon: "dereference-recursive",
    },
    LongOpt {
        name: "regexp",
        kind: ArgKind::Required,
        canon: "regexp",
    },
    LongOpt {
        name: "invert-match",
        kind: ArgKind::None,
        canon: "invert-match",
    },
    LongOpt {
        name: "silent",
        kind: ArgKind::None,
        canon: "quiet",
    },
    LongOpt {
        name: "text",
        kind: ArgKind::None,
        canon: "text",
    },
    LongOpt {
        name: "binary",
        kind: ArgKind::None,
        canon: "binary",
    },
    LongOpt {
        name: "unix-byte-offsets",
        kind: ArgKind::None,
        canon: "unix-byte-offsets",
    },
    LongOpt {
        name: "version",
        kind: ArgKind::None,
        canon: "version",
    },
    LongOpt {
        name: "with-filename",
        kind: ArgKind::None,
        canon: "with-filename",
    },
    LongOpt {
        name: "word-regexp",
        kind: ArgKind::None,
        canon: "word-regexp",
    },
    // Apple 批次 AA（N6a/N6c/E，grep_full.c long_options 表）：Apple 独有
    // 长选项（man 页文档化）。表尾追加——仅影响歧义列表枚举序（Apple
    // 歧义消息不含列表，不可观测；前缀匹配行为如实保留）。
    #[cfg(target_vendor = "apple")]
    LongOpt {
        name: "mmap",
        kind: ArgKind::None,
        canon: "mmap",
    },
    #[cfg(target_vendor = "apple")]
    LongOpt {
        name: "include-dir",
        kind: ArgKind::Required,
        canon: "include-dir",
    },
    #[cfg(target_vendor = "apple")]
    LongOpt {
        name: "bz2decompress",
        kind: ArgKind::None,
        canon: "bz2decompress",
    },
    #[cfg(target_vendor = "apple")]
    LongOpt {
        name: "lzma",
        kind: ArgKind::None,
        canon: "lzma",
    },
    #[cfg(target_vendor = "apple")]
    LongOpt {
        name: "xz",
        kind: ArgKind::None,
        canon: "xz",
    },
    #[cfg(target_vendor = "apple")]
    LongOpt {
        name: "decompress",
        kind: ArgKind::None,
        canon: "decompress",
    },
];

#[allow(clippy::too_many_arguments)]
// Apple 构建：opt_c 恒不写（--context 早分支 + A/B 直接赋值，N5/N13）。
#[allow(unused_variables)]
fn parse_long(
    argv: &[OsString],
    i: usize,
    s: &mut Settings,
    matcher_letters: &mut Vec<char>,
    opt_a: &mut Option<u64>,
    opt_b: &mut Option<u64>,
    opt_c: &mut Option<u64>,
    warnings: &mut Vec<String>,
) -> Result<usize, ParseError> {
    let arg = &argv[i];
    let bytes = arg.as_bytes();
    // bytes 以 "--" 开头；token 为完整原文（含 `=值`）——glibc 实测：
    // 歧义/未知消息回显完整 token（`--excl=x` → `option '--excl=x' ...`）
    let token = String::from_utf8_lossy(&bytes[2..]).into_owned();
    let (name, attached): (&[u8], Option<&[u8]>) = match bytes[2..].iter().position(|&b| b == b'=')
    {
        Some(p) => (&bytes[2..2 + p], Some(&bytes[2 + p + 1..])),
        None => (&bytes[2..], None),
    };
    let name_str = String::from_utf8_lossy(name).into_owned();

    // glibc getopt_long 消解（实测 + GNU 3.11 源码核对）：精确名优先；
    // 否则按表序前缀匹配；全部匹配同 (canon, kind) → 等价折叠取首个；
    // 否则歧义（列表排除与首匹配等价项，首匹配保留）。
    let mut matches: Vec<usize> = Vec::new();
    if let Some(idx) = LONG_OPTS.iter().position(|o| o.name == name_str.as_str()) {
        matches.push(idx);
    } else {
        for (idx, o) in LONG_OPTS.iter().enumerate() {
            if o.name.starts_with(name_str.as_str()) {
                matches.push(idx);
            }
        }
    }
    let entry: &LongOpt = match matches.len() {
        0 => {
            // Apple 批次 AA（L，实测）：反引号前缀 + 单引号后缀，回显完整
            // token（含 `=值`）；GNU 两侧单引号。
            #[cfg(target_vendor = "apple")]
            return Err(ParseError::msg(
                format!("unrecognized option `--{token}'"),
                true,
            ));
            #[cfg(not(target_vendor = "apple"))]
            return Err(ParseError::msg(
                format!("unrecognized option '--{token}'"),
                true,
            ));
        }
        1 => &LONG_OPTS[matches[0]],
        _ => {
            let first = &LONG_OPTS[matches[0]];
            let equiv = |idx: usize| {
                let o = &LONG_OPTS[idx];
                o.kind == first.kind && o.canon == first.canon
            };
            if matches.iter().all(|&idx| equiv(idx)) {
                first
            } else {
                // Apple 批次 AA（L，实测）：歧义消息仅回显选项名部分
                //（--excl=x → "option `--excl' is ambiguous"，无
                // possibilities 列表）。
                #[cfg(target_vendor = "apple")]
                return Err(ParseError::msg(
                    format!("option `--{name_str}' is ambiguous"),
                    true,
                ));
                #[cfg(not(target_vendor = "apple"))]
                {
                    let mut list: Vec<String> = Vec::new();
                    for (n, &idx) in matches.iter().enumerate() {
                        if n > 0 && equiv(idx) {
                            continue;
                        }
                        list.push(format!("'--{}'", LONG_OPTS[idx].name));
                    }
                    return Err(ParseError::msg(
                        format!(
                            "option '--{token}' is ambiguous; possibilities: {}",
                            list.join(" ")
                        ),
                        true,
                    ));
                }
            }
        }
    };
    let resolved = entry.name;

    // Apple 批次 AA（N5，grep_full.c case 'C' optarg==NULL 实测）：
    // --context 可选参数——无 `=值` → A=B=2，且不消费下一 argv
    //（optional_argument 语义；--context needle 中 needle 为模式）。
    // 置于值消费之前（表形态保持 Required 以兼容 GNU 侧语义）。
    #[cfg(target_vendor = "apple")]
    if resolved == "context" && attached.is_none() {
        *opt_a = Some(2);
        *opt_b = Some(2);
        return Ok(i + 1);
    }

    // getopt_long 语义：必需值可来自下一 argv（空格形式）——该参数被消费，
    // 不再作为位置参数处理（N04 差分发现修复）；以 '-' 开头的值也按原样
    // 消费（GNU 实测：`--label -n` → label="-n"）。可选值仅 `=` 形式。
    let mut consumed = 1usize;
    let value: Option<Vec<u8>> = match entry.kind {
        ArgKind::None => {
            if attached.is_some() {
                // Apple 批次 AA（L，实测）：反引号 + 解析后全名。
                #[cfg(target_vendor = "apple")]
                return Err(ParseError::msg(
                    format!("option `--{resolved}' doesn't allow an argument"),
                    true,
                ));
                #[cfg(not(target_vendor = "apple"))]
                return Err(ParseError::msg(
                    format!("option '--{resolved}' doesn't allow an argument"),
                    true,
                ));
            }
            None
        }
        ArgKind::Required => match attached {
            Some(v) => Some(v.to_vec()),
            None => {
                if i + 1 < argv.len() {
                    consumed = 2;
                    Some(argv[i + 1].as_bytes().to_vec())
                } else {
                    // Apple 批次 AA（L，实测）：反引号 + 解析后全名。
                    #[cfg(target_vendor = "apple")]
                    return Err(ParseError::msg(
                        format!("option `--{resolved}' requires an argument"),
                        true,
                    ));
                    #[cfg(not(target_vendor = "apple"))]
                    return Err(ParseError::msg(
                        format!("option '--{resolved}' requires an argument"),
                        true,
                    ));
                }
            }
        },
        ArgKind::Optional => attached.map(|v| v.to_vec()),
    };

    match resolved {
        "extended-regexp" => {
            matcher_letters.push('E');
            s.kind = Kind::Ere;
        }
        "basic-regexp" => {
            matcher_letters.push('G');
            s.kind = Kind::Bre;
        }
        "fixed-strings" | "fixed-regexp" => {
            matcher_letters.push('F');
            s.kind = Kind::Fixed;
        }
        "perl-regexp" => {
            matcher_letters.push('P');
            s.kind = Kind::Pcre;
        }
        "regexp" => s
            .pattern_sources
            .push(PatternSource::Inline(value.unwrap())),
        "file" => {
            let path = value.unwrap().to_vec();
            let data = if &path == b"-" {
                None
            } else {
                Some(read_pattern_file(&path)?)
            };
            s.pattern_sources
                .push(PatternSource::File(OsStringExt::from_vec(path), data));
        }
        "ignore-case" => s.ignore_case = true,
        "no-ignore-case" => s.ignore_case = false,
        "word-regexp" => s.word_regexp = true,
        "line-regexp" => s.line_regexp = true,
        "null-data" => s.null_data = true,
        "no-messages" => s.suppress_messages = true,
        "invert-match" => s.invert = true,
        "version" => s.version = true,
        "help" => {
            // Apple 批次 AA（N15，实测）：--help 即时 usage()（stderr +
            // rc2；grep_full.c case HELP_OPT → default → usage()，早于后续
            // 参数处理——实测 --help --bogus / --help -f 缺失 → 仅 usage）。
            // GNU 侧实测后置（循环后检查，stdout 帮助 rc0）。
            #[cfg(target_vendor = "apple")]
            {
                return Err(ParseError {
                    message: String::new(),
                    raw: None,
                    usage: true,
                    code: 2,
                    warnings: Vec::new(),
                });
            }
            #[cfg(not(target_vendor = "apple"))]
            {
                s.help = true;
            }
        }
        "max-count" => {
            let v = value.unwrap();
            // Apple 批次 AA（A）：≤0 → dump 模式；消息文案与 GNU 不同。
            #[cfg(target_vendor = "apple")]
            {
                let (mc, dump) = parse_max_count_apple(&v)?;
                s.max_count = mc;
                s.m_dump = dump;
            }
            #[cfg(not(target_vendor = "apple"))]
            {
                s.max_count = Some(parse_max_count(&v)?);
            }
        }
        "before-context" => {
            #[cfg(target_vendor = "apple")]
            {
                *opt_b = Some(parse_context_arg_apple(&value.unwrap())?);
            }
            #[cfg(not(target_vendor = "apple"))]
            {
                *opt_b = Some(parse_context_arg(&value.unwrap())?);
            }
        }
        "after-context" => {
            #[cfg(target_vendor = "apple")]
            {
                *opt_a = Some(parse_context_arg_apple(&value.unwrap())?);
            }
            #[cfg(not(target_vendor = "apple"))]
            {
                *opt_a = Some(parse_context_arg(&value.unwrap())?);
            }
        }
        "context" => {
            #[cfg(target_vendor = "apple")]
            {
                // Apple 批次 AA（N5/N13）：--context=v → A/B 直接赋值
                //（无值形态已在早分支处理）。
                let v = parse_context_arg_apple(&value.unwrap())?;
                *opt_a = Some(v);
                *opt_b = Some(v);
            }
            #[cfg(not(target_vendor = "apple"))]
            {
                *opt_c = Some(parse_context_arg(&value.unwrap())?);
            }
        }
        "line-number" => s.line_number = true,
        "byte-offset" => s.byte_offset = true,
        "line-buffered" => s.line_buffered = true,
        "with-filename" => {
            // Apple 批次 AA（N1）：-h 粘滞——显式 --no-filename 后
            // --with-filename 不可覆盖（hflag 恒胜）。
            if cfg!(target_vendor = "apple") {
                if s.with_filename != Some(false) {
                    s.with_filename = Some(true);
                }
            } else {
                s.with_filename = Some(true);
            }
        }
        "no-filename" => s.with_filename = Some(false),
        "only-matching" => s.only_matching = true,
        "quiet" | "silent" => s.quiet = true,
        "label" => s.label = Some(value.unwrap()),
        "binary-files" => {
            let v = value.unwrap();
            #[cfg(target_vendor = "apple")]
            {
                // Apple 批次 AA（K，grep_full.c BIN_OPT）：strcasecmp 精确
                // 匹配（无缩写）；非法 → rc2 "unknown --binary-files option"
                //（errx 无 usage）。
                if v.eq_ignore_ascii_case(b"binary") {
                    s.binary_files = BinaryFiles::Binary;
                } else if v.eq_ignore_ascii_case(b"without-match") {
                    s.binary_files = BinaryFiles::WithoutMatch;
                } else if v.eq_ignore_ascii_case(b"text") {
                    s.binary_files = BinaryFiles::Text;
                } else {
                    return Err(ParseError::msg("unknown --binary-files option", false));
                }
            }
            #[cfg(not(target_vendor = "apple"))]
            {
                s.binary_files = match v.as_slice() {
                    b"binary" => BinaryFiles::Binary,
                    b"text" => BinaryFiles::Text,
                    b"without-match" => BinaryFiles::WithoutMatch,
                    _ => return Err(ParseError::msg("unknown binary-files type", false)),
                };
            }
        }
        "text" => s.binary_files = BinaryFiles::Text,
        "directories" => {
            #[cfg(target_vendor = "apple")]
            {
                let act = parse_dir_action_apple(&value.unwrap(), "--directories")?;
                s.directories = act;
                // Apple 批次 AA（N7）：-d recurse 强制文件名 + LINK_SKIP（未显式置位时）。
                if act == DirAction::Recurse {
                    if s.link == LinkBehave::Default {
                        s.link = LinkBehave::Skip;
                    }
                    s.force_names = true;
                }
            }
            #[cfg(not(target_vendor = "apple"))]
            {
                s.directories = parse_dir_action(&value.unwrap(), "--directories")?;
            }
        }
        "devices" => {
            #[cfg(target_vendor = "apple")]
            {
                s.devices = parse_device_action_apple(&value.unwrap())?;
            }
            #[cfg(not(target_vendor = "apple"))]
            {
                s.devices = parse_device_action(&value.unwrap())?;
            }
        }
        "recursive" => {
            // 同短选项 -r：跟随标志粘滞（H70b 实测）
            s.recursive.get_or_insert(false);
            s.directories = DirAction::Recurse;
            // Apple 批次 AA（N6b/N7，rdar 25930963）：LINK_SKIP（未显式置位时）+ 强制文件名。
            if cfg!(target_vendor = "apple") {
                if s.link == LinkBehave::Default {
                    s.link = LinkBehave::Skip;
                }
                s.force_names = true;
            }
        }
        "dereference-recursive" => {
            s.recursive = Some(true);
            s.directories = DirAction::Recurse;
            // Apple 批次 AA：GNU 超集选项——按 -R 语义施加副作用（豁免登记）。
            if cfg!(target_vendor = "apple") {
                if s.link == LinkBehave::Default {
                    s.link = LinkBehave::Skip;
                }
                s.force_names = true;
            }
        }
        "include" => s.includes.push(value.unwrap()),
        "exclude" => s.excludes.push(value.unwrap()),
        "exclude-dir" => s.exclude_dirs.push(value.unwrap()),
        "exclude-from" => s.exclude_from.push(OsStringExt::from_vec(value.unwrap())),
        "files-without-match" => s.list_mode = ListMode::WithoutMatch,
        "files-with-matches" => s.list_mode = ListMode::WithMatch,
        "count" => s.count = true,
        "initial-tab" => s.initial_tab = true,
        "null" => s.null_separator = true,
        "group-separator" => s.group_sep = GroupSep::Custom(value.unwrap()),
        "no-group-separator" => s.group_sep = GroupSep::None,
        "color" | "colour" => {
            // GNU 实测（probeC1 C31–C39）：值大小写不敏感别名——
            // always/yes/force → 恒着色；never/no/none → 恒不着色；
            // auto/tty/if-tty → auto；非法 → show_help → 帮助 + rc0
            //（怪癖；解析错误仍优先——help 于循环后检查）。
            // Apple 批次 AA（G，grep_full.c COLOR_OPT）：非法值 → rc2
            // "unknown --color option"（errx 无 usage；别名集与 GNU 相同）。
            match attached {
                Some(v) => {
                    if cfg!(target_vendor = "apple") {
                        if color::parse_when(v).is_some() {
                            s.color_when = Some(v.to_vec());
                        } else {
                            return Err(ParseError::msg("unknown --color option", false));
                        }
                    } else {
                        match color::parse_when(v) {
                            Some(_) => s.color_when = Some(v.to_vec()),
                            None => s.help = true,
                        }
                    }
                }
                None => s.color_when = Some(b"auto".to_vec()),
            }
        }
        "binary" => {
            // Apple 批次 AA（N4）：--binary 映射 'U'——重置 binbehave 为
            // BINFILE_BIN（grep_full.c long_options）；GNU 侧实测无操作。
            if cfg!(target_vendor = "apple") {
                s.binary_files = BinaryFiles::Binary;
            }
        }
        "unix-byte-offsets" => {
            if cfg!(target_vendor = "apple") {
                // Apple 批次 AA（M）：映射 'u' → FILE_MMAP（man 页 "no
                // effect"），无警告。
                s.filebehave = FileBehave::Mmap;
            } else {
                warnings.push(U_OPTION_OBSOLETE.to_string());
            }
        }
        #[cfg(target_vendor = "apple")]
        "mmap" => s.filebehave = FileBehave::Mmap,
        #[cfg(target_vendor = "apple")]
        "include-dir" => s.include_dirs.push(value.unwrap()),
        #[cfg(target_vendor = "apple")]
        "bz2decompress" => s.filebehave = FileBehave::Bzip2,
        #[cfg(target_vendor = "apple")]
        "lzma" => s.filebehave = FileBehave::Lzma,
        #[cfg(target_vendor = "apple")]
        "xz" => s.filebehave = FileBehave::Xz,
        #[cfg(target_vendor = "apple")]
        "decompress" => s.filebehave = FileBehave::Gzip,
        other => unreachable!("long option table entry not handled: {other}"),
    }
    Ok(i + consumed)
}

/// `-m` 数值：strtoul 式。前导空白、可选符号、必需数字；尾部杂符 →
/// `invalid max count`（不回显）；负数/溢出 → u64::MAX（无限）。
/// GNU 专属（Apple 语义见 parse_max_count_apple）。
#[cfg(not(target_vendor = "apple"))]
fn parse_max_count(value: &[u8]) -> Result<u64, ParseError> {
    let mut v = value;
    while v.first() == Some(&b' ') || v.first() == Some(&b'\t') {
        v = &v[1..];
    }
    let negative = v.first() == Some(&b'-');
    if negative || v.first() == Some(&b'+') {
        v = &v[1..];
    }
    let mut n: u64 = 0;
    let mut digits = 0;
    for &d in v {
        if !d.is_ascii_digit() {
            break;
        }
        digits += 1;
        n = n.saturating_mul(10).saturating_add(u64::from(d - b'0'));
    }
    if digits == 0 || !v[digits as usize..].is_empty() {
        return Err(ParseError::msg("invalid max count", false));
    }
    Ok(if negative { u64::MAX } else { n })
}

/// `-A/-B/-C` 数值：前导空白可；可选 `+`；必需数字；无尾部杂符；负数非法。
/// 错误消息回显原始参数。溢出饱和到 u64::MAX（窗口由实际数据界定）。
/// GNU 专属（Apple 语义见 parse_context_arg_apple）。
#[cfg(not(target_vendor = "apple"))]
fn parse_context_arg(value: &[u8]) -> Result<u64, ParseError> {
    let err = || {
        ParseError::msg(
            format!(
                "{}: invalid context length argument",
                String::from_utf8_lossy(value)
            ),
            false,
        )
    };
    let mut v = value;
    while v.first() == Some(&b' ') || v.first() == Some(&b'\t') {
        v = &v[1..];
    }
    if v.first() == Some(&b'-') {
        return Err(err());
    }
    if v.first() == Some(&b'+') {
        v = &v[1..];
    }
    let mut n: u64 = 0;
    let mut digits = 0;
    for &d in v {
        if !d.is_ascii_digit() {
            break;
        }
        digits += 1;
        n = n.saturating_mul(10).saturating_add(u64::from(d - b'0'));
    }
    if digits == 0 || !v[digits as usize..].is_empty() {
        return Err(err());
    }
    Ok(n)
}

/// GNU gnulib quotearg `locale_quoting_style` 实测处置（lib/quotearg.c 源码
/// 核对 + 字节对照，D8 附带）：
/// - 外Quote：UTF-8 locale → ‘（U+2018）/’（U+2019）；否则 ASCII '。
/// - 值内右 quote 子序列 → `\` + 右 quote（ASCII ' 在 UTF-8 locale 下非
///   右 quote → 原样）。
/// - `\\` → `\\`；\a\b\f\n\r\t\v → 命定转义；其余不可打印 → 三位八进制
///   `\ooo`（逐字节）；可打印 ASCII（0x20..0x7e）→ 原样。
/// - UTF-8 locale：合法多字节序列（iswprint 可打印假设——病态控制宽字符
///   分叉登记）→ 原样；非法/不完整字节 → 逐字节八进制。
/// - 单字节 locale（C/POSIX）：≥ 0x80 与控制字节一律八进制。
///
/// GNU 专属（Apple -d/-D 无 argmatch 引用，见 parse_dir_action_apple）。
#[cfg(not(target_vendor = "apple"))]
fn quote_locale(value: &[u8]) -> Vec<u8> {
    let utf8 = crate::engine::pcre::locale_is_utf8();
    let (left, right): (&[u8], &[u8]) = if utf8 {
        ("\u{2018}".as_bytes(), "\u{2019}".as_bytes())
    } else {
        (b"'", b"'")
    };
    let mut out: Vec<u8> = Vec::with_capacity(value.len() + 8);
    out.extend_from_slice(left);
    let mut i = 0;
    while i < value.len() {
        // 右 quote 子序列 → 反斜杠转义
        if value.len() - i >= right.len() && &value[i..i + right.len()] == right {
            out.push(b'\\');
            out.extend_from_slice(right);
            i += right.len();
            continue;
        }
        let c = value[i];
        let esc: Option<&str> = match c {
            0x07 => Some("\\a"),
            0x08 => Some("\\b"),
            0x0C => Some("\\f"),
            b'\n' => Some("\\n"),
            b'\r' => Some("\\r"),
            b'\t' => Some("\\t"),
            0x0B => Some("\\v"),
            b'\\' => Some("\\\\"),
            _ => None,
        };
        if let Some(e) = esc {
            out.extend_from_slice(e.as_bytes());
            i += 1;
            continue;
        }
        if (0x20..0x7f).contains(&c) {
            // 可打印 ASCII（' ' 已由右 quote 分支处理）
            out.push(c);
            i += 1;
            continue;
        }
        if utf8 && c >= 0x80 {
            // UTF-8 多字节解码：合法 → 原样；非法/不完整 → 逐字节八进制
            match utf8_len(value, i) {
                Some(n) => {
                    out.extend_from_slice(&value[i..i + n]);
                    i += n;
                }
                None => {
                    write_octal(&mut out, c);
                    i += 1;
                }
            }
            continue;
        }
        // 控制字节 / DEL / 单字节 locale 的 ≥0x80 → 八进制
        write_octal(&mut out, c);
        i += 1;
    }
    out.extend_from_slice(right);
    out
}

/// UTF-8 序列长度（自 `i`）：合法完整序列 → Some(len)；非法/不完整/
/// 过long/SUR → None（glibc mbrtowc EILSEQ/EINVAL 路径近似：该字节八进制）。
#[cfg(not(target_vendor = "apple"))]
fn utf8_len(p: &[u8], i: usize) -> Option<usize> {
    let b0 = p[i];
    let n = if b0 < 0x80 {
        1
    } else if b0 & 0xE0 == 0xC0 {
        2
    } else if b0 & 0xF0 == 0xE0 {
        3
    } else if b0 & 0xF8 == 0xF0 {
        4
    } else {
        return None;
    };
    if i + n > p.len() {
        return None;
    }
    // 后续字节须为 10xxxxxx
    for &b in &p[i + 1..i + n] {
        if b & 0xC0 != 0x80 {
            return None;
        }
    }
    // 过long/SUR 形式拒绝（glibc mbrtowc EILSEQ 近似）
    match n {
        2 if b0 < 0xC2 => return None,
        3 if b0 == 0xE0 && p[i + 1] < 0xA0 => return None,
        3 if b0 == 0xED && p[i + 1] >= 0xA0 => return None, // SUR
        4 if b0 < 0xF1 => return None,
        4 if b0 == 0xF4 && p[i + 1] >= 0x90 => return None,
        _ => {}
    }
    Some(n)
}

#[cfg(not(target_vendor = "apple"))]
fn write_octal(out: &mut Vec<u8>, c: u8) {
    out.push(b'\\');
    out.push(b'0' + (c >> 6));
    out.push(b'0' + ((c >> 3) & 7));
    out.push(b'0' + (c & 7));
}

/// `-d`/`--directories` 动作解析：GNU argmatch 语义（lib/argmatch.c 源码
/// 核对 + 实测）——精确匹配优先（表序）；否则前缀匹配：唯一 → 采用；
/// 多个 → `ambiguous argument`；零个 → `invalid argument`。消息引用风格
/// 随 locale（`quote_locale`）；附 `Valid arguments are:` 列表；rc1 + Usage。
/// GNU 专属（Apple 无 argmatch 缩写/引用语义，见 parse_dir_action_apple）。
#[cfg(not(target_vendor = "apple"))]
fn parse_dir_action(value: &[u8], opt: &str) -> Result<DirAction, ParseError> {
    const ARGS: [&[u8]; 3] = [b"read", b"recurse", b"skip"];
    let action = |i: usize| match i {
        0 => DirAction::Read,
        1 => DirAction::Recurse,
        _ => DirAction::Skip,
    };
    for (i, a) in ARGS.iter().enumerate() {
        if *a == value {
            return Ok(action(i));
        }
    }
    let prefixes: Vec<usize> = (0..ARGS.len())
        .filter(|&i| ARGS[i].starts_with(value))
        .collect();
    let kind = match prefixes.len() {
        1 => return Ok(action(prefixes[0])),
        0 => "invalid",
        _ => "ambiguous",
    };
    let q = |v: &[u8]| String::from_utf8_lossy(&quote_locale(v)).into_owned();
    let opt_q = quote_locale(opt.as_bytes());
    Err(ParseError::with_code(
        format!(
            "{kind} argument {} for {}\nValid arguments are:\n  - {}\n  - {}\n  - {}",
            q(value),
            String::from_utf8_lossy(&opt_q),
            q(ARGS[0]),
            q(ARGS[1]),
            q(ARGS[2]),
        ),
        true,
        1, // GNU 实测：-d 非法值 rc=1（与 -D 的 rc=2 不一致，如实复现）
    ))
}

/// GNU 专属（Apple 消息文案不同，见 parse_device_action_apple）。
#[cfg(not(target_vendor = "apple"))]
fn parse_device_action(value: &[u8]) -> Result<DirAction, ParseError> {
    match value {
        b"read" => Ok(DirAction::Read),
        b"skip" => Ok(DirAction::Skip),
        _ => Err(ParseError::msg("unknown devices method", false)),
    }
}

// ---------------------------------------------------------------------------
// Apple 批次 AA 解析助手（grep_full.c 实测语义；GNU 侧用上方对应函数）
// ---------------------------------------------------------------------------

/// Apple 批次 AA（A，grep_full.c case 'm'）：`-m` 值解析。
/// strtoll base 10 + C 字符串语义（首个 NUL 截断）；前导 isspace 跳过；
/// 可选符号。错误分支（C 顺序）：
/// 1. 正溢出（ERANGE 且钳为 LLONG_MAX）→ "Result too large"；
/// 2. 无数字（EINVAL 且 0）→ "Invalid argument"；
/// 3. 尾部杂符（ep[0] != '\0'）→ "Invalid argument"（负溢出 LLONG_MIN
///    不触发分支 1——落入分支 3）；
/// 4. 值 ≤ 0 → dump 模式（None, true）："-1"/"0"/"-0"/负溢出均 dump。
#[cfg(target_vendor = "apple")]
fn parse_max_count_apple(value: &[u8]) -> Result<(Option<u64>, bool), ParseError> {
    let cstr = match value.iter().position(|&b| b == 0) {
        Some(p) => &value[..p],
        None => value,
    };
    let mut v = cstr;
    while matches!(
        v.first(),
        Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') | Some(&0x0b) | Some(&0x0c)
    ) {
        v = &v[1..];
    }
    let negative = v.first() == Some(&b'-');
    if matches!(v.first(), Some(b'+') | Some(b'-')) {
        v = &v[1..];
    }
    let limit: u64 = if negative {
        1_u64 << 63
    } else {
        i64::MAX as u64
    };
    let mut mag: u64 = 0;
    let mut overflow = false;
    let mut i = 0;
    while i < v.len() && v[i].is_ascii_digit() {
        let d = u64::from(v[i] - b'0');
        if mag > limit / 10 || (mag == limit / 10 && d > limit % 10) {
            overflow = true;
        }
        if !overflow {
            mag = mag * 10 + d;
        }
        i += 1;
    }
    // C 分支序：(ERANGE && LLONG_MAX) || (EINVAL && 0) → err(2, NULL)；
    // 然后尾部杂符 → EINVAL err(2, NULL)。
    if overflow && !negative {
        return Err(ParseError::msg("Result too large", false));
    }
    if i == 0 {
        return Err(ParseError::msg("Invalid argument", false));
    }
    if i < v.len() {
        // 尾部杂符（C 字符串已在首个 NUL 截断——此处 v[i] 必非 NUL）。
        return Err(ParseError::msg("Invalid argument", false));
    }
    if negative || mag == 0 {
        // mlimit ≤ 0 → dump 模式（全部行原样输出，lines 恒 0）。
        return Ok((None, true));
    }
    Ok((Some(mag), false))
}

/// Apple 批次 AA（N12，grep_full.c case 'A'/'B'/'C' 实测）：`-A/-B/-C` 值
/// 解析。strtoll base 10 + C 字符串语义；前导 isspace 跳过；可选符号。
/// 错误分支（C 顺序）：
/// 1. 溢出（ERANGE，正负号均然）→ "Result too large"；
/// 2. 无数字（EINVAL）→ "Invalid argument"；
/// 3. 尾部杂符 → "Invalid argument"；
/// 4. 负值（l < 0；"-0" 为 0 不负）→
///    "context argument must be non-negative: Invalid argument"。
#[cfg(target_vendor = "apple")]
fn parse_context_arg_apple(value: &[u8]) -> Result<u64, ParseError> {
    let cstr = match value.iter().position(|&b| b == 0) {
        Some(p) => &value[..p],
        None => value,
    };
    let mut v = cstr;
    while matches!(
        v.first(),
        Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') | Some(&0x0b) | Some(&0x0c)
    ) {
        v = &v[1..];
    }
    let negative = v.first() == Some(&b'-');
    if matches!(v.first(), Some(b'+') | Some(b'-')) {
        v = &v[1..];
    }
    let limit: u64 = if negative {
        1_u64 << 63
    } else {
        i64::MAX as u64
    };
    let mut mag: u64 = 0;
    let mut overflow = false;
    let mut i = 0;
    while i < v.len() && v[i].is_ascii_digit() {
        let d = u64::from(v[i] - b'0');
        if mag > limit / 10 || (mag == limit / 10 && d > limit % 10) {
            overflow = true;
        }
        if !overflow {
            mag = mag * 10 + d;
        }
        i += 1;
    }
    // C 顺序：ERANGE || EINVAL → err(2, NULL)；尾部杂符 → EINVAL err；
    // l < 0 → err(2, "context argument must be non-negative")。
    if overflow {
        return Err(ParseError::msg("Result too large", false));
    }
    if i == 0 {
        return Err(ParseError::msg("Invalid argument", false));
    }
    if i < v.len() {
        return Err(ParseError::msg("Invalid argument", false));
    }
    if negative && mag != 0 {
        return Err(ParseError::msg(
            "context argument must be non-negative: Invalid argument",
            false,
        ));
    }
    Ok(mag)
}

/// Apple 批次 AA（K，grep_full.c case 'd'）：strcasecmp 精确匹配（无缩写）；
/// 非法 → rc2 "unknown --directories option"（errx 无 usage）。
#[cfg(target_vendor = "apple")]
fn parse_dir_action_apple(value: &[u8], opt: &str) -> Result<DirAction, ParseError> {
    if value.eq_ignore_ascii_case(b"recurse") {
        Ok(DirAction::Recurse)
    } else if value.eq_ignore_ascii_case(b"skip") {
        Ok(DirAction::Skip)
    } else if value.eq_ignore_ascii_case(b"read") {
        Ok(DirAction::Read)
    } else {
        Err(ParseError::msg(format!("unknown {opt} option"), false))
    }
}

/// Apple 批次 AA（K，grep_full.c case 'D'）：仅 skip/read（无 recurse）；
/// 非法 → rc2 "unknown --devices option"。
#[cfg(target_vendor = "apple")]
fn parse_device_action_apple(value: &[u8]) -> Result<DirAction, ParseError> {
    if value.eq_ignore_ascii_case(b"skip") {
        Ok(DirAction::Skip)
    } else if value.eq_ignore_ascii_case(b"read") {
        Ok(DirAction::Read)
    } else {
        Err(ParseError::msg("unknown --devices option", false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(argv: &[&str]) -> Result<Settings, ParseError> {
        parse(&argv.iter().map(OsString::from).collect::<Vec<_>>(), false)
    }

    #[test]
    fn positional_pattern_and_files() {
        let s = p(&["hit", "f1", "f2"]).unwrap();
        assert_eq!(
            s.pattern_sources,
            vec![PatternSource::Inline(b"hit".to_vec())]
        );
        assert_eq!(s.files.len(), 2);
    }

    #[test]
    fn double_dash() {
        // T06：`-- -n` → 模式 "-n"
        let s = p(&["--", "-n"]).unwrap();
        assert_eq!(
            s.pattern_sources,
            vec![PatternSource::Inline(b"-n".to_vec())]
        );
    }

    #[test]
    fn lone_dash_is_pattern_when_first() {
        // 实测：`grep -` 以 "-" 为模式
        let s = p(&["-"]).unwrap();
        assert_eq!(
            s.pattern_sources,
            vec![PatternSource::Inline(b"-".to_vec())]
        );
    }

    #[test]
    fn e_flag_makes_positionals_files() {
        // 实测 T8：`grep x -e y pf` → x 是文件
        let s = p(&["x", "-e", "y", "pf"]).unwrap();
        assert!(
            s.pattern_sources
                .iter()
                .any(|ps| matches!(ps, PatternSource::Inline(v) if v == b"y"))
        );
        assert_eq!(s.files.len(), 2);
    }

    #[test]
    fn clustered_short_opts() {
        let s = p(&["-Fin", "a.b"]).unwrap();
        assert!(s.kind == Kind::Fixed && s.ignore_case && s.line_number);
    }

    #[test]
    fn attached_value_cluster() {
        let s = p(&["-nA2", "x"]).unwrap();
        assert!(s.line_number);
        assert_eq!(s.after, 2);
    }

    #[test]
    fn num_shorthand_with_tail() {
        // 实测：-2n ≡ -C2 -n
        let s = p(&["-2n", "x"]).unwrap();
        assert_eq!(s.before, 2);
        assert_eq!(s.after, 2);
        assert!(s.line_number);
    }

    #[test]
    fn conflicting_matchers() {
        // GNU 实测：两个不同字母即冲突；重复同字母允许。
        // Apple 批次 AA（N14）：grep_full.c case 'E'/'F'/'G' 为简单赋值——
        // 最后字母胜（无冲突报错）。
        #[cfg(not(target_vendor = "apple"))]
        {
            assert!(p(&["-EF", "x"]).is_err());
            assert!(p(&["-GE", "x"]).is_err());
            assert!(p(&["-P", "-E", "x"]).is_err());
        }
        #[cfg(target_vendor = "apple")]
        {
            assert_eq!(p(&["-EF", "x"]).unwrap().kind, Kind::Fixed);
            // -GE：G(BRE) 后 E(ERE) → 最后赋值胜 = Ere
            assert_eq!(p(&["-GE", "x"]).unwrap().kind, Kind::Ere);
            assert_eq!(p(&["-FE", "x"]).unwrap().kind, Kind::Ere);
            // 超集豁免：-P 参与 last-wins（Apple 本体无 -P）。
            assert_eq!(p(&["-P", "-E", "x"]).unwrap().kind, Kind::Ere);
        }
        assert!(p(&["-E", "-E", "x"]).is_ok());
        assert!(p(&["-F", "-F", "x"]).is_ok());
    }

    #[test]
    fn context_precedence() {
        // GNU 实测：-A/-B 优先于 -C，与顺序无关。
        // Apple 批次 AA（N13）：顺序敏感直接赋值——-A1 -C3 → A=B=3；
        // -C3 -A1 → B=3,A=1（后出现者覆盖）。
        #[cfg(not(target_vendor = "apple"))]
        {
            let s1 = p(&["-A1", "-C3", "x"]).unwrap();
            let s2 = p(&["-C3", "-A1", "x"]).unwrap();
            assert_eq!((s1.before, s1.after), (3, 1));
            assert_eq!((s2.before, s2.after), (3, 1));
        }
        #[cfg(target_vendor = "apple")]
        {
            let s1 = p(&["-A1", "-C3", "x"]).unwrap();
            let s2 = p(&["-C3", "-A1", "x"]).unwrap();
            assert_eq!((s1.before, s1.after), (3, 3));
            assert_eq!((s2.before, s2.after), (3, 1));
        }
    }

    #[test]
    fn max_count_parsing() {
        #[cfg(not(target_vendor = "apple"))]
        {
            assert_eq!(p(&["-m1", "x"]).unwrap().max_count, Some(1));
            assert_eq!(p(&["-m0", "x"]).unwrap().max_count, Some(0));
            assert_eq!(p(&["-m", "+2", "x"]).unwrap().max_count, Some(2));
            assert_eq!(p(&["-m", "-1", "x"]).unwrap().max_count, Some(u64::MAX));
            assert_eq!(p(&["-m", " 1", "x"]).unwrap().max_count, Some(1));
            assert!(p(&["-m", "2x", "x"]).is_err());
            assert!(p(&["-m", "", "x"]).is_err());
            assert_eq!(
                p(&["-m", "99999999999999999999", "x"]).unwrap().max_count,
                Some(u64::MAX)
            );
        }
        #[cfg(target_vendor = "apple")]
        {
            // Apple 批次 AA（A）：≤0 → dump 模式；消息为 strerror 风格
            //（"Invalid argument"/"Result too large"，实测）。
            let s = p(&["-m1", "x"]).unwrap();
            assert_eq!((s.max_count, s.m_dump), (Some(1), false));
            let s = p(&["-m0", "x"]).unwrap();
            assert_eq!((s.max_count, s.m_dump), (None, true));
            assert_eq!(p(&["-m", "+2", "x"]).unwrap().max_count, Some(2));
            let s = p(&["-m", "-1", "x"]).unwrap();
            assert_eq!((s.max_count, s.m_dump), (None, true));
            assert_eq!(p(&["-m", " 1", "x"]).unwrap().max_count, Some(1));
            assert!(p(&["-m", "-0", "x"]).unwrap().m_dump);
            let e = p(&["-m", "2x", "x"]).unwrap_err();
            assert_eq!(e.message, "Invalid argument");
            assert!(!e.usage && e.code == 2);
            assert!(p(&["-m", "", "x"]).is_err());
            assert!(p(&["-m", "1 ", "x"]).is_err());
            assert!(p(&["-m", "0x2", "x"]).is_err());
            let e = p(&["-m", "99999999999999999999", "x"]).unwrap_err();
            assert_eq!(e.message, "Result too large");
            // 负溢出 → LLONG_MIN → dump（不报错）
            assert!(p(&["-m", "-99999999999999999999", "x"]).unwrap().m_dump);
            // LLONG_MAX 边界：合法（无限）；+1 → 溢出报错
            assert_eq!(
                p(&["-m", "9223372036854775807", "x"]).unwrap().max_count,
                Some(9223372036854775807)
            );
            assert!(p(&["-m", "9223372036854775808", "x"]).is_err());
        }
    }

    #[test]
    fn context_arg_errors() {
        #[cfg(not(target_vendor = "apple"))]
        {
            assert!(p(&["-A", "abc", "x"]).is_err());
            assert!(p(&["-A", "2 ", "x"]).is_err());
            assert!(p(&["-A", "-1", "x"]).is_err());
            assert!(p(&["-A", "", "x"]).is_err());
            assert_eq!(p(&["-A", " 2", "x"]).unwrap().after, 2);
            assert_eq!(p(&["-C", "+2", "x"]).unwrap().before, 2);
            // 错误消息回显原始参数
            let e = p(&["-A", "2 ", "x"]).unwrap_err();
            assert!(
                e.message.contains("2 : invalid context length"),
                "{}",
                e.message
            );
        }
        #[cfg(target_vendor = "apple")]
        {
            // Apple 批次 AA（N12）：消息为 strerror 风格；负值 →
            // "context argument must be non-negative: Invalid argument"
            //（err 带 fmt + strerror 后缀，实测）。
            assert!(p(&["-A", "abc", "x"]).is_err());
            assert!(p(&["-A", "2 ", "x"]).is_err());
            assert!(p(&["-A", "-1", "x"]).is_err());
            assert!(p(&["-A", "", "x"]).is_err());
            assert_eq!(p(&["-A", " 2", "x"]).unwrap().after, 2);
            assert_eq!(p(&["-C", "+2", "x"]).unwrap().before, 2);
            let e = p(&["-A", "2 ", "x"]).unwrap_err();
            assert_eq!(e.message, "Invalid argument");
            assert!(!e.usage && e.code == 2);
            let e = p(&["-A", "-1", "x"]).unwrap_err();
            assert_eq!(
                e.message,
                "context argument must be non-negative: Invalid argument"
            );
            let e = p(&["-A", "99999999999999999999", "x"]).unwrap_err();
            assert_eq!(e.message, "Result too large");
            // 负溢出同样 "Result too large"（ERANGE 先于负值检查）
            let e = p(&["-A", "-99999999999999999999", "x"]).unwrap_err();
            assert_eq!(e.message, "Result too large");
            assert_eq!(p(&["-A", "-0", "x"]).unwrap().after, 0);
        }
    }

    #[test]
    fn last_wins_rules() {
        let s = p(&["-H", "-h", "x"]).unwrap();
        assert_eq!(s.with_filename, Some(false));
        let s = p(&["-l", "-L", "x"]).unwrap();
        assert_eq!(s.list_mode, ListMode::WithoutMatch);
        let s = p(&["--label=A", "--label=B", "-H", "x"]).unwrap();
        assert_eq!(s.label, Some(b"B".to_vec()));
    }

    #[test]
    fn unknown_options() {
        let e = p(&["--bogus", "x"]).unwrap_err();
        // Apple 批次 AA（L）：反引号前缀 + 单引号后缀。
        #[cfg(target_vendor = "apple")]
        assert!(e.message.contains("unrecognized option `--bogus'"));
        #[cfg(not(target_vendor = "apple"))]
        assert!(e.message.contains("unrecognized option '--bogus'"));
        assert!(e.usage && e.code == 2);
        let e = p(&["-qQ", "x"]).unwrap_err();
        #[cfg(target_vendor = "apple")]
        assert!(e.message.contains("invalid option -- Q"));
        #[cfg(not(target_vendor = "apple"))]
        assert!(e.message.contains("invalid option -- 'Q'"));
        let e = p(&["-e"]).unwrap_err();
        #[cfg(target_vendor = "apple")]
        assert!(e.message.contains("option requires an argument -- e"));
        #[cfg(not(target_vendor = "apple"))]
        assert!(e.message.contains("option requires an argument -- 'e'"));
    }

    #[test]
    fn no_pattern_usage() {
        let e = p(&[]).unwrap_err();
        assert!(e.message.is_empty() && e.usage && e.code == 2);
    }

    #[test]
    fn d_and_d_errors() {
        #[cfg(not(target_vendor = "apple"))]
        {
            // 单元进程未 setlocale（run() 的 cfg(not(test)) 门控保证——批次 Y）
            // → C codeset → ASCII 引号（GNU 实测：引用风格随 locale，
            // LC_ALL=C → '；UTF-8 → ‘ ’，见 quote_locale）。
            let e = p(&["-d", "bogus", "x"]).unwrap_err();
            assert_eq!(e.code, 1); // GNU 实测怪癖
            assert!(
                e.message
                    .contains("invalid argument 'bogus' for '--directories'"),
                "{}",
                e.message
            );
            assert!(
                e.message
                    .contains("Valid arguments are:\n  - 'read'\n  - 'recurse'\n  - 'skip'")
            );
            let e = p(&["-D", "bogus", "x"]).unwrap_err();
            assert_eq!(e.code, 2);
            assert!(e.message.contains("unknown devices method"));
        }
        #[cfg(target_vendor = "apple")]
        {
            // Apple 批次 AA（K，grep_full.c case 'd'/'D' + errstr[2] 实测）：
            // strcasecmp 精确匹配（无缩写）；非法 → rc2 "unknown --X option"
            //（errx 无 usage）。
            let e = p(&["-d", "bogus", "x"]).unwrap_err();
            assert_eq!(e.code, 2);
            assert!(!e.usage);
            assert_eq!(e.message, "unknown --directories option");
            let e = p(&["-D", "bogus", "x"]).unwrap_err();
            assert_eq!(e.code, 2);
            assert!(!e.usage);
            assert_eq!(e.message, "unknown --devices option");
            // 大小写不敏感（实测 -d RECURSE / -D SKIP 接受）
            assert_eq!(
                p(&["-d", "RECURSE", "x"]).unwrap().directories,
                DirAction::Recurse
            );
            assert_eq!(p(&["-D", "SKIP", "x"]).unwrap().devices, DirAction::Skip);
            // 无缩写（实测 -d rec → unknown）
            assert!(p(&["-d", "rec", "x"]).is_err());
            // -d recurse 副作用（N7/N6b）：force_names + LINK_SKIP（未显式置位时）
            let s = p(&["-d", "recurse", "x"]).unwrap();
            assert!(s.force_names);
            assert_eq!(s.link, LinkBehave::Skip);
            // -S 先置 Read → -d recurse 不降级
            let s = p(&["-S", "-d", "recurse", "x"]).unwrap();
            assert_eq!(s.link, LinkBehave::Read);
            assert!(s.force_names);
        }
    }

    #[test]
    #[cfg(not(target_vendor = "apple"))]
    fn d_argmatch_abbreviation() {
        // GNU argmatch 语义：唯一前缀接受；多前缀 ambiguous（rc1）；精确优先。
        //（Apple 无缩写——strcasecmp 精确匹配，见 d_and_d_errors。）
        assert_eq!(
            p(&["-d", "rec", "x"]).unwrap().directories,
            DirAction::Recurse
        );
        // `rea` 仅是 "read" 的前缀（"rec" ≠ "rea"，GNU strncmp 语义实测一致）
        assert_eq!(p(&["-d", "rea", "x"]).unwrap().directories, DirAction::Read);
        assert_eq!(p(&["-d", "s", "x"]).unwrap().directories, DirAction::Skip);
        assert_eq!(
            p(&["-d", "read", "x"]).unwrap().directories,
            DirAction::Read
        );
        for bad in ["r", "", "re"] {
            let e = p(&["-d", bad, "x"]).unwrap_err();
            assert_eq!(e.code, 1);
            assert!(
                e.message
                    .contains(&format!("ambiguous argument '{bad}' for '--directories'")),
                "{}",
                e.message
            );
        }
        // 大小写敏感（GNU 实测：READ → invalid）
        let e = p(&["-d", "READ", "x"]).unwrap_err();
        assert_eq!(e.code, 1);
        assert!(
            e.message
                .contains("invalid argument 'READ' for '--directories'")
        );
    }

    #[test]
    #[cfg(not(target_vendor = "apple"))]
    fn quote_locale_rules() {
        // C locale（单元进程默认）：可打印 ASCII 原样；控制/高位字节八进制；
        // 右 quote（ASCII '）反斜杠转义；\\ 加倍；命定转义。
        let q = |v: &[u8]| String::from_utf8_lossy(&quote_locale(v)).into_owned();
        assert_eq!(q(b"read"), "'read'");
        assert_eq!(q(b"a'b"), "'a\\'b'");
        assert_eq!(q(b"a\\b"), "'a\\\\b'");
        assert_eq!(q(b"\x01"), "'\\001'");
        assert_eq!(q(b"\x7f"), "'\\177'");
        assert_eq!(q(b"\n"), "'\\n'");
        assert_eq!(q(b"\t"), "'\\t'");
        assert_eq!(q("é".as_bytes()), "'\\303\\251'"); // C locale 逐字节八进制
        assert_eq!(q(b"{}"), "'{}'");
        assert_eq!(q(b"\""), "'\"'");
        assert_eq!(q(b"'x"), "'\\'x'");
        assert_eq!(q(b"x'"), "'x\\''");
        assert_eq!(q(b""), "''");
    }

    #[test]
    fn long_option_space_form_value() {
        // GNU getopt_long：长选项值可来自下一 argv（空格形式）；值参数被
        // 消费、不再作为位置参数处理（N04 差分发现修复）。
        let s = p(&["--label", "L", "x"]).unwrap();
        assert_eq!(s.label, Some(b"L".to_vec()));
        // --label 不触发「位置参数全为文件」（GNU 实测 N04：MATCH 仍是模式）
        assert_eq!(
            s.pattern_sources,
            vec![PatternSource::Inline(b"x".to_vec())]
        );
        assert!(s.files.is_empty());
        let s = p(&["--max-count", "3", "x"]).unwrap();
        assert_eq!(s.max_count, Some(3));
        let s = p(&["--include", "*.c", "x"]).unwrap();
        assert_eq!(s.includes, vec![b"*.c".to_vec()]);
        let s = p(&["--directories", "skip", "x"]).unwrap();
        assert_eq!(s.directories, DirAction::Skip);
        let s = p(&["--context", "2", "x"]).unwrap();
        assert_eq!((s.before, s.after), (2, 2));
        // 以 '-' 开头的值按原样消费（GNU 实测：--label -n → label="-n"）
        let s = p(&["--label", "-n", "x"]).unwrap();
        assert_eq!(s.label, Some(b"-n".to_vec()));
        // 缺值仍报错
        let e = p(&["--label"]).unwrap_err();
        assert!(e.message.contains("requires an argument"));
    }

    #[test]
    fn recursive_follow_and_dir_precedence() {
        // GNU 实测 H70/H70b：-R 跟随标志粘滞（-r 不降级 Some(true)，与顺序无关）
        assert_eq!(p(&["-r", "x"]).unwrap().recursive, Some(false));
        assert_eq!(p(&["-R", "x"]).unwrap().recursive, Some(true));
        assert_eq!(p(&["-r", "-R", "x"]).unwrap().recursive, Some(true));
        assert_eq!(p(&["-R", "-r", "x"]).unwrap().recursive, Some(true));
        assert_eq!(
            p(&["--recursive", "--dereference-recursive", "x"])
                .unwrap()
                .recursive,
            Some(true)
        );
        assert_eq!(
            p(&["--dereference-recursive", "--recursive", "x"])
                .unwrap()
                .recursive,
            Some(true)
        );
        // GNU 实测 H23/H91–H94：directories 动作 = -d/-r/-R 后者优先（纯赋值序）
        assert_eq!(
            p(&["-r", "-d", "read", "x"]).unwrap().directories,
            DirAction::Read
        );
        assert_eq!(
            p(&["-d", "read", "-r", "x"]).unwrap().directories,
            DirAction::Recurse
        );
        assert_eq!(
            p(&["-d", "skip", "-r", "x"]).unwrap().directories,
            DirAction::Recurse
        );
        assert_eq!(
            p(&["--recursive", "--directories=read", "x"])
                .unwrap()
                .directories,
            DirAction::Read
        );
        assert_eq!(
            p(&["--directories=read", "--recursive", "x"])
                .unwrap()
                .directories,
            DirAction::Recurse
        );
        assert_eq!(p(&["-d", "recurse", "x"]).unwrap().recursive, None);
    }

    #[test]
    fn posixly_correct_stops_options() {
        let s = parse(
            &["x", "-n", "-"]
                .iter()
                .map(OsString::from)
                .collect::<Vec<_>>(),
            true,
        )
        .unwrap();
        // -n 成为文件
        assert_eq!(s.files.len(), 2);
        assert!(!s.line_number);
    }

    #[test]
    fn long_option_forms() {
        let s = p(&["--max-count=1", "x"]).unwrap();
        assert_eq!(s.max_count, Some(1));
        let s = p(&["--max-count", "1", "x"]).unwrap();
        assert_eq!(s.max_count, Some(1));
        let s = p(&["--label=", "-H", "x"]).unwrap();
        assert_eq!(s.label, Some(b"".to_vec()));
    }

    #[test]
    fn pattern_sources_accumulate() {
        // GNU 解析循环内即读 -f 文件（缺失 → die rc2——另有测试）；此处用
        // `-`（stdin，不预读）验证来源累积序。
        let s = p(&["-e", "a", "-f", "-", "-e", "b"]).unwrap();
        assert_eq!(s.pattern_sources.len(), 3);
        assert!(matches!(
            &s.pattern_sources[1],
            PatternSource::File(p, None) if p.as_bytes() == b"-"
        ));
    }

    #[test]
    fn color_when_aliases_and_bogus() {
        // GNU 实测（probeC1 C31–C39）：值大小写不敏感别名；非法 → 帮助 + rc0
        //（结构复现——文本 D10 有意差异）；无值 → auto。
        for v in [
            "--color=always",
            "--color=ALWAYS",
            "--color=yes",
            "--color=force",
            "--color=never",
            "--color=NO",
            "--color=none",
            "--color=auto",
            "--color=tty",
            "--color=if-tty",
            "--color",
            "--colour=always",
        ] {
            let s = p(&[v, "x"]).unwrap_or_else(|e| panic!("{v}: {e:?}"));
            assert!(!s.help, "{v}");
            assert!(s.color_when.is_some(), "{v}");
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            for v in ["--color=bogus", "--color=", "--color=ALWAYSX"] {
                let s = p(&[v, "x"]).unwrap_or_else(|e| panic!("{v}: {e:?}"));
                assert!(s.help, "{v} → 帮助");
            }
        }
        #[cfg(target_vendor = "apple")]
        {
            // Apple 批次 AA（G，grep_full.c COLOR_OPT 实测）：非法值 → rc2
            // "unknown --color option"（errx 无 usage；非 GNU 的帮助怪癖）。
            for v in [
                "--color=bogus",
                "--color=",
                "--color=BOGUS",
                "--color=ALWAYSX",
            ] {
                let e = p(&[v, "x"]).unwrap_err();
                assert_eq!(e.code, 2, "{v}");
                assert!(!e.usage, "{v}");
                assert_eq!(e.message, "unknown --color option", "{v}");
            }
        }
        // 解析错误仍优先（GNU：--help --bogus → rc2 同型）
        assert!(p(&["--color=bogus", "--bogus"]).is_err());
    }

    #[test]
    #[cfg(not(target_vendor = "apple"))]
    fn pattern_file_missing_dies_before_help() {
        // GNU 实测：-f 缺失 → die `{prog}: {file}: {strerror}` rc2，
        // **先于** --help/--color=bogus（解析循环内即读）；-s 不抑制。
        //（Apple：--help 即时 usage 退出——N15，见 apple_help_version_immediate。）
        let e = p(&["--help", "-f", "grep-rs-nofile-xyz"]).unwrap_err();
        assert_eq!(e.code, 2);
        assert!(!e.usage);
        let raw = e.raw.expect("die 形态为原始字节消息");
        let text = String::from_utf8(raw).unwrap();
        assert!(text.starts_with("grep-rs-nofile-xyz: "), "{text}");
        assert!(text.ends_with("No such file or directory"), "{text}");
        // 帮助标志已置但错误先行（GNU：die 于循环内退出）
        // ——解析即 Err，help 无处生效。
    }

    // -----------------------------------------------------------------------
    // Apple 批次 AA 专属（grep_full.c 源码 + 九轮探针实测；cfg 门控）
    // -----------------------------------------------------------------------

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_y_alias() {
        // I 项：-y 为 -i 静默别名（实测 -y needle 匹配 NEEDLE）。
        assert!(p(&["-y", "x"]).unwrap().ignore_case);
        assert!(p(&["-yi", "x"]).unwrap().ignore_case);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_u_reset_and_warnings() {
        // N4：-U 重置 binbehave=BIN（顺序 last-wins；实测 -aU→消息、
        // -Ua→文本、-IU→消息、-UI→消息）。
        assert_eq!(p(&["-aU", "x"]).unwrap().binary_files, BinaryFiles::Binary);
        assert_eq!(p(&["-Ua", "x"]).unwrap().binary_files, BinaryFiles::Text);
        assert_eq!(p(&["-IU", "x"]).unwrap().binary_files, BinaryFiles::Binary);
        // -UI：U 后 I → WithoutMatch（顺序 last-wins，实测 -UI→跳过）
        assert_eq!(
            p(&["-UI", "x"]).unwrap().binary_files,
            BinaryFiles::WithoutMatch
        );
        // --binary 映射 'U'（grep_full.c long_options）
        assert_eq!(
            p(&["--binary", "x"]).unwrap().binary_files,
            BinaryFiles::Binary
        );
        // M 项：Apple 侧 -u/--unix-byte-offsets 无警告（GNU 侧有——对照测试在 GNU 分支）
        let s = p(&["-u", "x"]).unwrap();
        assert!(s.warnings.is_empty());
        let s = p(&["-uu", "x"]).unwrap();
        assert!(s.warnings.is_empty());
        let s = p(&["--unix-byte-offsets", "x"]).unwrap();
        assert!(s.warnings.is_empty());
        // case 'u'/MMAP_OPT → FILE_MMAP（man 页 "no effect"）
        assert_eq!(p(&["-u", "x"]).unwrap().filebehave, FileBehave::Mmap);
        assert_eq!(
            p(&["--unix-byte-offsets", "x"]).unwrap().filebehave,
            FileBehave::Mmap
        );
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_h_sticky() {
        // N1：-h 粘滞胜 -H（实测 -h -H / -H -h 均无前缀）。
        assert_eq!(p(&["-H", "-h", "x"]).unwrap().with_filename, Some(false));
        assert_eq!(p(&["-h", "-H", "x"]).unwrap().with_filename, Some(false));
        assert_eq!(p(&["-H", "x"]).unwrap().with_filename, Some(true));
        assert_eq!(p(&["-h", "x"]).unwrap().with_filename, Some(false));
        assert_eq!(
            p(&["--no-filename", "--with-filename", "x"])
                .unwrap()
                .with_filename,
            Some(false)
        );
        assert_eq!(
            p(&["--with-filename", "--no-filename", "x"])
                .unwrap()
                .with_filename,
            Some(false)
        );
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_force_names_and_link() {
        // N6b/N7：-r/-R/-d recurse 置 force_names + LINK_SKIP（未显式置位时）；
        // -p/-S/-O 显式置 linkbehave（rdar 25930963 + man 页）。
        let s = p(&["-r", "x"]).unwrap();
        assert!(s.force_names);
        assert_eq!(s.link, LinkBehave::Skip);
        let s = p(&["-R", "x"]).unwrap();
        assert!(s.force_names);
        assert_eq!(s.link, LinkBehave::Skip);
        let s = p(&["--recursive", "x"]).unwrap();
        assert!(s.force_names);
        assert_eq!(s.link, LinkBehave::Skip);
        // 显式 linkbehave 不被递归降级/升级
        assert_eq!(p(&["-p", "x"]).unwrap().link, LinkBehave::Skip);
        assert_eq!(p(&["-S", "x"]).unwrap().link, LinkBehave::Read);
        assert_eq!(p(&["-O", "x"]).unwrap().link, LinkBehave::Explicit);
        assert_eq!(p(&["-rS", "x"]).unwrap().link, LinkBehave::Read);
        assert_eq!(p(&["-Sr", "x"]).unwrap().link, LinkBehave::Read);
        assert_eq!(p(&["-Or", "x"]).unwrap().link, LinkBehave::Explicit);
        assert_eq!(p(&["-rO", "x"]).unwrap().link, LinkBehave::Explicit);
        assert_eq!(p(&["-pR", "x"]).unwrap().link, LinkBehave::Skip);
        // 无递归选项 → force_names 恒 false、link Default
        let s = p(&["-d", "read", "x"]).unwrap();
        assert!(!s.force_names);
        assert_eq!(s.link, LinkBehave::Default);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_num_cluster() {
        // N14：簇内数字累加（j==0 或前一字符非数字 → 重置；A=B 同置）。
        let s = p(&["-2n", "x"]).unwrap();
        assert_eq!((s.before, s.after), (2, 2));
        assert!(s.line_number);
        let s = p(&["-22", "x"]).unwrap();
        assert_eq!((s.before, s.after), (22, 22));
        let s = p(&["-n2", "x"]).unwrap();
        assert_eq!((s.before, s.after), (2, 2));
        // 前一字符非数字 → 重置（-2n3 → 3 而非 23）
        let s = p(&["-2n3", "x"]).unwrap();
        assert_eq!((s.before, s.after), (3, 3));
        let s = p(&["-x2", "x"]).unwrap();
        assert_eq!((s.before, s.after), (2, 2));
        // 溢出 → "Result too large"（实测 -99999999999999999999n）
        let e = p(&["-99999999999999999999n", "x"]).unwrap_err();
        assert_eq!(e.message, "Result too large");
        assert!(!e.usage && e.code == 2);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_long_msgs() {
        // L 项：长选项 getopt 消息精确文案（实测）。
        let e = p(&["--bogus=x", "y"]).unwrap_err();
        assert_eq!(e.message, "unrecognized option `--bogus=x'");
        assert!(e.usage && e.code == 2);
        let e = p(&["--excl=x", "y"]).unwrap_err();
        assert_eq!(e.message, "option `--excl' is ambiguous");
        assert!(e.usage && e.code == 2);
        let e = p(&["--help=x"]).unwrap_err();
        assert_eq!(e.message, "option `--help' doesn't allow an argument");
        assert!(e.usage && e.code == 2);
        let e = p(&["--label"]).unwrap_err();
        assert_eq!(e.message, "option `--label' requires an argument");
        assert!(e.usage && e.code == 2);
        let e = p(&["--mmap=x"]).unwrap_err();
        assert_eq!(e.message, "option `--mmap' doesn't allow an argument");
        assert!(e.usage && e.code == 2);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_context_optional() {
        // N5：--context 可选参数——无值 → A=B=2 且不消费下一 argv
        //（实测 --context needle g.txt → needle 为模式、2 行上下文）。
        let s = p(&["--context", "needle", "g.txt"]).unwrap();
        assert_eq!((s.before, s.after), (2, 2));
        assert_eq!(
            s.pattern_sources,
            vec![PatternSource::Inline(b"needle".to_vec())]
        );
        assert_eq!(s.files, vec![OsString::from("g.txt")]);
        let s = p(&["--context=3", "x"]).unwrap();
        assert_eq!((s.before, s.after), (3, 3));
        let e = p(&["--context=", "x"]).unwrap_err();
        assert_eq!(e.message, "Invalid argument");
        let e = p(&["--context=abc", "x"]).unwrap_err();
        assert_eq!(e.message, "Invalid argument");
        // --context=-1 → 早分支后 "-1" 为数字簇（A=B=1，源码语义如实）
        let s = p(&["--context", "-1", "x"]).unwrap();
        assert_eq!((s.before, s.after), (1, 1));
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_help_version_immediate() {
        // N15：--help 即时 usage（Err 空消息 + usage + rc2）；-V/--version
        // 即时退出（置位后停止解析，后续参数不处理——含错误参数）。
        let e = p(&["--help", "--bogus"]).unwrap_err();
        assert!(e.message.is_empty());
        assert!(e.usage && e.code == 2);
        let e = p(&["--help", "-f", "grep-rs-nofile-xyz"]).unwrap_err();
        assert!(e.message.is_empty() && e.usage && e.code == 2);
        // 错误参数在前 → 错误先行
        let e = p(&["--bogus", "--help"]).unwrap_err();
        assert!(e.message.contains("unrecognized option"));
        // -V 即时：簇内后续字符与后续 token 均不处理
        let s = p(&["-V", "Q"]).unwrap();
        assert!(s.version);
        let s = p(&["-nVq", "x"]).unwrap();
        assert!(s.version);
        let s = p(&["--version", "--bogus"]).unwrap();
        assert!(s.version);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_binary_files_case() {
        // K 项：--binary-files strcasecmp 精确匹配（实测 BINARY/Text 接受）。
        assert_eq!(
            p(&["--binary-files=BINARY", "x"]).unwrap().binary_files,
            BinaryFiles::Binary
        );
        assert_eq!(
            p(&["--binary-files=Text", "x"]).unwrap().binary_files,
            BinaryFiles::Text
        );
        assert_eq!(
            p(&["--binary-files=WITHOUT-MATCH", "x"])
                .unwrap()
                .binary_files,
            BinaryFiles::WithoutMatch
        );
        let e = p(&["--binary-files=bogus", "x"]).unwrap_err();
        assert_eq!(e.message, "unknown --binary-files option");
        assert!(!e.usage && e.code == 2);
        let e = p(&["--binary-files"]).unwrap_err();
        assert_eq!(e.message, "option `--binary-files' requires an argument");
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_filebehave() {
        // E/N6a：解压与 mmap 选项接线（实现 AA-5；此处仅解析状态）。
        let s = p(&["-Z", "x"]).unwrap();
        assert_eq!(s.filebehave, FileBehave::Gzip);
        assert!(!s.null_separator); // GNU -Z 为 null 分隔符——Apple 非
        assert_eq!(p(&["-J", "x"]).unwrap().filebehave, FileBehave::Bzip2);
        assert_eq!(p(&["-M", "x"]).unwrap().filebehave, FileBehave::Lzma);
        assert_eq!(p(&["-X", "x"]).unwrap().filebehave, FileBehave::Xz);
        // 簇内 last-wins（源码简单赋值序）
        assert_eq!(p(&["-ZJ", "x"]).unwrap().filebehave, FileBehave::Bzip2);
        assert_eq!(p(&["-JZ", "x"]).unwrap().filebehave, FileBehave::Gzip);
        assert_eq!(
            p(&["--decompress", "x"]).unwrap().filebehave,
            FileBehave::Gzip
        );
        assert_eq!(
            p(&["--bz2decompress", "x"]).unwrap().filebehave,
            FileBehave::Bzip2
        );
        assert_eq!(p(&["--lzma", "x"]).unwrap().filebehave, FileBehave::Lzma);
        assert_eq!(p(&["--xz", "x"]).unwrap().filebehave, FileBehave::Xz);
        assert_eq!(p(&["--mmap", "x"]).unwrap().filebehave, FileBehave::Mmap);
        // --null 仍为 null 分隔符（NULL_OPT → nullflag）
        let s = p(&["--null", "x"]).unwrap();
        assert!(s.null_separator);
        assert_eq!(s.filebehave, FileBehave::Stdio);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_include_dir() {
        // N6c：--include-dir man 文档化（Required；空格/等号形态）。
        let s = p(&["--include-dir", "*", "x"]).unwrap();
        assert_eq!(s.include_dirs, vec![b"*".to_vec()]);
        assert_eq!(
            s.pattern_sources,
            vec![PatternSource::Inline(b"x".to_vec())]
        );
        let s = p(&["--include-dir=d", "x"]).unwrap();
        assert_eq!(s.include_dirs, vec![b"d".to_vec()]);
        let e = p(&["--include-dir"]).unwrap_err();
        assert_eq!(e.message, "option `--include-dir' requires an argument");
    }
}
