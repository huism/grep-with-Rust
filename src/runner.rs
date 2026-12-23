//! 搜索编排：输入模型、输出模式优先级、上下文状态机接线、退出状态聚合。
//!
//! 实测语义基线（GNU grep 3.11，探测记录见 docs/COMPATIBILITY.md）：
//! - 模式优先级：`-q` > `-l`/`-L`（后者覆盖前者） > `-c` > 行模式（`-o` 覆盖整行）。
//! - `-q`：首个选中行立即退出 0（此前已发出的错误诊断不收回；无选中时错误仍 → 2）。
//! - `-m`：按输入（文件）计；达到上限后尾随上下文发完即停读该输入（上下文模式
//!   由状态机处理）；`-m0` 在 args 之后短路（rc1、无 I/O、无诊断）。
//! - `-l`：首个选中行发文件名并停读该输入；`-L`：读完该输入，零选中才发名。
//! - 状态聚合：任何错误 → 2；否则任何选中 → 0；否则 1（-q 提前退出除外）。
//! - 前缀/分隔符/`-T`/`-Z` 规则在 format 层（实测登记）。
//!
//! 遍历/过滤（M3-T1/T2 已实现，GNU 3.11 实测模型，详见 `traverse.rs` 与
//! docs/COMPATIBILITY.md「目录遍历实测语义基线」）：操作数流式展开、
//! -r/-R 符号链接语义、目录环检测、include/exclude/exclude-from/exclude-dir
//! basename 过滤、-d/-D 动作。
//!
//! `-P` PCRE2（M4-T1 已实现，GNU 3.11 实测模型，详见 `engine/pcre.rs` 与
//! docs/COMPATIBILITY「-P PCRE2 实测语义基线」）：左端优先、单模式计数
//! 检查、`-x` 锚定覆盖、UTF 模式随生效 locale、错误文案 = pcre2 原文。
//!
//! 批次 B 已知限制（明确报错或登记，不静默）：
//! - PCRE2 运行库缺失（dlopen 失败）→ 明确报错（参照环境恒有库，登记）。
//!
//! 二进制检测（M3-T3 已实现，GNU 3.11 实测模型，详见 `binary.rs` 与
//! docs/COMPATIBILITY.md「二进制检测实测语义基线」）：
//! - R1 窗口：首读（≤98304 字节）含 NUL → 全文件二进制（追溯抑制）；
//! - R2 行级粘滞：窗口干净后含 NUL 的行 → 标志自该行起，选中行抑制；
//! - 消息：`{prog}: {name}: binary file matches` → stderr，一次性，`-s` 不抑制；
//! - `-c` 缺省按 NUL 拆分「段」计数（`-a` 按行）；`-I` 二进制 → 按无命中；
//! - `-z`/`-a` 禁用检测。
//!
//! 写错误/SIGPIPE（M2-T11，GNU 3.11 实测）：
//! - stdout 写失败（如 /dev/full）→ 一次性 `{prog}: write error: {strerror}` 诊断 + rc2；
//! - stderr 写失败被忽略（实测 stderr→/dev/full 时 rc 不变）；
//! - 关闭的管道（SIGPIPE）：main.rs 恢复默认处置 → 进程以信号 13 终止（shell 141）。

use crate::args::{BinaryFiles, DirAction, Kind as ArgKind, ListMode, PatternSource, Settings};
// DirAction 双平台使用：GNU show_name 分支（dirs_recurse stat 预判，
// AA-4 F2）+ Apple stdin-only rc 条件（dirbehave != DIR_RECURSE，AA-5）。
// Apple 批次 AA-5：解压适配（decompress 模块仅 Apple 编译）。
use crate::binary;
use crate::color::{self, Colors};
use crate::context::{Action as CtxAction, ContextEngine};
#[cfg(target_vendor = "apple")]
use crate::decompress;
use crate::engine::{self, Kind, Match, Matcher};
use crate::format::{self, Body, Prefix};
use crate::input::{RecordMeta, RecordReader, Separator};
use crate::traverse::{Ctx as TraverseCtx, Filters, InputSpec, Traversal};
use crate::uni;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::AsRawFd;

#[derive(Default)]
struct Status {
    error: bool,
    selected: bool,
}

enum Mode {
    Quiet,
    /// `without=true` 为 `-L`。
    List {
        without: bool,
    },
    Count,
    Lines {
        context: bool,
    },
}

pub fn run(
    s: &Settings,
    prog: &str,
    stdin: impl Read,
    stdout: impl Write,
    stderr: impl Write,
) -> i32 {
    let mut out = std::io::BufWriter::new(stdout);
    let mut err = std::io::BufWriter::new(stderr);
    // 刷新与写错误处理全部在 search() 内（GNU 实测语义：stdout 失败 →
    // "write error" 诊断 + rc2；stderr 失败忽略；SIGPIPE 由信号终止）。
    search(s, prog, stdin, &mut out, &mut err)
}

#[allow(clippy::too_many_lines)]
fn search(
    s: &Settings,
    prog: &str,
    mut stdin: impl Read,
    mut out: &mut impl Write,
    mut err: &mut impl Write,
) -> i32 {
    // 0. `-m0` 短路（实测：解析后 rc1，无 I/O、无诊断、不编译模式）
    if s.max_count == Some(0) {
        return 1;
    }
    // 0.5 颜色解析（GNU grep.c:2916-2940 实测 + 源码核对；WHEN 非法值已在
    // args 层置 help+rc0）。auto = possibly_tty && should_colorize &&
    // isatty(stdout)；环境（GREP_COLOR legacy / GREP_COLORS）于启用后应用，
    // 弃用警告先于模式编译（-s 不抑制；-m0 不发——GNU 时序）。
    let mut colors: Option<Colors> = None;
    if let Some(w) = s.color_when.as_deref() {
        let enabled = match color::parse_when(w) {
            Some(color::When::Always) => true,
            Some(color::When::Auto) => color::auto_enabled(s.quiet),
            _ => false, // Never（或非法——防御，args 层已拦截）
        };
        if enabled {
            let mut c = Colors::default();
            if let Some(v) = color::apply_color_env(&mut c) {
                let vs = String::from_utf8_lossy(&v);
                diag(
                    out,
                    err,
                    prog,
                    &format!(
                        "warning: GREP_COLOR='{}' is deprecated; use GREP_COLORS='mt={}'",
                        vs, vs
                    ),
                );
            }
            colors = Some(c);
        }
    }
    // GNU dev_null_output（grep.c:2876-2889/2895-2901）：stdout 为
    // /dev/null → out_quiet——stderr 消息（binary/encoding）抑制；rc 与
    // 正常输出不变（输出至 /dev/null 不可见——实测）。
    let dev_null = color::stdout_is_dev_null();
    // 1. 模式解析（-f 文件按 argv 顺序读取；-f - 先消费 stdin）；origin =
    //    （-f 来源文件字节，1 基行号）——GNU stage-1 错误前缀
    //    `{prog}: {文件}:{行号}: {msg}`（pattern_file_name 实测；内联模式
    //    无前缀；-P 错误无 prefix——实测）。
    let patterns = match resolve_patterns(s, prog, out, &mut stdin, err) {
        Ok(p) => p,
        Err(code) => return code,
    };
    // GNU 实测（src/grep.c update_patterns）：合并模式串按字节去重（保留
    // 首现**及其 origin**）——影响警告次数（-e '{2}' -e '{2}' 仅一条）、
    // -P 单模式计数（-P -e x -e x → rc0）与错误前缀行号（-e 'a(' -f fbad2
    // → 内联首现裸消息、文件次行保留原行号 fbad2:2，实测）。
    let patterns: Vec<Resolved> = {
        let mut deduped: Vec<Resolved> = Vec::with_capacity(patterns.len());
        for p in &patterns {
            if !deduped.iter().any(|q| q.pat == p.pat) {
                deduped.push(p.clone());
            }
        }
        deduped
    };
    // Apple matchall 模型（grep.c add_pattern L237-240 + util.c procline
    // L577-599，probe-aa2 实测）：空模式不入模式数组——置全局 matchall
    // 标志，求值快捷路径见 evaluate（-x 空记录命中 / 无 -w/-x 全命中 /
    // 仅空模式 + -w|-x 恒不中 / 混合 defer 其余模式）；-o 不发出区间
    // （printline L900-902）。GNU 空模式保留在列表（零宽命中，引擎层
    // synthetic_empty）——平台分叉（-w '' 于空记录：Apple rc1 vs
    // GNU/本方 GNU 模型 rc0，probe-aa2 实测）。
    #[allow(unused_mut)] // GNU 构建恒 false（无重赋值）
    let mut matchall = false;
    let patterns: Vec<Resolved> = if cfg!(target_vendor = "apple") {
        let mut kept = Vec::with_capacity(patterns.len());
        for p in patterns {
            if p.pat.is_empty() {
                matchall = true;
            } else {
                kept.push(p);
            }
        }
        kept
    } else {
        patterns
    };
    // GNU 实测：-P 仅支持单模式——多模式（含内联 LF 拆分、-f 多行展开）→
    // `{prog}: the -P option only supports a single pattern` rc2；计数检查
    // 先于编译（非法正则 + 多模式 → 计数错胜）；-f 文件读取错误先行。
    if s.kind == ArgKind::Pcre && patterns.len() > 1 {
        diag(
            out,
            err,
            prog,
            "the -P option only supports a single pattern",
        );
        return 2;
    }
    // 2. --exclude-from 文件读取（GNU 实测 G18：缺失文件 → 诊断 + rc2 中止，
    //    不处理任何操作数；行语义与 -f 文件切分一致——登记，未单独实测）。
    let mut exclude_globs: Vec<Vec<u8>> = Vec::new();
    for path in &s.exclude_from {
        match std::fs::read(path) {
            Ok(data) => exclude_globs.extend(split_patterns(&data)),
            Err(e) => {
                if !s.suppress_messages {
                    file_diag(out, err, prog, path.as_bytes(), &os_strerror(&e));
                }
                return 2;
            }
        }
    }
    // 3. 编译（ERE 前导操作符/花括号归一化：GNU 两阶段管线处置，差异
    //    D4/D7；BRE 段首 `\{` 字面量化 + 连续重复分组：GNU 清除
    //    RE_CONTEXT_INVALID_DUP 而 glibc 保留 → BADRPT 分叉消除，差异
    //    D9 批 F1/F2；PCRE 错误文案 = pcre2 原文，GNU 同库同文）。GNU
    //    时序（实测 + dfasearch.c GEAcompile 核对）：stage-1 按模式序发出
    //    **全部**错误后 exit(2)（裸 `{prog}: {msg}`；-f 来源加
    //    `{文件}:{行号}: ` 前缀；-P 无前缀）——错误在时 stage-2 警告全部
    //    不发；stage-1 通过 → 警告按模式序发射（-s/-q 不抑制），前导区间
    //    溢出在警告后报原文 "regular expression too big" 并终止（小写、
    //    无包装）。
    let kind = match s.kind {
        ArgKind::Bre => Kind::Bre,
        ArgKind::Ere => Kind::Ere,
        ArgKind::Fixed => Kind::Fixed,
        ArgKind::Pcre => Kind::Pcre,
    };
    let scans: Vec<engine::NormScan> = if cfg!(target_vendor = "apple") {
        // Apple grep 无归一化管线（grep.c/util.c 无 stage-1/stage-2 处置）：
        // 全类型原样直通 regcomp——前导操作符/花括号由 BSD regcomp 直接
        // 拒绝（rc2 裸文案，probe-aa2 实测 `-E '*a'`/`{2}`、BRE `\{2\}a`、
        // 裸 `\{`），无警告、无 too_big 路径。
        patterns
            .iter()
            .map(|r| engine::NormScan::plain(&r.pat))
            .collect()
    } else {
        match kind {
            Kind::Ere => patterns
                .iter()
                .map(|r| engine::normalize_ere(&r.pat))
                .collect(),
            Kind::Bre => patterns
                .iter()
                .map(|r| engine::normalize_bre(&r.pat))
                .collect(),
            _ => patterns
                .iter()
                .map(|r| engine::NormScan::plain(&r.pat))
                .collect(),
        }
    };
    let normalized: Vec<Vec<u8>> = scans.iter().map(|sc| sc.bytes.clone()).collect();
    let matcher = match engine::compile_collected(kind, &normalized, s.ignore_case, s.line_regexp) {
        Ok(m) => m,
        Err(errs) => {
            #[cfg(target_vendor = "apple")]
            {
                // Apple grep：regcomp 循环仅报**首个**错误即退出（grep.c:780-784
                // `errx(2, "%s", re_error)`）——无 `-f` origin 前缀、无多错聚合，
                // 文案 = 系统 regerror 原文（本方 macOS 路径同库同文；probe-aa2
                // 实测 `-E -f pbad` 单行 "brackets ([ ]) not balanced"）。
                // prog 前缀为本方诚实身份（basename(argv[0])，D10 豁免）。
                let (_, e) = &errs[0];
                diag(out, err, prog, &e.to_string());
                return 2;
            }
            #[cfg(not(target_vendor = "apple"))]
            {
                // GNU stage-1 时序：按模式序发出**全部**错误（D9 处置）。
                let prefixed = matches!(kind, Kind::Bre | Kind::Ere);
                for (k, e) in &errs {
                    let prefix = if prefixed {
                        patterns[*k]
                            .origin
                            .as_ref()
                            .map(|(file, line)| {
                                format!("{}:{line}: ", String::from_utf8_lossy(file))
                            })
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    diag(out, err, prog, &format!("{prefix}{e}"));
                }
                return 2;
            }
        }
    };
    for scan in &scans {
        for w in &scan.warnings {
            diag(out, err, prog, w);
        }
        if scan.too_big {
            diag(out, err, prog, "regular expression too big");
            return 2;
        }
    }
    // 4. 文件名前缀规则（GNU 实测 H65b/H67/H79/H86）：
    //    show_name = 操作数 > 1 || （递归 && 存在目录操作数）；-h/-H 覆盖。
    //    「存在目录操作数」用 stat 预判（静默：错误诊断仍在展开时点发出，
    //    H69 流式语义）；递归无操作数 → 隐式 cwd 操作数（F12 实测）。
    //    Apple 批次 AA-4（F2）：Hflag 模型（rdar 25930963 + grep.c L792-793）
    //    ——-r/-R/--directories=recurse 置 Hflag（args 层 force_names），显名
    //    不依赖目录操作数（单文件操作数/隐式 cwd 也显名，probe4 #15/#16/#34、
    //    probe4e #4/#7 实测）；-h sticky（hflag 置位后 -H 不清——args 层
    //    with_filename 守卫已建模，probe4b #28-#31 实测两侧一致）。
    #[cfg(not(target_vendor = "apple"))]
    let dirs_recurse = s.directories == DirAction::Recurse;
    #[cfg(not(target_vendor = "apple"))]
    let implicit_cwd = s.files.is_empty() && dirs_recurse;
    #[cfg(not(target_vendor = "apple"))]
    let any_dir_operand = implicit_cwd
        || s.files.iter().any(|f| {
            f.as_bytes() != b"-" && std::fs::metadata(f).map(|m| m.is_dir()).unwrap_or(false)
        });
    #[cfg(not(target_vendor = "apple"))]
    let show_name = s
        .with_filename
        .unwrap_or(s.files.len() > 1 || (dirs_recurse && any_dir_operand));
    #[cfg(target_vendor = "apple")]
    let show_name = s
        .with_filename
        .unwrap_or(s.force_names || s.files.len() > 1);
    // 输入展开：流式遍历队列（traverse.rs；诊断/下降与文件产出交错）
    let filters = Filters {
        includes: s.includes.clone(),
        excludes: s.excludes.clone(),
        exclude_dirs: s.exclude_dirs.clone(),
        exclude_from: exclude_globs,
    };
    let mut traversal = Traversal::new(s, filters);
    // 5. 模式优先级（实测：-q > -l/-L > -c > 行模式）
    let mode = if s.quiet {
        Mode::Quiet
    } else if s.list_mode == ListMode::WithMatch {
        Mode::List { without: false }
    } else if s.list_mode == ListMode::WithoutMatch {
        Mode::List { without: true }
    } else if s.count {
        Mode::Count
    } else {
        Mode::Lines {
            context: s.before + s.after > 0,
        }
    };
    // 检测启用条件（实测模型，详见 binary.rs / COMPATIBILITY「二进制检测」）：
    // - -z：记录以 NUL 分隔 → 恒不含 NUL → 检测无意义（P45/Z71 实测：无消息）。
    // - -a/--binary-files=text：禁用检测。
    // - 缺省 binary：仅行模式（含上下文）需要（Count/Quiet/List 行为与检测
    //   无关：P27/P30/P28/C-L-bin2 实测）。
    // - -I：所有模式都需要（二进制 → 按无命中处理）。
    // Apple 批次 AA-3：检测模型不同（open 时一次性、首读 ≤32768、不受
    // binbehave/mode 限制——预扫描 Apple 块），`detect` 为 GNU 专有绑定。
    #[cfg(not(target_vendor = "apple"))]
    let detect = !s.null_data
        && match s.binary_files {
            BinaryFiles::Text => false,
            BinaryFiles::Binary => matches!(mode, Mode::Lines { .. }),
            BinaryFiles::WithoutMatch => true,
        };
    // D15 编码错误检查门（GNU grep.c print_line_head 条件实测：
    // `binary_files != TEXT` 即检查——含 -I；消息仅 Binary 模式）。
    // 判据 = 整行（或 -o 匹配区间）编码有效性（imbrlen 语义，uni::line_valid；
    // 单字节 locale 恒有效——GNU unibyte 路径等价）。-q/-c/-l 无发出候选
    // → 不检查（Mode 门）。
    #[cfg(not(target_vendor = "apple"))]
    let enc_gate = s.binary_files != BinaryFiles::Text && matches!(mode, Mode::Lines { .. });
    // Apple 批次 AA-3：无编码错误路径（Apple 无 enc 诊断/消息——D15 为
    // GNU 特有；非法行在多字节 locale 下 regexec NOMATCH，probe-aa3 实测
    // rc1 无消息）→ 门恒关。
    #[cfg(target_vendor = "apple")]
    let enc_gate = false;
    // 6. 主循环
    let mut st = Status::default();
    // 上下文模式的全局标志：此前任何输入发过上下文行（文件边界分隔，实测）
    let mut any_emitted = false;
    let mut write_failed = false;
    let mut write_diag_done = false;
    // 写失败处理宏 emit_try! 定义在 'records 循环体内（宏卫生：`break 'records`
    // 要求标签在宏定义处可见）。语义（GNU 实测）：stdout 写错误 → 一次性
    // `{prog}: write error: {strerror}` 诊断 + 停止全部处理 + rc2；SIGPIPE
    // （关闭管道）已在 main.rs 恢复默认处置，进程直接以信号 13 终止，不经此路径。
    'inputs: loop {
        // 流式展开（traverse.rs）：ctx 为每次调用的临时借用（诊断/错误标志），
        // 借用结束后主体可自由使用 err/st（H69 实测：-q 可在到达不可读目录
        // 之前终止且无诊断发出）。
        let input = {
            let mut ctx = TraverseCtx {
                out: &mut out,
                err: &mut err,
                prog,
                suppress: s.suppress_messages,
                error: &mut st.error,
            };
            match traversal.next(&mut ctx) {
                Some(i) => i,
                None => break 'inputs,
            }
        };
        let name = input_name(&input, s);
        // 打开输入（目录/非常规条目的动作判定已在 traverse 展开层完成；
        // 此处仅常规打开，竞态/权限错误走同一诊断路径）
        let mut reader: Box<dyn Read>;
        let in_fd: libc::c_int;
        // Apple 批次 AA-5：解压激活时 File 移交 DecompRead 保活（fd close
        // 归 File Drop；垫片借用 fd），reader 暂置 empty 占位（下方 wrap
        // 块替换）。
        #[cfg(target_vendor = "apple")]
        let mut file_owner: Option<std::fs::File> = None;
        match input {
            InputSpec::Stdin => {
                reader = Box::new(&mut stdin);
                in_fd = 0;
            }
            InputSpec::File(path) => match std::fs::File::open(&path) {
                Ok(f) => {
                    in_fd = f.as_raw_fd();
                    #[cfg(target_vendor = "apple")]
                    {
                        if decompress::active(s.filebehave) {
                            file_owner = Some(f);
                            reader = Box::new(std::io::empty());
                        } else {
                            reader = Box::new(f);
                        }
                    }
                    #[cfg(not(target_vendor = "apple"))]
                    {
                        reader = Box::new(f);
                    }
                }
                Err(e) => {
                    // Apple AA-5：失败 errno 注记影子（残值链同源——常规
                    // 路径缺失操作数在 traverse metadata 臂已诊断，此臂为
                    // 竞态兜底）。
                    #[cfg(target_vendor = "apple")]
                    if let Some(code) = e.raw_os_error() {
                        decompress::note_errno(code);
                    }
                    if !s.suppress_messages {
                        file_diag(out, err, prog, &name, &os_strerror(&e));
                    }
                    st.error = true;
                    continue 'inputs;
                }
            },
        }
        // Apple 批次 AA-5：解压接线（file.c grep_open L314-349——filebehave
        // ∈ {Gzip,Bzip2,Xz,Lzma}：gzdopen/BZ2_bzdopen/decoder-init 或
        // **open 时早 refill**（"also catches errors early"）失败 →
        // grep_open NULL → util.c L358-363：file_err + warn 裸 strerror
        //（无 "read error:" 前缀，-s 抑制）；FILE_MMAP 不进（refill 早退，
        // mmap 读无可观测差异）。stdin = fd 0 借用（Apple STDIN_FILENO）。
        // 中途失败不在此臂——记录循环 Err 映射为 EOF 语义（静默截断）。
        #[cfg(target_vendor = "apple")]
        {
            if decompress::active(s.filebehave) {
                let mut d = match decompress::Decomp::open(in_fd, s.filebehave) {
                    Some(d) => d,
                    None => {
                        if !s.suppress_messages {
                            file_diag(
                                out,
                                err,
                                prog,
                                &name,
                                &os_strerror(&decompress::last_error()),
                            );
                        }
                        st.error = true;
                        continue 'inputs;
                    }
                };
                // 早 refill 探针：失败 = open 失败（诊断同上；errno 残值
                // 协议与 Apple warn 同源——库错误路径不触碰 errno）。
                if let Err(e) = d.probe() {
                    if !s.suppress_messages {
                        file_diag(out, err, prog, &name, &os_strerror(&e));
                    }
                    st.error = true;
                    continue 'inputs;
                }
                reader = Box::new(decompress::DecompRead::new(d, file_owner.take()));
            }
        }
        // `-T` 对齐宽度（GNU grep.c:1541-1551）：常规文件 → 位数(st_size +
        // (-n?1:0))；非常规（管道/设备）→ 位数(INTMAX_MAX) = 19（实测
        // 管道 18 空格；填充在色序列内——print_offset `%*`）。
        let offset_width = if s.initial_tab {
            color::offset_width(color::stat_reg_size(in_fd), s.line_number)
        } else {
            0
        };
        // 二进制检测状态（每输入独立，X9 实测）
        // GNU 模型（R1 窗口 / 消息标志 / enc 标志）：window_binary 写读两端
        // 均 GNU 门控代码（预扫描/supp GNU 分支）→ 绑定门控；bin_msg/enc_flag
        // 的读点在 GNU 消息块（门控）与 enc EOF 块（双平台编译、Apple 恒
        // 惰性——enc_gate=false）→ 绑定保留，Apple 侧 bin_msg 无写点。
        #[cfg(not(target_vendor = "apple"))]
        let mut window_binary = false; // R1 窗口（预扫描）
        #[cfg_attr(target_vendor = "apple", allow(unused_mut))]
        let mut bin_msg = false; // 消息已发（每文件一次；Apple：GNU 消息块门控除）
        let mut enc_flag = false; // D15：编码错误抑制标志（Apple：写点编译、enc_gate=false 恒不置）
        // R2 行级粘滞标志：GNU 读写两端；Apple 无 R2 概念（写端门控除、
        // 读端仅 -I EOF 覆盖——恒 false 无害）。
        #[cfg_attr(target_vendor = "apple", allow(unused_mut))]
        let mut bin_flag = false;
        let mut file_sel = false; // -I 行模式：延后判定选中贡献
        // Apple 批次 AA-3：open 时一次性检测标志（f->binary 原始——`-a`
        // 也切，经 engine::binctx 供 locale 守卫/-F 模拟消费）+ -I 整文件
        // 跳过标志（早退语义）。
        #[cfg(target_vendor = "apple")]
        let mut f_binary = false;
        #[cfg(target_vendor = "apple")]
        let mut file_skipped = false;
        // R1 窗口预扫描（检测启用时）：单读语义如实复现 GNU 短读行为——
        // 文件通常读满窗口；管道为读取时刻已可用字节（时序相关，GNU 同样，
        // Z92 实测登记）。-I + 窗口二进制 → 跳过整个文件（Z84/Z15/Z64 实测：
        // 无任何贡献）。
        #[cfg(not(target_vendor = "apple"))]
        {
            if detect {
                let mut buf = vec![0u8; binary::WINDOW];
                let prescan = reader.read(&mut buf);
                match prescan {
                    Ok(0) => {}
                    Ok(n) => {
                        window_binary = buf[..n].contains(&0);
                        if window_binary && s.binary_files == BinaryFiles::WithoutMatch {
                            reader = Box::new(std::io::empty());
                        } else {
                            let front = buf[..n].to_vec();
                            reader = Box::new(binary::PeekStream {
                                front,
                                pos: 0,
                                rest: reader,
                            });
                        }
                    }
                    Err(e) => {
                        // 预扫描读失败 = 输入读错误（GNU：同一诊断路径）
                        if !s.suppress_messages {
                            file_diag(
                                out,
                                err,
                                prog,
                                &name,
                                &format!("read error: {}", os_strerror(&e)),
                            );
                        }
                        st.error = true;
                        continue 'inputs;
                    }
                }
            }
        }
        // Apple 批次 AA-3：open 时一次性检测（file.c grep_open 尾部
        // L351-358——首读 ≤ MAXBUFSIZ(32768) 内 memchr NUL → f->binary；
        // 不受 binbehave 限制（-a/-I 也检测），仅 -z（fileeol='\0'）禁用；
        // probe-aa3 实测：NUL@32767 → 检测、NUL@32768 → 不检测）。无 R2
        // 粘滞、无窗口重扫。-I + 检测 → 首记录早退 return 0（util.c
        // L417-423）——绕过全部输出块（file_skipped 阻 EOF 尾巴）。读错误
        // → grep_open NULL → file_err + warn("%s", fn) 裸 strerror（GNU
        // 模型带 "read error:" 前缀，分叉）。
        #[cfg(target_vendor = "apple")]
        {
            if !s.null_data {
                let mut buf = vec![0u8; binary::APPLE_WINDOW];
                match reader.read(&mut buf) {
                    Ok(0) => {}
                    Ok(n) => {
                        f_binary = buf[..n].contains(&0);
                        if f_binary && s.binary_files == BinaryFiles::WithoutMatch {
                            file_skipped = true;
                            reader = Box::new(std::io::empty());
                        } else {
                            let front = buf[..n].to_vec();
                            reader = Box::new(binary::PeekStream {
                                front,
                                pos: 0,
                                rest: reader,
                            });
                        }
                    }
                    Err(e) => {
                        if !s.suppress_messages {
                            file_diag(out, err, prog, &name, &os_strerror(&e));
                        }
                        st.error = true;
                        continue 'inputs;
                    }
                }
                // rdar 10462853 上下文：原始检测标志（`-a` 也切——util.c
                // L618 用 pc->f->binary 原始值）。
                engine::binctx::set(f_binary);
            }
        }
        let sep = if s.null_data {
            Separator::Nul
        } else {
            Separator::Line
        };
        let mut rr = RecordReader::new(reader, sep);
        let mut rec: Vec<u8> = Vec::new();
        let mut meta = RecordMeta::default();
        let mut scratch: Vec<u8> = Vec::new();
        let mut count: u64 = 0;
        // 上下文状态机始终构造（非上下文模式不使用；避免生产路径 expect）
        let mut ctx_engine = ContextEngine::new(s.before, s.after, s.max_count);
        let prefix = Prefix {
            show_name,
            name: &name,
            line_number: s.line_number,
            byte_offset: s.byte_offset,
            initial_tab: s.initial_tab,
            null_separator: s.null_separator,
            // GNU 实测：内容行终止符 = 输入记录分隔符（未尾记录也追加）；
            // -l/-L/-c 行恒为 \n（format 层单独处理）。
            terminator: if s.null_data { b'\0' } else { b'\n' },
            offset_width,
        };
        'records: loop {
            macro_rules! emit_try {
                ($e:expr) => {
                    if let Err(werr) = $e {
                        if !write_diag_done {
                            write_diag_done = true;
                            diag(
                                out,
                                err,
                                prog,
                                &format!("write error: {}", os_strerror(&werr)),
                            );
                        }
                        write_failed = true;
                        break 'records;
                    }
                };
            }
            // Apple 批次 AA-5：中途读/解压错误 = EOF（util.c L407-409：
            // fgetln NULL 与 len==0 同 break → EOF 尾巴块——含 -c 部分计数、
            // -l/-L 发名、二进制消息——无条件照发；probe-aa5 多流截断实测
            // 登记）。GNU 保持诊断 + file_err 分叉（下方 Err 臂）。
            #[cfg(target_vendor = "apple")]
            let record = match rr.read_record(&mut rec, &mut meta) {
                Err(_) => Ok(false),
                r => r,
            };
            #[cfg(not(target_vendor = "apple"))]
            let record = rr.read_record(&mut rec, &mut meta);
            match record {
                Ok(true) => {
                    // R2 行级粘滞（GNU 实测 X14/Z24/Z48）：检测启用时含 NUL 的
                    // 行 → 标志自该行起生效（标志行自身的选中也被抑制）。
                    // Apple 批次 AA-3：无 R2 概念（检测为文件级一次性）——
                    // 块不编译。
                    #[cfg(not(target_vendor = "apple"))]
                    {
                        if detect && !bin_flag && rec.contains(&0) {
                            bin_flag = true;
                        }
                    }
                    // Apple 批次 AA-4（F1）：-m≤0 dump 模式——util.c L425-431
                    // 循环顶 + L296-303 procmatches dump 分支：无条件
                    // grep_printline(sep='-')（printline_metadata util.c
                    // L860-880 = emit_line(is_match=false) 同模型：!hflag 显名、
                    // -n 行号、-b 偏移、尾 sep），tail 为有符号 long long：
                    // 0→-1 恒不命中 0 → dump 全行至 EOF（mcount=mlimit 每文件
                    // 重置）；不匹配（procline 不调用）、不经抑制门（printmatch/
                    // supp 无关）、-o/-v/-A/-B/-s 忽略；lines 恒 0 → rc1、无
                    // 二进制消息（lines≠0 门）；-c/-l/-L/-q 输出块由各 Mode
                    // 门承载（-q 抑制计数：rdar 10680370）；-I 二进制早退在
                    // dump 检查之前（file_skipped 承载，util.c L415-423）。
                    // probe4 P1（12 DIFF）/probe4b P1b（13 DIFF）实测对照。
                    #[cfg(target_vendor = "apple")]
                    if s.m_dump {
                        emit_try!(format::emit_line(
                            out,
                            &prefix,
                            meta.line_no,
                            meta.offset,
                            false,
                            &rec,
                            None,
                        ));
                        if s.line_buffered {
                            let _ = out.flush();
                        }
                        continue;
                    }
                    let (matched, sel, spans) = evaluate(&matcher, &rec, &mut scratch, s, matchall);
                    // Apple：matched 仅 GNU 消息块读取（门控除）——显式消费。
                    #[cfg(target_vendor = "apple")]
                    let _ = matched;
                    // 着色高亮区间（M2-T12）：仅行模式（-o 每区间作体发出）。
                    let mut color_spans_buf: Vec<Match> = Vec::new();
                    if colors.is_some() && !s.only_matching {
                        color_spans_buf = color_spans(&matcher, &rec, &mut scratch, s, matchall);
                    }
                    // 抑制判定（实测模型见 COMPATIBILITY「二进制检测」）：
                    // GNU：detect 启用且（窗口二进制或标志已置）→ 本行选中不发出。
                    #[cfg(not(target_vendor = "apple"))]
                    let supp = detect && (window_binary || bin_flag);
                    // Apple AA-3：pc.binary（util.c L380）= open 时检测 &&
                    // binbehave != text——文件级常量（无 R2 粘滞）；Lines
                    // 发出以此门控（printmatch=false），-I 由 file_skipped
                    // 整文件跳过承载。
                    #[cfg(target_vendor = "apple")]
                    let supp = f_binary && s.binary_files != BinaryFiles::Text;
                    // D15 编码错误（GNU print_line_head/print_line_middle 实测）：
                    // 行模式 = 整行检查；-o = 逐匹配区间检查（首个坏区间弃整行
                    // 区间，GNU print_line_middle return NULL）；零宽/空区间无
                    // 发出候选 → 不检查。坏行 = 发出候选被抑制 + 置标志；
                    // NUL 抑制（supp）生效时 GNU out_quiet 不调 prline → 不置标志。
                    let bad = enc_gate
                        && if s.only_matching {
                            !spans.is_empty()
                                && spans.iter().any(|m| !uni::line_valid(&rec[m.start..m.end]))
                        } else {
                            !uni::line_valid(&rec)
                        };
                    if bad && !supp && sel {
                        // 匹配/反选行是发出候选（-v 下 sel=反选行）；尾随/前导
                        // 候选在各发射点检查。
                        enc_flag = true;
                    }
                    // 二进制消息（仅缺省 binary + 行模式；-I/-a/-z/-c/-q/-l/-L
                    // 无消息）：窗口/标志后首个「事件行」（matched || sel——
                    // -v 下任何行皆事件行，Z86/Z24 实测）→ 一次性 stderr 消息
                    // + 选中状态（rc0）。-s 不抑制（P39 实测）。
                    // dev_null（stdout=/dev/null → GNU out_quiet）：消息抑制。
                    // Apple 批次 AA-3：消息模型完全不同（stdout 裸文案、条件 =
                    // lines≠0、时机在输入处理尾部）——见循环后 Apple 消息块。
                    #[cfg(not(target_vendor = "apple"))]
                    {
                        if s.binary_files == BinaryFiles::Binary
                            && matches!(mode, Mode::Lines { .. })
                            && supp
                            && (matched || sel)
                            && !bin_msg
                            && !dev_null
                        {
                            bin_msg = true;
                            st.selected = true;
                            bin_diag(out, err, prog, &name);
                        }
                    }
                    // -I：标志起本行无任何贡献（Quiet/List 不早退、Count 跳过、
                    // Lines 延后判定）
                    let i_gate = s.binary_files == BinaryFiles::WithoutMatch && supp;
                    match mode {
                        Mode::Quiet => {
                            // 实测：命中即退出 0，不再处理后续输入；
                            // -I：被抑制行不算选中（Z56/Z65 实测）。
                            // Apple 批次 AA-4（F6）：qflag 逐文件短路（内层
                            // 循环 lines≥1 → break，util.c L396）但主循环跨
                            // 文件继续——后续文件诊断可观察（probe4 #31 实测）；
                            // rc 公式特例在聚合点（grep.c L833，下方 F6b）。
                            if sel && !i_gate {
                                #[cfg(not(target_vendor = "apple"))]
                                {
                                    let _ = out.flush();
                                    let _ = err.flush();
                                    return 0;
                                }
                                #[cfg(target_vendor = "apple")]
                                {
                                    st.selected = true;
                                    break 'records;
                                }
                            }
                        }
                        Mode::List { without } => {
                            // 实测：首个选中行即决定该文件的列出结果；
                            // -l 发名并停读，-L 读到尾（零选中才发名）。
                            // 缺省：原始选中（含被抑制行，Z67 实测）；
                            // -I：仅未抑制（Z52/Z53/Z63 实测）。
                            if sel && !i_gate {
                                // count 不增：选中即早停/早退，EOF 尾巴（-L 零
                                // 选中发名）仅在无选中时到达，count 恒 0。
                                st.selected = true;
                                if !without {
                                    emit_try!(format::emit_list_name(
                                        out,
                                        &name,
                                        s.null_separator,
                                        colors.as_ref()
                                    ));
                                }
                                break 'records;
                            }
                        }
                        Mode::Count => {
                            // 实测（Z1/Z11/Z21-23/Z49/Z72 等）：缺省 binary 按
                            // 行内 NUL 拆分的「段」计数（段级正则语义：^ 锚定段
                            // 首，F1-^A 实测；-w/-x 段级行为登记未验证）；
                            // -a 按行计数（Z12/Z18 实测）；-z 记录恒不含 NUL
                            // → 段 ≡ 记录。缺省模式计数不受抑制影响（Z27c/
                            // Z49/Z50b 实测）；-I 标志起段不计 + EOF 清零
                            // （Z27/Z32/Z51 实测）。
                            // Apple AA-3：计数按 \n 行（NUL 是内容、`.` 命中
                            // NUL——无段拆分；probe-aa3 实测 `-c 'a.b'` 于
                            // "a\0b\n" → 1，GNU 段模型 = 0）→ 行级分支恒取
                            // （cfg! 双分支编译；GNU 段分支 Apple 死代码）。
                            if cfg!(target_vendor = "apple") || s.binary_files == BinaryFiles::Text
                            {
                                if sel {
                                    st.selected = true;
                                    count += 1;
                                    if let Some(mc) = s.max_count {
                                        if count >= mc {
                                            // -m 达限：停读该输入但仍发计数尾
                                            // （GNU 实测：-m 限计数也输出）
                                            emit_try!(format::emit_count(
                                                out,
                                                show_name,
                                                &name,
                                                s.null_separator,
                                                count,
                                                colors.as_ref()
                                            ));
                                            break 'records;
                                        }
                                    }
                                }
                            } else if !i_gate {
                                let mut limit_hit = false;
                                for seg in rec.split(|&b| b == 0) {
                                    let (_, seg_sel, _) =
                                        evaluate(&matcher, seg, &mut scratch, s, matchall);
                                    if seg_sel {
                                        count += 1;
                                        if let Some(mc) = s.max_count {
                                            if count >= mc {
                                                limit_hit = true;
                                                break;
                                            }
                                        }
                                    }
                                }
                                // rc 状态：缺省用行级原始选中（Z1/P27 实测；
                                // 段/行级不一致仅 -f 含 NUL 模式——登记）；
                                // -I 延后到 EOF（清零逻辑）。
                                if s.binary_files == BinaryFiles::Binary && sel {
                                    st.selected = true;
                                }
                                if limit_hit {
                                    // -m 达限（段级）：停读该输入但仍发计数尾
                                    // （GNU 实测 B13：-m2 -c 段限 → "2"）
                                    emit_try!(format::emit_count(
                                        out,
                                        show_name,
                                        &name,
                                        s.null_separator,
                                        count,
                                        colors.as_ref()
                                    ));
                                    break 'records;
                                }
                            }
                        }
                        Mode::Lines { context } => {
                            if context {
                                let eng = &mut ctx_engine;
                                let actions = eng.feed(
                                    meta.line_no,
                                    meta.offset,
                                    &rec,
                                    sel,
                                    any_emitted,
                                    bad,
                                );
                                for a in actions {
                                    match a {
                                        CtxAction::Separator => {
                                            // 被抑制组不发分隔符（Z25/Z31 单组
                                            // 无法判别多组边界——登记）。
                                            if !supp {
                                                emit_try!(format::emit_separator(
                                                    out,
                                                    &s.group_sep,
                                                    colors.as_ref()
                                                ));
                                            }
                                        }
                                        CtxAction::Match { line } => {
                                            // -o：仅发匹配区间（实测零宽不发）；
                                            // 上下文行在 -o 下抑制（实测 Y9）
                                            if !supp {
                                                if s.only_matching {
                                                    let body = colors.as_ref().map(|c| Body {
                                                        colors: c,
                                                        spans: &[],
                                                        invert: s.invert,
                                                        only_matching: true,
                                                    });
                                                    for m in &spans {
                                                        // GNU 实测 T12：-b -o 报
                                                        // 匹配的绝对偏移（记录起始
                                                        // + 区间起点）
                                                        emit_try!(format::emit_line(
                                                            out,
                                                            &prefix,
                                                            line,
                                                            meta.offset + m.start as u64,
                                                            true,
                                                            &rec[m.start..m.end],
                                                            body.as_ref(),
                                                        ));
                                                    }
                                                } else {
                                                    let body = colors.as_ref().map(|c| Body {
                                                        colors: c,
                                                        spans: &color_spans_buf,
                                                        invert: s.invert,
                                                        only_matching: false,
                                                    });
                                                    emit_try!(format::emit_line(
                                                        out,
                                                        &prefix,
                                                        line,
                                                        meta.offset,
                                                        true,
                                                        &rec,
                                                        body.as_ref(),
                                                    ));
                                                }
                                                any_emitted = true;
                                                if s.line_buffered {
                                                    let _ = out.flush();
                                                }
                                            }
                                        }
                                        CtxAction::Context { line } => {
                                            if !s.only_matching && !supp {
                                                if line == meta.line_no {
                                                    // 尾随上下文：当前记录（D15：
                                                    // 坏行 → 抑制 + 标志；GNU
                                                    // prpending 光标粘滞 → 引擎已
                                                    // stalled，后续尾随全弃）
                                                    if bad {
                                                        enc_flag = true;
                                                    } else {
                                                        // -v 上下文行 = 匹配行
                                                        // （GNU REJECTED +
                                                        // out_invert → matching）
                                                        // → 重评估着色区间
                                                        let mut ctx_spans: Vec<Match> = Vec::new();
                                                        if colors.is_some() && s.invert {
                                                            ctx_spans = color_spans(
                                                                &matcher,
                                                                &rec,
                                                                &mut scratch,
                                                                s,
                                                                matchall,
                                                            );
                                                        }
                                                        let body = colors.as_ref().map(|c| Body {
                                                            colors: c,
                                                            spans: &ctx_spans,
                                                            invert: s.invert,
                                                            only_matching: false,
                                                        });
                                                        emit_try!(format::emit_line(
                                                            out,
                                                            &prefix,
                                                            line,
                                                            meta.offset,
                                                            false,
                                                            &rec,
                                                            body.as_ref(),
                                                        ));
                                                        any_emitted = true;
                                                        if s.line_buffered {
                                                            let _ = out.flush();
                                                        }
                                                    }
                                                } else if let Some(p) = eng.pending_record(line) {
                                                    // 前导上下文：窗口快照（D15：
                                                    // 坏快照 → 抑制 + 标志；GNU
                                                    // 前导 prline 失败 → 跳过、
                                                    // 调用方推进）
                                                    if uni::line_valid(&p.bytes) {
                                                        let mut ctx_spans: Vec<Match> = Vec::new();
                                                        if colors.is_some() && s.invert {
                                                            ctx_spans = color_spans(
                                                                &matcher,
                                                                &p.bytes,
                                                                &mut scratch,
                                                                s,
                                                                matchall,
                                                            );
                                                        }
                                                        let body = colors.as_ref().map(|c| Body {
                                                            colors: c,
                                                            spans: &ctx_spans,
                                                            invert: s.invert,
                                                            only_matching: false,
                                                        });
                                                        emit_try!(format::emit_line(
                                                            out,
                                                            &prefix,
                                                            p.line,
                                                            p.offset,
                                                            false,
                                                            &p.bytes,
                                                            body.as_ref(),
                                                        ));
                                                        any_emitted = true;
                                                        if s.line_buffered {
                                                            let _ = out.flush();
                                                        }
                                                    } else {
                                                        enc_flag = true;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                // 状态贡献（与普通行模式同规则）
                                if sel {
                                    if s.binary_files == BinaryFiles::WithoutMatch {
                                        if !supp {
                                            file_sel = true;
                                        }
                                    } else {
                                        st.selected = true;
                                    }
                                }
                                // Apple AA-3：消息门贡献（lines≠0——循环后
                                // 消息块消费；WithoutMatch 上方已贡献）。
                                #[cfg(target_vendor = "apple")]
                                {
                                    if sel {
                                        file_sel = true;
                                    }
                                }
                                if eng.stopped() {
                                    break 'records;
                                }
                            } else if sel {
                                // 普通行模式（supp → 不发出；消息已按事件行处理；
                                // D15 坏行 → 不发出，标志已按 sel&&bad 置）
                                if !supp && !bad {
                                    if s.only_matching {
                                        let body = colors.as_ref().map(|c| Body {
                                            colors: c,
                                            spans: &[],
                                            invert: s.invert,
                                            only_matching: true,
                                        });
                                        for m in &spans {
                                            emit_try!(format::emit_line(
                                                out,
                                                &prefix,
                                                meta.line_no,
                                                meta.offset + m.start as u64,
                                                true,
                                                &rec[m.start..m.end],
                                                body.as_ref(),
                                            ));
                                        }
                                    } else {
                                        let body = colors.as_ref().map(|c| Body {
                                            colors: c,
                                            spans: &color_spans_buf,
                                            invert: s.invert,
                                            only_matching: false,
                                        });
                                        emit_try!(format::emit_line(
                                            out,
                                            &prefix,
                                            meta.line_no,
                                            meta.offset,
                                            true,
                                            &rec,
                                            body.as_ref(),
                                        ));
                                    }
                                    if s.line_buffered {
                                        let _ = out.flush();
                                    }
                                }
                                // 状态贡献：缺省立即（被抑制的选中 → 消息已置
                                // rc0：P31/C-v-bin0/X11 实测）；-I 延后到 EOF
                                // （标志触发 → 丢弃贡献，Z32b 实测）。
                                if s.binary_files == BinaryFiles::WithoutMatch {
                                    if !supp {
                                        file_sel = true;
                                    }
                                } else {
                                    st.selected = true;
                                }
                                // Apple AA-3：消息门贡献（lines≠0——循环后
                                // 消息块消费；-v 全匹配零选中 → 无消息）。
                                #[cfg(target_vendor = "apple")]
                                {
                                    if sel {
                                        file_sel = true;
                                    }
                                }
                                // -m：按输入计，达到上限停读（T15）；缺省计原始
                                // 选中（含被抑制行，Z41 实测）；-I 仅未抑制。
                                if !i_gate {
                                    count += 1;
                                    if let Some(mc) = s.max_count {
                                        if count >= mc {
                                            break 'records;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(false) => {
                    // Apple AA-3：-I 整文件跳过（早退语义）——绕过全部输出块
                    // 与状态贡献（util.c L417-423：-c 计数「0」、-L 列名、
                    // 消息均不发；probe-aa3 实测）。
                    #[cfg(target_vendor = "apple")]
                    {
                        if file_skipped {
                            break 'records;
                        }
                    }
                    // -I EOF 覆盖（Z32/Z51/Z32b 实测）：标志已触发 → 计数清零、
                    // 行模式选中贡献丢弃；窗口跳过路径无记录（标志未置）。
                    // Apple：bin_flag 恒 false（无 R2）→ 恒走 else 分支
                    //（file_sel/count 贡献判定，语义与 GNU -I 一致）。
                    if s.binary_files == BinaryFiles::WithoutMatch {
                        if bin_flag {
                            if matches!(mode, Mode::Count) {
                                count = 0;
                            }
                        } else {
                            match mode {
                                Mode::Lines { .. } if file_sel => {
                                    st.selected = true;
                                }
                                Mode::Count if count > 0 => {
                                    st.selected = true;
                                }
                                _ => {}
                            }
                        }
                    }
                    // EOF 尾巴（实测：-L 零选中发名；-c 发计数）
                    match mode {
                        Mode::List { without: true } if count == 0 => {
                            emit_try!(format::emit_list_name(
                                out,
                                &name,
                                s.null_separator,
                                colors.as_ref()
                            ));
                        }
                        Mode::Count => {
                            emit_try!(format::emit_count(
                                out,
                                show_name,
                                &name,
                                s.null_separator,
                                count,
                                colors.as_ref()
                            ));
                        }
                        _ => {}
                    }
                    break 'records;
                }
                Err(e) => {
                    // Apple AA-3/AA-5：中途读/解压错误 = EOF 语义——已在
                    // 上方映射为 Ok(false)（util.c L407-409：fgetln NULL 与
                    // len==0 同 break → EOF 尾巴块照发；file.c L202-206 源码
                    // 确诊；EIO/解压截断本地难合成处登记未实测）。本臂为
                    // 防御兜底（映射后不可达），保持静默 break。GNU 风格
                    // 见下路（strerror 文本 + 诊断 + file_err）。
                    #[cfg(target_vendor = "apple")]
                    {
                        let _ = e;
                        break 'records;
                    }
                    #[cfg(not(target_vendor = "apple"))]
                    {
                        if !s.suppress_messages {
                            file_diag(
                                out,
                                err,
                                prog,
                                &name,
                                &format!("read error: {}", os_strerror(&e)),
                            );
                        }
                        st.error = true;
                        break 'records;
                    }
                }
            }
        }
        // Apple 批次 AA-3：二进制消息（util.c L465-467 + errstr[7]
        // "Binary file %s matches\n"）：条件 = lines≠0（file_sel：本输入
        // 选中贡献，-v 反转后）&& binbehave==BIN && f->binary && 非
        // -c/-l/-L/-q（Mode 门——各模式输出块已在上游门控）。stdout 裸
        // 发出（无 stderr 前缀、无 sflag/dev_null 抑制——probe-aa3 实测；
        // out_quiet 为 GNU 特有）；时机 = 本输入全部发出之后（Apple 输出
        // 块在 procfile 尾部）——置于 'records 循环后覆盖全部 break 路径
        // （-m 达限/早停等，probe-aa3 -m1 实测消息仍发）。
        #[cfg(target_vendor = "apple")]
        {
            if matches!(mode, Mode::Lines { .. })
                && s.binary_files == BinaryFiles::Binary
                && f_binary
                && file_sel
            {
                let _ = out.write_all(b"Binary file ");
                let _ = out.write_all(&name);
                let _ = out.write_all(b" matches\n");
            }
        }
        // D15（M4-T2）：编码错误消息（GNU grep.c 实测：编码错误行被抑制 →
        // 置标志 → EOF 时 `{name}: binary file matches` 一次性；与 NUL 消息
        // 共用 bin_msg 单发；时序 = 本输入 stdout 全部发出之后（交织探测：
        // 后续好行先出、消息殿后）；-q/-c/-l 无标志（无发出候选）；-I 不
        // 发消息；-a/text 不检查；rc 由选中贡献承载（坏匹配行 sel → rc0）。
        // dev_null（GNU out_quiet）：消息抑制（rc 不变——实测）。
        // Apple：enc_flag 恒 false（enc_gate 关）→  inert。
        if enc_flag && !bin_msg && s.binary_files == BinaryFiles::Binary && !dev_null {
            // bin_msg 不再置位：EOF 后本输入的该标志无读取点（下输入重置）。
            bin_diag(out, err, prog, &name);
        }
        if write_failed {
            break 'inputs;
        }
    }
    if write_failed {
        // 诊断已在失败点发出；rc2（与 GNU 写错误退出码一致）
        return 2;
    }
    // 末尾刷新（GNU 实测：stdout 失败 → 一次性 `{prog}: write error: {strerror}`
    // + rc2；stderr 失败被忽略——实测 stderr→/dev/full 时 rc 不变）。
    if let Err(e) = out.flush() {
        if !write_diag_done {
            diag(out, err, prog, &format!("write error: {}", os_strerror(&e)));
        }
        return 2;
    }
    let _ = err.flush();
    // Apple 批次 AA-5：stdin-only（grep.c __APPLE__ 分支：aargc==0 &&
    // dirbehave != DIR_RECURSE）→ `exit(!matched)`——**file_err 完全忽略**
    //（rc ∈ {0,1}；写失败 err(2) 仍先行，与本方 write-error return 2 次序
    // 一致）。probe-aa5 实测：bz2 管道魔数回落 lseek ESPIPE → "Illegal
    // seek" 诊断照发但 rc=1。GNU 走下方公式（file_err → 2）。
    #[cfg(target_vendor = "apple")]
    if s.files.is_empty() && s.directories != DirAction::Recurse {
        return if st.selected { 0 } else { 1 };
    }
    // 7. 状态聚合（实测：错误 → 2；选中 → 0；否则 1）
    // Apple 批次 AA-4（F6b）：rc 公式特例（grep.c L833：`exit(matched ?
    // (file_err ? (qflag ? 0 : 2) : 0) : (file_err ? 2 : 1))`）——
    // matched && file_err && qflag → 0（GNU 无此特例 → 2；probe4 #31
    // 实测两侧 rc 一致但诊断可见性分叉，F6 修复后公式对齐）。
    if st.error {
        if cfg!(target_vendor = "apple") && s.quiet && st.selected {
            0
        } else {
            2
        }
    } else if st.selected {
        0
    } else {
        1
    }
}

/// 已解析模式：字节 + `-f` 来源（文件字节、1 基行号）——GNU stage-1 错误
/// 前缀 `{文件}:{行号}: `（pattern_file_name 实测：行号 = 文件内 1 基行，
/// 含空行；`-f -` → `-`；内联/位置模式 → None → 无前缀）。
#[derive(Clone)]
struct Resolved {
    pat: Vec<u8>,
    /// `-f` 来源（文件字节、1 基行号）——GNU stage-1 错误前缀用；Apple
    /// 错误发射无 origin 前缀（批次 AA-2）→ 字段只写不读，平台门控
    /// allow 防 dead_code 警告（CI -D warnings）。
    #[cfg_attr(target_vendor = "apple", allow(dead_code))]
    origin: Option<(Vec<u8>, usize)>,
}

/// 模式解析：-e/-f 按序累积；-f 文件按 \n 切分（实测：尾随换行不产生额外
/// 空模式；无尾随换行的最后一段也是模式；空文件 → 零模式）。
fn resolve_patterns(
    s: &Settings,
    prog: &str,
    out: &mut impl Write,
    stdin: &mut impl Read,
    err: &mut impl Write,
) -> Result<Vec<Resolved>, i32> {
    let mut pats: Vec<Resolved> = Vec::new();
    for src in &s.pattern_sources {
        match src {
            // GNU 实测（t1/t5/F6*）：位置模式与 -e 模式按 \n 字节拆分为多模式
            PatternSource::Inline(v) => pats.extend(
                split_inline_pattern(v)
                    .into_iter()
                    .map(|pat| Resolved { pat, origin: None }),
            ),
            PatternSource::File(path, data) => {
                // GNU 在解析循环内已读文件（失败 → die，args 层）；`-` 为
                // stdin（runner 读取——既有时序语义）。
                let dat: Vec<u8> = match data {
                    Some(d) => d.clone(),
                    None => {
                        let mut buf = Vec::new();
                        if stdin.read_to_end(&mut buf).is_err() {
                            diag(out, err, prog, "read error on pattern source stdin");
                            return Err(2);
                        }
                        buf
                    }
                };
                let file = path.as_bytes().to_vec();
                pats.extend(
                    split_patterns(&dat)
                        .into_iter()
                        .enumerate()
                        .map(|(idx, pat)| Resolved {
                            pat,
                            origin: Some((file.clone(), idx + 1)),
                        }),
                );
            }
        }
    }
    Ok(pats)
}

/// `-f` 文件模式切分（实测规则 2）：按 `\n` 切分；尾随换行不产生额外空模式；
/// 空文件 = 零模式。
fn split_patterns(data: &[u8]) -> Vec<Vec<u8>> {
    if data.is_empty() {
        return Vec::new();
    }
    let mut pats: Vec<Vec<u8>> = data.split(|&b| b == b'\n').map(|x| x.to_vec()).collect();
    if data.ends_with(b"\n") {
        pats.pop();
    }
    pats
}

/// 内联/-e 模式切分（GNU 实测 t1/t5/F6*）：按 `\n` 字节拆分为多模式，
/// **尾随 `\n` 产生空模式**——与 `-f` 文件语义（尾随换行不产生额外空模式，
/// t7/t7b 实测）不对称。`""` → `[""]`（单空模式，T04 夹具不受影响）。
fn split_inline_pattern(v: &[u8]) -> Vec<Vec<u8>> {
    v.split(|&b| b == b'\n').map(|x| x.to_vec()).collect()
}

fn input_name(input: &InputSpec, s: &Settings) -> Vec<u8> {
    match input {
        InputSpec::Stdin => s
            .label
            .clone()
            .unwrap_or_else(|| b"(standard input)".to_vec()),
        InputSpec::File(p) => p.as_bytes().to_vec(),
    }
}

/// 诊断写入（顺序保持，GNU 实测 D14 处置）：写 stderr 前先刷新 stdout、
/// 写后立即刷新 stderr——`2>&1` 合并捕获时保持处理顺序（GNU stderr 无缓冲、
/// 诊断前保序；合并序探测登记于 COMPATIBILITY）。写失败一律忽略
/// （M2-T11 实测：stderr 失败不影响 rc）。
fn diag(out: &mut (impl Write + ?Sized), err: &mut (impl Write + ?Sized), prog: &str, msg: &str) {
    let _ = out.flush();
    let _ = writeln!(err, "{prog}: {msg}");
    let _ = err.flush();
}

/// Apple 批次 AA-4（F7）：Apple FTS_DC 环警告词序（util.c L193-196：
/// `warnx("warning: %s: recursive directory loop", fts_path)` →
/// `{prog}: warning: {path}: recursive directory loop`）——与 GNU 词序
/// （`{path}: warning: ...`，H12 实测）分叉；无 sflag 门（probe4e 手动
/// 实测：-s 仍发）。name 原始字节（file_diag 同处置，D13）。
#[cfg(target_vendor = "apple")]
pub(crate) fn loop_diag(
    out: &mut (impl Write + ?Sized),
    err: &mut (impl Write + ?Sized),
    prog: &str,
    name: &[u8],
) {
    let _ = out.flush();
    let _ = err.write_all(prog.as_bytes());
    let _ = err.write_all(b": warning: ");
    let _ = err.write_all(name);
    let _ = err.write_all(b": recursive directory loop\n");
    let _ = err.flush();
}

pub(crate) fn file_diag(
    out: &mut (impl Write + ?Sized),
    err: &mut (impl Write + ?Sized),
    prog: &str,
    name: &[u8],
    msg: &str,
) {
    // GNU 输出原始字节名（D13 处置，M3-T5）：name 可为非法 UTF-8，直接
    // write_all 字节；msg 来自 strerror（C locale ASCII）或字面量。
    let _ = out.flush();
    let _ = err.write_all(prog.as_bytes());
    let _ = err.write_all(b": ");
    let _ = err.write_all(name);
    let _ = err.write_all(b": ");
    let _ = err.write_all(msg.as_bytes());
    let _ = err.write_all(b"\n");
    let _ = err.flush();
}

/// 二进制消息（GNU 实测）：`{prog}: {name}: binary file matches` → stderr。
/// `-s` 不抑制（P39/F-s 实测）；name 用 input_name（stdin 为 --label 或
/// "(standard input)"；文件为真实路径——--label 不影响文件消息，P43/F-label
/// 实测）。名字原始字节输出（D13 处置，M3-T5；N04/N05 差分验证）。
fn bin_diag(
    out: &mut (impl Write + ?Sized),
    err: &mut (impl Write + ?Sized),
    prog: &str,
    name: &[u8],
) {
    // 同 file_diag：名字原始字节（D13 处置，M3-T5）。
    let _ = out.flush();
    let _ = err.write_all(prog.as_bytes());
    let _ = err.write_all(b": ");
    let _ = err.write_all(name);
    let _ = err.write_all(b": binary file matches\n");
    let _ = err.flush();
}

/// io::Error → GNU 风格 strerror 文案（无 "(os error N)" 后缀）。
pub(crate) fn os_strerror(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(code) => {
            // SAFETY: libc::strerror 返回指向静态/线程局部文案的指针，
            // 立即复制为 String；code 来自真实 errno。
            unsafe {
                std::ffi::CStr::from_ptr(libc::strerror(code))
                    .to_string_lossy()
                    .into_owned()
            }
        }
        None => e.to_string(),
    }
}

/// 选择管线：匹配计算（-w 边界过滤迭代 / -x 覆盖判定）与 -v 反转；
/// `-o` 区间仅在「选中且非反转」时计算（实测 `-v -o` 无输出）。
/// 返回 (matched 原始命中, sel 反转后选中, spans)。
fn evaluate(
    matcher: &Matcher,
    rec: &[u8],
    scratch: &mut Vec<u8>,
    s: &Settings,
    matchall: bool,
) -> (bool, bool, Vec<Match>) {
    // Apple matchall 快捷（util.c procline L577-599，probe-aa2 实测）：
    // - -x 且空记录 → 命中（L579）；
    // - 无 -w/-x → 全行命中（L582，不看其余模式、不收集区间）；
    // - 仅空模式（模式数组已空）+ -w/-x → 恒不中（L593-594）；
    // - 混合 → defer 其余模式（空模式已在解析层剔除）。
    // 快捷命中以零宽占位区间表达（matched 判定用）；区间发出由
    // matchall 守卫拦截（printline L900-902 / 着色 matchidx=0 裸行）。
    // GNU：空模式保留在列表参与匹配（零宽命中）——无快捷，平台分叉。
    let raw: Option<Match> = if cfg!(target_vendor = "apple") && matchall {
        if (s.line_regexp && rec.is_empty()) || (!s.word_regexp && !s.line_regexp) {
            Some(Match::new(0, 0))
        } else if matches!(matcher, Matcher::Empty) {
            None
        } else if s.word_regexp {
            word_leftmost(matcher, rec, scratch)
        } else {
            matcher.find(rec, scratch)
        }
    } else if s.word_regexp {
        word_leftmost(matcher, rec, scratch)
    } else {
        matcher.find(rec, scratch)
    };
    // -x：最左匹配须覆盖整行。等价性论证（docs/COMPATIBILITY.md）：在
    // 最左最长语义下，「存在覆盖匹配」⟺「最左匹配覆盖」——覆盖匹配起始
    // 于 0，则最左起始为 0 且该处最长匹配不短于它。多模式 best（最小起始、
    // 最长优先）保持该等价。
    let raw = if s.line_regexp {
        raw.filter(|m| m.start == 0 && m.end == rec.len())
    } else {
        raw
    };
    let matched = raw.is_some();
    let sel = matched != s.invert;
    let spans = if cfg!(target_vendor = "apple") && matchall && s.only_matching {
        // printline L900-902（probe-aa2 实测）：-o + matchall 不发出任何
        // 区间（defer 路径收集的区间亦不发出）；命中计数/rc 照常。
        Vec::new()
    } else if s.only_matching && sel && !s.invert {
        if s.line_regexp {
            // 实测：-x -o 发出覆盖区间（如 `-Exo '(ab)+'` 于 "abab" → "abab"）
            vec![raw.expect("coverage match")]
        } else if s.word_regexp {
            word_all(matcher, rec, scratch)
        } else {
            matcher.find_all(rec, scratch)
        }
    } else {
        Vec::new()
    };
    (matched, sel, spans)
}

/// 着色高亮区间（M2-T12）：GNU print_line_middle 以编译 flag
/// `only_matching|color_option` 保留区间并在输出行重执行模式——本方等价
/// 枚举：`-x` → 覆盖区间（GNU 锚定执行语义）；`-w` → word_all（边界有效、
/// 零宽除）；其余 → find_all（最左最长不重叠、零宽除——GNU mid 回绕在该
/// 枚举下等价，见 format.rs 模块注释）。仅 color 开启时调用。
fn color_spans(
    matcher: &Matcher,
    rec: &[u8],
    scratch: &mut Vec<u8>,
    s: &Settings,
    matchall: bool,
) -> Vec<Match> {
    if cfg!(target_vendor = "apple") && matchall && !s.word_regexp && !s.line_regexp {
        // 快捷路径（procline L582）不收集区间 → matchidx=0 → printline
        // 走 grep_printline 裸行（无着色）。defer 路径（-w/-x + 其余
        // 模式）照常收集——空模式已剔除。
        return Vec::new();
    }
    if s.line_regexp {
        matcher
            .find(rec, scratch)
            .filter(|m| m.start == 0 && m.end == rec.len())
            .map(|m| vec![m])
            .unwrap_or_default()
    } else if s.word_regexp {
        word_all(matcher, rec, scratch)
    } else {
        matcher.find_all(rec, scratch)
    }
}

/// `-w` 最左「边界有效」匹配：GNU 实测是带约束搜索而非事后检查
/// （`afoo foo` 上 `-w foo` 命中第二个 foo）。零宽匹配恒不满足边界。
fn word_leftmost(matcher: &Matcher, rec: &[u8], scratch: &mut Vec<u8>) -> Option<Match> {
    let mut pos = 0;
    while pos <= rec.len() {
        let m = matcher.find_from(rec, scratch, pos)?;
        if engine::boundary_ok(rec, &m) {
            return Some(m);
        }
        pos = m.start + 1;
    }
    None
}

/// `-w` 的全部边界有效不重叠区间（`-o` 用）；零宽跳过并前进（GNU T11：
/// 零宽命中计数但不发区间——boundary_ok 现对零宽按边界规则判真，此处
/// 显式过滤防 `-o -w ''` 发空区间/死循环）。
fn word_all(matcher: &Matcher, rec: &[u8], scratch: &mut Vec<u8>) -> Vec<Match> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos <= rec.len() {
        let m = match matcher.find_from(rec, scratch, pos) {
            Some(m) => m,
            None => break,
        };
        if engine::boundary_ok(rec, &m) && !m.is_empty() {
            out.push(m);
            pos = m.end;
        } else {
            pos = m.start + 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::io::Cursor;

    // 唯一调用点在 GNU 专属测试（ere_leading_star_normalized_with_warning，
    // 批次 AA-2 平台门控）——Apple 构建死代码，随用者门控。
    #[cfg(not(target_vendor = "apple"))]
    fn count_occurrences(hay: &[u8], needle: &[u8]) -> usize {
        if needle.is_empty() {
            return hay.len() + 1;
        }
        hay.windows(needle.len()).filter(|w| *w == needle).count()
    }

    fn parse_args(args: &[&str]) -> Settings {
        crate::args::parse(&args.iter().map(OsString::from).collect::<Vec<_>>(), false).unwrap()
    }

    fn run_str(s: &Settings, stdin: &[u8]) -> (Vec<u8>, Vec<u8>, i32) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run(s, "grep-rs", Cursor::new(stdin), &mut out, &mut err);
        (out, err, code)
    }

    fn grep_str(args: &[&str], stdin: &[u8]) -> (Vec<u8>, Vec<u8>, i32) {
        run_str(&parse_args(args), stdin)
    }

    #[test]
    fn t01_t02_baseline() {
        let (out, _, code) = grep_str(&["hit"], b"miss\nhit\n");
        assert_eq!(out, b"hit\n");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["hit"], b"miss\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
    }

    #[test]
    fn t03_fixed_icase_number() {
        let (out, _, code) = grep_str(&["-Fin", "a.b"], b"axb\nA.B\n");
        assert_eq!(out, b"2:A.B\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t04_v_empty_pattern() {
        // '' 命中所有记录 → -v 选中集为空 → rc1（GNU 实测）。BSD/macOS 系统
        // regcomp 拒绝空模式（REG_EMPTY——CI macos-15-intel 实测），但 Apple
        // grep 自身以 matchall 绕过（本地批次 Y 实测：空模式命中）→ 产品层
        // Apple 平台合成空模式（synthetic_empty）——平台统一断言（批次 Z-远程
        // 的 rc2 分叉被此实测取代）。
        let (out, err, code) = grep_str(&["-v", "-e", ""], b"a\n\n");
        assert_eq!(out, b"");
        assert_eq!(err, b"");
        assert_eq!(code, 1);
    }

    #[test]
    fn t05_x_multi_patterns() {
        let (out, _, code) = grep_str(&["-x", "-e", "x", "-e", "y"], b"x\nxy\ny\n");
        assert_eq!(out, b"x\ny\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t06_double_dash() {
        let (out, _, code) = grep_str(&["--", "-n"], b"-n\nn\n");
        assert_eq!(out, b"-n\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t07_count() {
        let (out, _, code) = grep_str(&["-c", "x"], b"xx\nx\nz\n");
        assert_eq!(out, b"2\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t08_quiet() {
        let (out, _, code) = grep_str(&["-q", "x"], b"x\n");
        assert_eq!(out, b"");
        assert_eq!(code, 0);
    }

    #[test]
    fn t09_backref_bre() {
        let (out, _, code) = grep_str(&["-G", r"^\(ab\)\1$"], b"abab\nab\n");
        assert_eq!(out, b"abab\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t10_ere_o_longest() {
        let (out, _, code) = grep_str(&["-Eo", "a|ab"], b"ab\n");
        assert_eq!(out, b"ab\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t11_zero_width_o() {
        let (out, _, code) = grep_str(&["-o", "^"], b"abc\n");
        assert_eq!(out, b"");
        assert_eq!(code, 0);
    }

    #[test]
    fn t12_nbo() {
        let (out, _, code) = grep_str(&["-nbo", "ab"], b"x\nzab ab\n");
        assert_eq!(out, b"2:3:ab\n2:6:ab\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t13_context() {
        let (out, _, code) = grep_str(&["-n", "-C1", "x"], b"a\nx\nb\nx\nc\n");
        assert_eq!(out, b"1-a\n2:x\n3-b\n4:x\n5-c\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t14_z_nul_separator() {
        let (out, _, code) = grep_str(&["-z", "b"], b"a\0b\nc\0");
        assert_eq!(out, b"b\nc\0");
        assert_eq!(code, 0);
    }

    #[test]
    fn t15_m1() {
        let (out, _, code) = grep_str(&["-m1", "x"], b"x1\nx2\n");
        assert_eq!(out, b"x1\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t16_no_trailing_newline() {
        let (out, _, code) = grep_str(&["x"], b"x");
        assert_eq!(out, b"x\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t18_quiet_s_missing_stdin() {
        // T17/T18 涉及缺失文件：需要文件参数路径，见 tests/cli.rs 的
        // 真实子进程测试（含临时目录中 absent 不存在的保证）。
        // 此处固定 -q -s 组合的「不产生输出」半边。
        let (out, _, _) = grep_str(&["-qs", "x"], b"x\n");
        assert_eq!(out, b"");
    }

    #[test]
    fn word_regexp_boundaries() {
        // GNU 实测：标点为边界；下划线/字母数字为词字符
        let (out, _, code) = grep_str(&["-w", "foo"], b"foo,bar;foo.baz foo\nafoo\n");
        assert_eq!(out, b"foo,bar;foo.baz foo\n");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["-w", "foo"], b"_foo_\nfoo_foo\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
    }

    #[test]
    fn word_leftmost_continues_past_failed() {
        // GNU 实测：'afoo foo' 上 -w foo 命中（最左有效在第二个 foo）
        let (out, _, code) = grep_str(&["-w", "-o", "foo"], b"afoo foo\n");
        assert_eq!(out, b"foo\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn v_o_produces_nothing() {
        // GNU 实测：-v -o 无输出（选中行无匹配区间）
        let (out, _, code) = grep_str(&["-v", "-o", "ab"], b"ab ab\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
    }

    #[test]
    fn context_separator_and_merge() {
        // P8 实测：间隙 → "--"；相邻/重叠 → 合并
        let (out, _, _) = grep_str(&["-C1", "x"], b"a\nx\nb\nc\nd\nx\ne\n");
        assert_eq!(out, b"a\nx\nb\n--\nd\nx\ne\n");
        let (out, _, _) = grep_str(&["-C1", "x"], b"a\nx\nb\nc\nx\n");
        assert_eq!(out, b"a\nx\nb\nc\nx\n");
    }

    #[test]
    fn context_group_separator_custom() {
        let (out, _, _) = grep_str(
            &["-C1", "--group-separator=@@", "x"],
            b"a\nx\nb\nc\nd\nx\ne\n",
        );
        assert_eq!(out, b"a\nx\nb\n@@\nd\nx\ne\n");
        let (out, _, _) = grep_str(
            &["-C1", "--no-group-separator", "x"],
            b"a\nx\nb\nc\nd\nx\ne\n",
        );
        assert_eq!(out, b"a\nx\nb\nd\nx\ne\n");
    }

    #[test]
    fn m_with_trailing_context() {
        // Y10 实测：-m1 -A2 于 "x a b c" → x,a,b；-m2 -A1 于 "x a x b x" → x,a,x,b
        let (out, _, _) = grep_str(&["-m1", "-A2", "x"], b"x\na\nb\nc\n");
        assert_eq!(out, b"x\na\nb\n");
        let (out, _, _) = grep_str(&["-m2", "-A1", "x"], b"x\na\nx\nb\nx\n");
        assert_eq!(out, b"x\na\nx\nb\n");
    }

    #[test]
    fn m_limit_selected_in_window_as_context() {
        // 实测：-m1 -C1 -n 于 "x x y" → "1:x\n2-x"（上限后窗口内选中行作上下文）
        let (out, _, _) = grep_str(&["-m1", "-C1", "-n", "x"], b"x\nx\ny\n");
        assert_eq!(out, b"1:x\n2-x\n");
    }

    #[test]
    fn v_context_combination() {
        // Y8 实测：-A1 -v x 于 "a x b" → a,x,b（上下文围绕未选中行）
        let (out, _, _) = grep_str(&["-A1", "-v", "x"], b"a\nx\nb\n");
        assert_eq!(out, b"a\nx\nb\n");
    }

    #[test]
    fn x_coverage_with_alternation() {
        // x1 实测：-Ex 'foo|barfoo' 于 "barfoo" 命中（最左最长覆盖）
        let (out, _, code) = grep_str(&["-Ex", "foo|barfoo"], b"barfoo\n");
        assert_eq!(out, b"barfoo\n");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["-Ex", "foo"], b"barfoo\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
    }

    #[test]
    #[cfg(not(target_vendor = "apple"))]
    fn ere_leading_star_normalized_with_warning() {
        // Y4 实测：GNU 对每颗前导星警告一次并忽略；glibc 会报错（D7 处置）。
        // Apple 平台无归一化管线（批次 AA-2 plain 直通）——分叉断言见
        // apple_no_normalize_bare_regcomp_errors。
        let (out, err, code) = grep_str(&["-E", "*a"], b"xa\n");
        assert_eq!(out, b"xa\n");
        assert_eq!(code, 0);
        assert_eq!(err, b"grep-rs: warning: * at start of expression\n");
        let (out, err, code) = grep_str(&["-E", "***a"], b"a\n");
        assert_eq!(out, b"a\n");
        assert_eq!(code, 0);
        assert_eq!(
            count_occurrences(&err, b"warning: * at start of expression"),
            3
        );
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_no_normalize_bare_regcomp_errors() {
        // 批次 AA-2（Apple grep 无归一化管线：grep.c/util.c 无 stage-1/stage-2
        // 处置，全类型 plain 直通 regcomp）：前导操作符/花括号/裸 `\{` 由
        // BSD regcomp 直接拒绝——rc2 裸文案（系统 regerror，同库同文）、
        // 无警告、无 too_big 路径（probe-aa2 实测消息逐字核对）。
        let (out, err, code) = grep_str(&["-E", "*a"], b"xa\n");
        assert_eq!(out, b"");
        assert_eq!(code, 2);
        assert_eq!(err, b"grep-rs: repetition-operator operand invalid\n");
        let (out, err, code) = grep_str(&["-E", "***a"], b"a\n");
        assert_eq!(out, b"");
        assert_eq!(code, 2);
        assert_eq!(err, b"grep-rs: repetition-operator operand invalid\n");
        let (out, err, code) = grep_str(&["-E", "{2}"], b"xa\n");
        assert_eq!(out, b"");
        assert_eq!(code, 2);
        assert_eq!(err, b"grep-rs: repetition-operator operand invalid\n");
        let (out, err, code) = grep_str(&["-E", "{2,3}"], b"xa\n");
        assert_eq!(out, b"");
        assert_eq!(code, 2);
        assert_eq!(err, b"grep-rs: repetition-operator operand invalid\n");
        // BRE 前导 `\{2\}`（GNU normalize_bre F1 字面量化分支不生效）与裸 `\{`
        let (out, err, code) = grep_str(&["\\{2\\}a"], b"xa\n");
        assert_eq!(out, b"");
        assert_eq!(code, 2);
        assert_eq!(err, b"grep-rs: repetition-operator operand invalid\n");
        let (out, err, code) = grep_str(&["\\{"], b"xa\n");
        assert_eq!(out, b"");
        assert_eq!(code, 2);
        assert_eq!(err, b"grep-rs: braces not balanced\n");
        // 中段形态：无效区间 / 空分支 / 未闭括号——裸文案 rc2（与 GNU 同文族）
        let (out, err, code) = grep_str(&["-E", "a{2,1}"], b"xa\n");
        assert_eq!(out, b"");
        assert_eq!(code, 2);
        assert_eq!(err, b"grep-rs: invalid repetition count(s)\n");
        let (out, err, code) = grep_str(&["-E", "a|"], b"xa\n");
        assert_eq!(out, b"");
        assert_eq!(code, 2);
        assert_eq!(err, b"grep-rs: empty (sub)expression\n");
        let (out, err, code) = grep_str(&["-E", "("], b"xa\n");
        assert_eq!(out, b"");
        assert_eq!(code, 2);
        assert_eq!(err, b"grep-rs: parentheses not balanced\n");
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_compile_error_first_only_no_prefix() {
        // 批次 AA-2：Apple grep regcomp 循环仅报**首个**错误即退出
        // （grep.c:780-784 errx(2,"%s")）——无多错聚合、无 `-f` origin 前缀
        // （probe-aa2 实测；GNU 侧「全部错误 + origin 前缀」另有差分覆盖）。
        let (out, err, code) = grep_str(&["-E", "-e", "a(", "-e", "b["], b"x\n");
        assert_eq!(out, b"");
        assert_eq!(code, 2);
        assert_eq!(err, b"grep-rs: parentheses not balanced\n"); // 仅首个
        // -f 来源：错误无 `{文件}:{行号}: ` 前缀（GNU 模型有——分叉）
        let dir = std::env::temp_dir().join("grep_rs_apple_err_tests");
        let _ = std::fs::create_dir_all(&dir);
        let pbad = dir.join("pbad.pats");
        std::fs::write(&pbad, b"a(\nb[\n").unwrap();
        let (out, err, code) = run_str(&parse_args(&["-E", "-f", pbad.to_str().unwrap()]), b"x\n");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(out, b"");
        assert_eq!(code, 2);
        // 单行、无 "pbad.pats:1: " 前缀（消息 = 首个错误 "a(" 的 BSD 文案）
        assert_eq!(err, b"grep-rs: parentheses not balanced\n");
    }

    #[test]
    fn m0_short_circuit() {
        // GNU 实测：-m0 → rc1、无输出、无诊断（即使有缺失文件参数）。
        // Apple 批次 AA（A）：-m0 → dump 模式（全部行原样输出）——runner
        // dump 实现属 AA-4，届时补 Apple 侧断言。
        #[cfg(not(target_vendor = "apple"))]
        {
            let (out, err, code) = grep_str(&["-m0", "x"], b"x\n");
            assert_eq!(out, b"");
            assert_eq!(err, b"");
            assert_eq!(code, 1);
        }
    }

    #[test]
    fn pcre_patterns_work() {
        // 运行库可用性前提（批次 Z）：macOS runner 未预装 pcre2（Apple grep
        // 本身无 -P——超出兼容目标的扩展）→ 打印 SKIP 跳过。
        if let Err(crate::engine::EngineError::PcreUnavailable(msg)) =
            crate::engine::pcre::PcreMatcher::new(b"x", false, false, false)
        {
            eprintln!("SKIP: pcre2 runtime unavailable: {msg}");
            return;
        }
        // M4-T1：-P 走 PCRE2（左端优先、单模式计数检查、pcre2 错误文案）
        let (out, _, code) = grep_str(&["-P", r"\d+"], b"abc123\n");
        assert_eq!(out, b"abc123\n");
        assert_eq!(code, 0);
        let (_, _, code) = grep_str(&["-P", r"\d+"], b"abc\n");
        assert_eq!(code, 1);
        // 左端优先（与 POSIX 最左最长不同）：'a|ab' 于 "ab" → "a"
        let (out, _, code) = grep_str(&["-Po", "a|ab"], b"ab\n");
        assert_eq!(out, b"a\n");
        assert_eq!(code, 0);
        // -x 覆盖（锚定）：'a|ab' 于 "ab" → "ab"；'a' 于 "ab" → 无
        let (out, _, code) = grep_str(&["-xPo", "a|ab"], b"ab\n");
        assert_eq!(out, b"ab\n");
        assert_eq!(code, 0);
        let (_, _, code) = grep_str(&["-xP", "a"], b"ab\n");
        assert_eq!(code, 1);
        // 多模式（含内联 LF 拆分）→ 计数检查错误（GNU 实测文案）
        let (_, err, code) = grep_str(&["-P", "-e", "a", "-e", "b"], b"a\n");
        assert_eq!(code, 2);
        assert!(String::from_utf8_lossy(&err).contains("only supports a single pattern"));
        let (_, err, code) = grep_str(&["-P", "-e", "a\nb"], b"a\n");
        assert_eq!(code, 2);
        assert!(String::from_utf8_lossy(&err).contains("only supports a single pattern"));
        // 非法正则 → pcre2 原文 rc2（同库同文）
        let (_, err, code) = grep_str(&["-P", "("], b"x\n");
        assert_eq!(code, 2);
        assert!(String::from_utf8_lossy(&err).contains("parenthesis"));
    }

    #[test]
    fn traversal_recursive_tree() {
        // M3-T1：-r 流式遍历（隔离临时目录——项目安全边界：不遍历真实目录）。
        // 输出顺序 = readdir 顺序（非确定），断言排序后的行集合。
        let dir = std::env::temp_dir().join("grep_rs_runner_r_tests");
        let _ = std::fs::create_dir_all(dir.join("sub"));
        std::fs::write(dir.join("a.txt"), b"hit\n").unwrap();
        std::fs::write(dir.join("sub/b.txt"), b"miss\nhit\n").unwrap();
        std::fs::write(dir.join("sub/c.txt"), b"miss\n").unwrap();
        let dir_s = dir.to_str().unwrap().to_string();
        let sorted = |args: &[&str]| {
            let s = parse_args(args);
            let (out, err, code) = run_str(&s, b"");
            let mut lines: Vec<Vec<u8>> = out
                .split(|&b| b == b'\n')
                .filter(|l| !l.is_empty())
                .map(|l| l.to_vec())
                .collect();
            lines.sort();
            (lines, err, code)
        };
        let (lines, err, code) = sorted(&["-r", "hit", &dir_s]);
        let mut expect: Vec<Vec<u8>> = vec![
            format!("{dir_s}/a.txt:hit").into_bytes(),
            format!("{dir_s}/sub/b.txt:hit").into_bytes(),
        ];
        expect.sort();
        assert_eq!(lines, expect);
        assert!(err.is_empty());
        assert_eq!(code, 0);
        // -h 覆盖前缀（H74 实测）
        let (lines, _, code) = sorted(&["-r", "-h", "hit", &dir_s]);
        let expect_nh: Vec<Vec<u8>> = vec![b"hit".to_vec(), b"hit".to_vec()];
        assert_eq!(lines, expect_nh);
        assert_eq!(code, 0);
        // --include 过滤（basename，G06 实测）：仅 a.txt
        let (lines, _, code) = sorted(&["-r", "--include=a.txt", "hit", &dir_s]);
        assert_eq!(lines, vec![format!("{dir_s}/a.txt:hit").into_bytes()]);
        assert_eq!(code, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn conflicting_matchers() {
        // 解析层错误（不经过 runner）：走 crate::run 全路径
        let argv: Vec<OsString> = ["-EF", "x"].iter().map(OsString::from).collect();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = crate::run(
            OsString::from("grep-rs"),
            argv,
            Cursor::new(b"x\n"),
            &mut out,
            &mut err,
        );
        // GNU 实测：解析层冲突报错 rc2。Apple 批次 AA（N14）：无冲突错误
        // ——最后字母胜（F → 固定串）→ 正常匹配 rc0。
        #[cfg(not(target_vendor = "apple"))]
        {
            assert_eq!(code, 2);
            assert!(String::from_utf8_lossy(&err).contains("conflicting matchers"));
        }
        #[cfg(target_vendor = "apple")]
        {
            assert_eq!(code, 0);
            assert_eq!(out, b"x\n");
            assert!(err.is_empty());
        }
    }

    #[test]
    fn invalid_pattern_message() {
        let (_, err, code) = grep_str(&["["], b"x\n");
        assert_eq!(code, 2);
        assert!(!err.is_empty());
    }

    #[test]
    fn f_file_patterns() {
        // 用临时文件验证 -f 语义（空文件、只含换行、常规）
        let dir = std::env::temp_dir().join("grep_rs_runner_f_tests");
        let _ = std::fs::create_dir_all(&dir);
        let empty = dir.join("empty.pats");
        let nl = dir.join("nl.pats");
        let norm = dir.join("norm.pats");
        std::fs::write(&empty, b"").unwrap();
        std::fs::write(&nl, b"\n").unwrap();
        std::fs::write(&norm, b"x\ny").unwrap(); // 无尾随换行
        let s_empty = parse_args(&["-f", empty.to_str().unwrap()]);
        let (out, _, code) = run_str(&s_empty, b"a\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1); // 实测：空模式文件 → 零模式 → 不命中
        let s_nl = parse_args(&["-f", nl.to_str().unwrap()]);
        let (out, err, code) = run_str(&s_nl, b"a\n\nb\n");
        // 空模式（文件只含换行 → 一个空模式）命中所有记录（GNU 实测；Apple
        // grep 自身 matchall 绕过 REG_EMPTY——本地批次 Y 实测同向；产品层
        // Apple 平台 synthetic_empty）——平台统一断言（批次 Z-远程分叉被
        // 取代）。
        assert_eq!(out, b"a\n\nb\n");
        assert!(err.is_empty(), "stderr: {err:?}");
        assert_eq!(code, 0); // 实测：只含换行 → 一个空模式 → 全命中
        let s_norm = parse_args(&["-f", norm.to_str().unwrap()]);
        let (out, _, code) = run_str(&s_norm, b"x\ny\nz\n");
        assert_eq!(out, b"x\ny\n");
        assert_eq!(code, 0); // 无尾随换行的最后一段也是模式
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_pattern_source_is_usage_error() {
        let parsed = crate::args::parse(&[], false);
        assert!(parsed.is_err());
    }

    // ---- 批次 AA-2：Apple matchall 模型（空模式）平台分叉 ----
    // Apple grep（grep.c add_pattern + util.c procline L577-599，probe-aa2
    // 实测）：空模式 → 全局 matchall，不入模式数组；GNU：空模式保留在列表
    // （零宽命中）。分叉用例双侧锁定（GNU 侧由 Linux CI 差分对真实 GNU 校验）。

    #[test]
    fn matchall_w_empty_record_fork() {
        // `-w ''` 于空记录：Apple matchall+仅空模式+wflag → 恒不中 rc1；
        // GNU/本方 GNU 模型：零宽 (0,0) 边界有效 → 命中发出空行 rc0。
        let (out, _, code) = grep_str(&["-w", ""], b"\n");
        #[cfg(target_vendor = "apple")]
        {
            assert_eq!(out, b"");
            assert_eq!(code, 1);
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            assert_eq!(out, b"\n");
            assert_eq!(code, 0);
        }
    }

    #[test]
    fn matchall_w_defer_fork() {
        // 混合（空模式 + 实模式）+ -w：Apple defer 其余模式（空模式剔除）
        // → "  " 记录不中；GNU：synthetic 零宽在 "  " 间边界有效 → 命中。
        let (out, _, code) = grep_str(&["-w", "-e", "", "-e", "a"], b"a\n  \n");
        assert_eq!(code, 0);
        #[cfg(target_vendor = "apple")]
        assert_eq!(out, b"a\n");
        #[cfg(not(target_vendor = "apple"))]
        assert_eq!(out, b"a\n  \n");
    }

    #[test]
    fn matchall_o_defer_fork() {
        // -o + matchall（defer 路径）：Apple printline L900-902 不发出任何
        // 区间（rc 仍计命中）；GNU：零宽除 → 发出 "a"。
        let (out, _, code) = grep_str(&["-o", "-w", "-e", "", "-e", "a"], b"a\n");
        assert_eq!(code, 0);
        #[cfg(target_vendor = "apple")]
        assert_eq!(out, b"");
        #[cfg(not(target_vendor = "apple"))]
        assert_eq!(out, b"a\n");
    }

    #[test]
    fn matchall_unified_cases() {
        // 平台一致用例（probe-aa2 双侧实测同值）：
        // - 空模式单独：无 -w/-x → 全行命中；-v → 反选空集 rc1；-c → 计数。
        let (out, _, code) = grep_str(&[""], b"a\nb\n");
        assert_eq!(out, b"a\nb\n");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["-v", "-e", ""], b"a\nb\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
        let (out, _, code) = grep_str(&["-c", ""], b"a\nb\n");
        assert_eq!(out, b"2\n");
        assert_eq!(code, 0);
        // -x + 空记录（Apple L579 短路 / GNU 零宽覆盖）→ 命中空行。
        let (out, _, code) = grep_str(&["-x", "-e", "", "-e", "a"], b"\n");
        assert_eq!(out, b"\n");
        assert_eq!(code, 0);
        // 内联尾随 \n（Apple strsep 空 token → matchall；GNU 尾随空模式）
        // → 无 -w/-x 时全行命中。
        let (out, _, code) = grep_str(&["a\n"], b"a\nb\n");
        assert_eq!(out, b"a\nb\n");
        assert_eq!(code, 0);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_matchall_color_plain() {
        // 快捷路径（procline L582，无 -w/-x）不收集区间 → matchidx=0 →
        // printline 走裸行（无 SGR）；defer 路径照常着色（空模式已剔除）。
        let (out, _, code) = grep_str(&["--color=always", "-e", "", "-e", "a"], b"a\nb\n");
        assert_eq!(code, 0);
        assert_eq!(out, b"a\nb\n"); // 裸行（快捷路径全命中，无着色）
        let (out, _, code) = grep_str(&["--color=always", "-w", "-e", "", "-e", "a"], b"a\n");
        assert_eq!(code, 0);
        assert!(out.contains(&0x1b), "defer 路径应着色: {out:?}");
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_z_newline_sensitive() {
        // 批次 AA-2 垫片 REG_NEWLINE：-z 记录含内嵌 \n → `.` 不匹配 \n、
        // `$`/`^` 在 \n 边界附加命中（probe-aa2 -z 电池 apple 侧实测）。
        let (out, _, code) = grep_str(&["-z", "a.b"], b"a\nb\0");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
        let (out, _, code) = grep_str(&["-z", "a$"], b"a\nb\0");
        assert_eq!(code, 0);
        assert!(out.starts_with(b"a\nb"), "-z 发出记录: {out:?}");
        let (out, _, code) = grep_str(&["-z", "^b"], b"a\nb\0");
        assert_eq!(code, 0);
        assert!(out.starts_with(b"a\nb"), "-z 发出记录: {out:?}");
    }

    // ---- 批次 AA-3：Apple 二进制/编码模型（库内、进程内确定性——
    // Cursor 输入无管道短读时序；内容全 ASCII/NUL，locale 无关：
    // 测试进程继承 locale 下 locale_guard 恒 None（cfg!(test) 门）、
    // -F 多字节规则不触发；编码/locale 切换行为归 CLI 子进程测试）----

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_aa3_message_stdout_format() {
        // 消息 = stdout 裸 `Binary file (standard input) matches\n`
        // （errstr[7]）；无命中 → 无消息 rc1（lines==0）。
        let bin_in = b"hello\nworld\0tail\n";
        let (out, err, code) = grep_str(&["hello"], bin_in);
        assert_eq!(out, b"Binary file (standard input) matches\n");
        assert_eq!(err, b"");
        assert_eq!(code, 0);
        let (out, err, code) = grep_str(&["zzz"], bin_in);
        assert_eq!(out, b"");
        assert_eq!(err, b"");
        assert_eq!(code, 1);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_aa3_window_boundary_32768() {
        // 检测窗口 = 首读 ≤32768（MAXBUFSIZ）：NUL@32767 → 检测（消息）；
        // NUL@32768 → 不检测（文本处理、行发出）。probe-aa3 文件实测同界。
        let mut pre = vec![b'a'; 16384];
        pre.push(b'\n');
        let mut w_in = pre.clone();
        w_in.extend_from_slice(&vec![b'a'; 16382]); // NUL@32767
        w_in.push(0);
        w_in.extend_from_slice(b"END\n");
        let (out, _, code) = grep_str(&["END"], &w_in);
        assert_eq!(out, b"Binary file (standard input) matches\n");
        assert_eq!(code, 0);
        let mut w_out = pre.clone();
        w_out.extend_from_slice(&vec![b'a'; 16383]); // NUL@32768
        w_out.push(0);
        w_out.extend_from_slice(b"END\n");
        let mut expect = vec![b'a'; 16383];
        expect.push(0);
        expect.extend_from_slice(b"END\n");
        let (out, _, code) = grep_str(&["END"], &w_out);
        assert_eq!(out, expect);
        assert_eq!(code, 0);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_aa3_count_line_model_and_suppression() {
        // 计数按 \n 行（NUL 是内容、`.` 命中 NUL——GNU 段模型分叉）；
        // supp（pc.binary）不抑制计数。
        let seg = b"a\0b\nmatch\0x\n";
        let (out, _, code) = grep_str(&["-c", "a.b"], seg);
        assert_eq!(out, b"1\n");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["-c", "a"], seg);
        assert_eq!(out, b"2\n");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["-c", "zzz"], seg);
        assert_eq!(out, b"0\n");
        assert_eq!(code, 1);
        // -q 抑制 -c/-l 输出（rdar 10680370）
        let (out, _, code) = grep_str(&["-c", "-q", "a"], b"a\nb\n");
        assert_eq!(out, b"");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["-c", "-q", "zzz"], b"a\nb\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_aa3_skip_bypasses_output_blocks() {
        // -I（BINFILE_SKIP）：检测 → 首记录早退——绕过全部输出块
        //（-c 计数「0」、-L 列名都不发）；空文件零读 → 无检测 → 正常。
        let bin_in = b"hello\nworld\0tail\n";
        for args in [
            vec!["-I", "hello"],
            vec!["-I", "-c", "hello"],
            vec!["-I", "-L", "hello"],
            vec!["-I", "-l", "hello"],
        ] {
            let (out, err, code) = grep_str(&args, bin_in);
            assert_eq!(out, b"", "{args:?}");
            assert_eq!(err, b"", "{args:?}");
            assert_eq!(code, 1, "{args:?}");
        }
        // 未检测 → 正常处理；空文件 -I -L → 列名
        let (out, _, code) = grep_str(&["-I", "hello"], b"hello\n");
        assert_eq!(out, b"hello\n");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["-I", "-L", "hello"], b"");
        assert_eq!(out, b"(standard input)\n");
        assert_eq!(code, 1);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_aa3_v_message_requires_selection() {
        // 消息条件 = lines≠0（本文件选中贡献，-v 反转后）：全匹配 →
        // 零选中 → 无消息 rc1（GNU 事件行模型分叉）。
        let vbin = b"hello\nxhello\0y\n";
        let (out, _, code) = grep_str(&["-v", "hello"], vbin);
        assert_eq!(out, b"");
        assert_eq!(code, 1);
        let (out, _, code) = grep_str(&["-v", "zzz"], vbin);
        assert_eq!(out, b"Binary file (standard input) matches\n");
        assert_eq!(code, 0);
    }

    #[test]
    #[cfg(target_vendor = "apple")]
    fn apple_aa3_text_mode_and_m_limit_message() {
        // -a：文本处理（行发出、无消息；检测仍发生——locale 切换语义
        // 归 CLI）；-m 达限 break 后消息仍发（输出块在循环尾）。
        let bin_in = b"hello\nworld\0tail\n";
        let (out, _, code) = grep_str(&["-a", "hello"], bin_in);
        assert_eq!(out, b"hello\n");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["-m1", "hello"], bin_in);
        assert_eq!(out, b"Binary file (standard input) matches\n");
        assert_eq!(code, 0);
    }
}
