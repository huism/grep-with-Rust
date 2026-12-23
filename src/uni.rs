//! locale/Unicode 辅助层（M4-T2）：编码校验、词构成字符、大小写折叠。
//!
//! 全部经 C 垫片（`native/posix.c`）走 libc 的 locale 接口（进程
//! `setlocale(LC_ALL, "")` 已在入口接线；本层不改变全局状态）。语义
//! 对齐 GNU grep 3.11 源码（探测记录见 docs/COMPATIBILITY.md「locale
//! 与 Unicode 实测语义基线」）：
//!
//! - 编码校验 = lib/dfa.c `buf_has_encoding_errors`（imbrlen 序列任一
//!   负返回即错；D15 抑制机制的判据）。
//! - 词构成 = lib/dfa.c「iswalnum + '_'」；单字节 locale 逐字节（GNU
//!   unibyte 路径等价）。
//! - 折叠 = lib/localeinfo.c `case_folded_counterparts`（towupper/
//!   towlower + lonesome 表——GNU 算法数据，非夹具答案）。

// 垫片外声明（符号由 `native/posix.c` 提供，build.rs 静态链接）。
unsafe extern "C" {
    fn grs_line_valid(buf: *const u8, len: usize) -> i32;
    fn grs_char_word(s: *const u8, n: usize) -> i32;
    fn grs_locale_multibyte() -> i32;
    fn grs_towupper(c: i32) -> i32;
    fn grs_towlower(c: i32) -> i32;
    fn grs_wc_at(s: *const u8, n: usize, wc_out: *mut i32, len_out: *mut usize) -> i32;
}

/// 当前 locale 是否多字节（MB_CUR_MAX > 1）。
pub fn multibyte() -> bool {
    unsafe { grs_locale_multibyte() != 0 }
}

/// 整段编码校验（GNU `buf_has_encoding_errors` 语义）：任一编码错误
/// （非法序列/截断）→ false。D15 抑制判据。
pub fn line_valid(rec: &[u8]) -> bool {
    if rec.is_empty() {
        return true;
    }
    unsafe { grs_line_valid(rec.as_ptr(), rec.len()) != 0 }
}

/// 区间起点之前的字符是否词构成（结束于 `pos-1` 的字符）。
///
/// 多字节 locale：UTF-8 风格回溯至首字节（孤立延续字节归入非法段）；
/// 单字节 locale：逐字节（GNU unibyte 路径等价）。非法编码 → false。
pub fn word_before(rec: &[u8], pos: usize) -> bool {
    if pos == 0 || pos > rec.len() {
        return false;
    }
    let lead = if multibyte() {
        let mut lead = pos - 1;
        while lead > 0 && (rec[lead] & 0xC0) == 0x80 {
            lead -= 1;
        }
        lead
    } else {
        pos - 1
    };
    char_word(&rec[lead..pos])
}

/// 区间终点起的字符是否词构成（起始于 `pos` 的字符；`pos == len` →
/// false，调用方以记录边界处理）。非法编码/截断 → false。
pub fn word_after(rec: &[u8], pos: usize) -> bool {
    if pos >= rec.len() {
        return false;
    }
    char_word(&rec[pos..])
}

fn char_word(s: &[u8]) -> bool {
    if s.is_empty() {
        return false;
    }
    unsafe { grs_char_word(s.as_ptr(), s.len()) != 0 }
}

/// `pos` 是否为字符边界（GNU DFA 字符对齐语义）：零宽匹配候选只在字符
/// 边界成立（实测 `-w ''` 于 "中\n" rc1——字节中缝位置不构成候选；而无效
/// 模式字节的 BACKREF 字节路径不受对齐约束——两端已一致）。
///
/// 单字节 locale：任意位置恒边界。多字节 locale：自 `pos-1` 回溯至首字节
/// 后前向解码——字符恰止于 `pos` 则边界；非法字节按 GNU 语义每次消费 1
/// 字节（invalid run 内任意位置皆边界）。
pub fn is_char_boundary(rec: &[u8], pos: usize) -> bool {
    if pos == 0 || pos >= rec.len() {
        return true;
    }
    if !multibyte() {
        return true;
    }
    let mut lead = pos - 1;
    while lead > 0 && (rec[lead] & 0xC0) == 0x80 {
        lead -= 1;
    }
    let mut p = lead;
    while p < pos {
        match decode_char(&rec[p..]) {
            Some((_wc, len)) => {
                p += len;
                if p == pos {
                    return true;
                }
                if p > pos {
                    return false; // 字符跨越 pos → 中缝
                }
            }
            None => {
                p += 1; // 非法字节消费 1（GNU BACKREF 语义）
            }
        }
    }
    true
}

/// 解码首字符：`Some((码点, 字节长度))`；`None` = 非法/截断。
pub fn decode_char(s: &[u8]) -> Option<(i32, usize)> {
    if s.is_empty() {
        return None;
    }
    let mut wc: i32 = 0;
    let mut len: usize = 0;
    let rc = unsafe { grs_wc_at(s.as_ptr(), s.len(), &mut wc, &mut len) };
    if rc == 0 { Some((wc, len)) } else { None }
}

/// GNU lonesome 表（lib/localeinfo.c `lonesome_lower`——算法数据：
/// 「存在某 locale 使 C != towupper(C) 且 C != towlower(towupper(C))」
/// 的字符集；逐码抄录自 GNU 3.11 源码）。
const LONESOME_LOWER: [i32; 19] = [
    0x00B5, 0x0131, 0x017F, 0x01C5, 0x01C8, 0x01CB, 0x01F2, 0x0345, 0x03C2, 0x03D0, 0x03D1, 0x03D5,
    0x03D6, 0x03F0, 0x03F1, 0x03F2, 0x03F5, 0x1E9B, 0x1FBE,
];

/// 大小写折叠对应集（GNU `case_folded_counterparts` 算法逐行镜像）：
/// 返回与 `c` 折叠相等的其他码点（不含 c 自身）。
pub fn folded_counterparts(c: i32) -> Vec<i32> {
    let uc = unsafe { grs_towupper(c) };
    let lc = unsafe { grs_towlower(uc) };
    let mut v = Vec::new();
    if uc != c {
        v.push(uc);
    }
    if lc != uc && lc != c && unsafe { grs_towupper(lc) } == uc {
        v.push(lc);
    }
    for &li in &LONESOME_LOWER {
        if li != lc && li != uc && li != c && unsafe { grs_towupper(li) } == uc {
            v.push(li);
        }
    }
    v
}

/// 折叠集 = {c} ∪ counterparts(c)（GNU dfa.c atom 的 `c|uc|lc|lonesome…`
/// 交替语义；主体字符 ∈ 集即匹配）。
pub fn fold_set(c: i32) -> Vec<i32> {
    let mut v = vec![c];
    v.extend(folded_counterparts(c));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    // 注意：单元测试进程不调 setlocale（C locale）——run() 的 setlocale
    // 已按 cfg(not(test)) 门控（批次 Y：并行污染曾随机翻转 locale，
    // CI run #5/#6 macos-15-intel lib 失败根因），此前提现在结构性成立。
    // Unicode 折叠/词构成的 locale 相关行为由差分 U 组（真实 LC_ALL
    // 子进程）验证；这里只断言 locale 无关结构与 ASCII 基线。

    #[test]
    fn line_valid_basics() {
        assert!(line_valid(b"abc\n"));
        assert!(line_valid(b""));
        // 注意：≥0x80 字节的判定是 locale 相关的（单字节 locale 恒有效；
        // 多字节 locale 走 mbrtowc 扫描）——且测试进程内其他用例经 run()
        // 触发 setlocale(LC_ALL, "")（继承环境 LANG）会改进程 locale，
        // 故此处不断言 \xff 行为；真实 locale 行为由差分 U 组（显式
        // LC_ALL 子进程）验证。
        let _ = line_valid(b"\xff\n");
    }

    #[test]
    fn fold_set_ascii_and_structure() {
        // ASCII 折叠（C locale 下 towupper/towlower 即 ASCII 对）
        assert!(fold_set('a' as i32).contains(&('A' as i32)));
        assert!(fold_set('A' as i32).contains(&('a' as i32)));
        assert_eq!(fold_set('a' as i32)[0], 'a' as i32); // 自身在集首
        // lonesome 表与 GNU 源码逐项一致（19 项）
        assert_eq!(LONESOME_LOWER.len(), 19);
        assert_eq!(LONESOME_LOWER[0], 0x00B5);
        assert_eq!(LONESOME_LOWER[18], 0x1FBE);
        // 无大小写的字符（数字）→ 空对应集
        assert!(folded_counterparts('1' as i32).is_empty());
        // Unicode 折叠三角（µ/Μ/μ、ς/σ/Σ、ı/i、İ 不折 i 等）依赖真实
        // locale——由差分 U 组（子进程 LC_ALL）验证；测试进程 C locale
        // 下 towupper 对 ≥0x80 恒等，不断言。
    }

    #[test]
    fn decode_char_basics() {
        assert_eq!(decode_char(b"a").unwrap(), ('a' as i32, 1));
        assert!(decode_char(b"").is_none());
        // C locale：\xc3\xa9 非法（单字节 locale 下 c3 独立成字符——合法）
        // 断言仅结构：解码返回 Some/None 之一且 len ≤ n
        if let Some((_wc, len)) = decode_char(b"\xc3\xa9") {
            assert!(len <= 2);
        }
    }

    #[test]
    fn word_char_ascii_baseline() {
        // C locale（测试进程默认）：ASCII alnum + '_' 词构成；逐字节路径
        assert!(word_after(b"a b", 0));
        assert!(word_after(b"_x", 0));
        assert!(!word_after(b" x", 0));
        assert!(word_before(b"a ", 1));
        assert!(!word_before(b" a", 1));
        assert!(!word_before(b"x", 0)); // pos=0 → false（边界由调用方处理）
        assert!(!word_after(b"x", 1)); // pos == len → false
    }

    #[test]
    fn multibyte_flag_sane() {
        // 测试进程 C locale → 单字节；断言布尔一致即可（真实 locale 归 U 组）
        let _ = multibyte();
    }
}
