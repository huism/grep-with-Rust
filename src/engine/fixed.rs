//! `-F` 固定字符串匹配：纯 Rust 字节级搜索，不经过正则引擎。
//!
//! GNU 实测定下的语义（docs/COMPATIBILITY.md）：
//! - 空模式字符串（`-e ''`）命中所有记录（零宽）；`-v -e ''` 选中集为空（T04）。
//! - 空模式**文件**（0 字节）＝无模式 → 一律不命中（rc=1）；只含换行的
//!   `-f` 文件＝一个空模式 → 命中所有。该区分在 `-f` 解析层落实（runner）。
//! - 多模式或关系；`-o` 的最左规则与同起始优先级：实测 GNU `-Fo -e a -e ab`
//!   于 "ab" 输出 "ab"（最长优先）✓ 本实现一致。
//! - `-i`：GNU 在 UTF-8 locale 下做 Unicode 折叠（实测 ÉCOLE~École）；
//!   本实现先做 ASCII 折叠，非 ASCII 折叠属 M4-T2（差异登记）。
//! - 固定串原生支持模式/记录内嵌 NUL（POSIX 引擎的差异 D6 不适用）。
//!
//! 性能：朴素扫描；正确性基线建立后按 M5-T4 换 memchr/Commentz-Walter。

use super::Match;

#[derive(Debug)]
pub struct FixedMatcher {
    pats: Vec<Vec<u8>>,
    icase: bool,
}

impl FixedMatcher {
    pub fn new(pats: Vec<Vec<u8>>, icase: bool) -> Self {
        Self { pats, icase }
    }

    /// 字节（串）比较；icase 时按 ASCII 折叠比较（M4-T2 扩展 Unicode）。
    /// clippy::manual_ignore_case_cmp 豁免：建议的 `eq_ignore_ascii_case`
    /// 面向 str/整体切片，此处需要逐字节折叠语义（未来换 Unicode 折叠），
    /// 保留显式实现。
    #[allow(clippy::manual_ignore_case_cmp)]
    fn bytes_eq(&self, a: &[u8], b: &[u8]) -> bool {
        if !self.icase {
            return a == b;
        }
        a.iter()
            .zip(b)
            .all(|(x, y)| x.to_ascii_lowercase() == y.to_ascii_lowercase())
    }

    /// 单模式最左出现位置（起始 ≥ from）。空模式 → 在 `from` 处零宽命中
    /// （随 from 前进，避免 `-w` 迭代死循环；GNU 实测 `-w ''` 永不命中，
    /// 由 boundary_ok 对零宽恒假保证）。
    fn find_in(&self, rec: &[u8], pat: &[u8], from: usize) -> Option<Match> {
        if from > rec.len() {
            return None;
        }
        if pat.is_empty() {
            return Some(Match::new(from, from));
        }
        if pat.len() > rec.len() {
            return None;
        }
        let plen = pat.len();
        let last_start = rec.len() - plen;
        if from > last_start {
            return None;
        }
        for i in from..=last_start {
            if self.bytes_eq(&rec[i..i + plen], pat) {
                return Some(Match::new(i, i + plen));
            }
        }
        None
    }

    pub fn is_match(&self, rec: &[u8]) -> bool {
        self.pats.iter().any(|p| self.find_in(rec, p, 0).is_some())
    }

    /// 最左匹配；同起始取最长、再同取模式序靠前（GNU 实测一致）。
    pub fn find(&self, rec: &[u8]) -> Option<Match> {
        self.find_from(rec, 0)
    }

    pub fn find_from(&self, rec: &[u8], from: usize) -> Option<Match> {
        self.pats
            .iter()
            .enumerate()
            .filter_map(|(i, p)| self.find_in(rec, p, from).map(|m| (m, i)))
            .min_by_key(|(m, i)| (m.start, std::cmp::Reverse(m.end), *i))
            .map(|(m, _)| m)
    }

    /// `-o` 输出区间：收集全部出现，按（起始升序、同起始最长优先）贪心
    /// 取不重叠；零宽（空模式）不输出（与 POSIX 引擎规则一致，GNU 实测
    /// `-Fo -e ''` 输出空但 rc=0）。
    pub fn find_all(&self, rec: &[u8]) -> Vec<Match> {
        let mut cands: Vec<Match> = Vec::new();
        for p in &self.pats {
            if p.is_empty() || p.len() > rec.len() {
                continue;
            }
            let plen = p.len();
            for i in 0..=(rec.len() - plen) {
                if self.bytes_eq(&rec[i..i + plen], p) {
                    cands.push(Match::new(i, i + plen));
                }
            }
        }
        cands.sort_unstable_by_key(|m| (m.start, std::cmp::Reverse(m.end)));
        let mut out = Vec::new();
        let mut last_end = 0usize;
        for m in cands {
            if m.start >= last_end {
                last_end = m.end;
                out.push(m);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_not_regex() {
        // T03 的固定串部分：'a.b' 是字面量，不匹配 "axb"
        let f = FixedMatcher::new(vec![b"a.b".to_vec()], false);
        assert!(!f.is_match(b"axb"));
        assert!(f.is_match(b"x a.b y"));
    }

    #[test]
    fn icase_ascii_fold() {
        // GNU 实测：-i -F hello 命中 "Hello"（ASCII 部分）
        let f = FixedMatcher::new(vec![b"a.b".to_vec()], true);
        assert!(f.is_match(b"A.B"));
        assert!(f.is_match(b"a.b"));
        let f2 = FixedMatcher::new(vec![b"a.b".to_vec()], false);
        assert!(!f2.is_match(b"A.B"));
    }

    #[test]
    fn empty_pattern_matches_all() {
        let f = FixedMatcher::new(vec![b"".to_vec()], false);
        assert!(f.is_match(b""));
        assert!(f.is_match(b"anything"));
        assert_eq!(f.find(b"abc"), Some(Match::new(0, 0)));
        assert!(f.find_all(b"abc").is_empty()); // 零宽不输出
    }

    #[test]
    fn no_patterns_never_match() {
        let f = FixedMatcher::new(vec![], false);
        assert!(!f.is_match(b"anything"));
    }

    #[test]
    fn multi_pattern_leftmost_longest() {
        let f = FixedMatcher::new(vec![b"a".to_vec(), b"ab".to_vec()], false);
        // 同起始 0：最长 "ab" 优先（GNU 实测 `-Fo -e a -e ab` 于 "ab" → "ab"）
        assert_eq!(f.find(b"ab"), Some(Match::new(0, 2)));
        assert_eq!(f.find_all(b"ab"), vec![Match::new(0, 2)]);
    }

    #[test]
    fn nonoverlapping_scan() {
        let f = FixedMatcher::new(vec![b"aa".to_vec()], false);
        assert_eq!(
            f.find_all(b"aaaa"),
            vec![Match::new(0, 2), Match::new(2, 4)]
        );
        // 重叠候选被贪心跳过
        let f2 = FixedMatcher::new(vec![b"ab".to_vec(), b"bc".to_vec()], false);
        assert_eq!(f2.find_all(b"abc"), vec![Match::new(0, 2)]);
    }

    #[test]
    fn find_from_skips_earlier() {
        let f = FixedMatcher::new(vec![b"foo".to_vec()], false);
        // GNU 实测：'afoo foo' 上 -w foo 的最左有效匹配在第二个 foo
        assert_eq!(f.find_from(b"afoo foo", 0), Some(Match::new(1, 4)));
        assert_eq!(f.find_from(b"afoo foo", 2), Some(Match::new(5, 8)));
        assert_eq!(f.find_from(b"afoo foo", 6), None);
    }

    #[test]
    fn nul_bytes_in_pattern_and_record() {
        // 固定串原生支持 NUL（POSIX 引擎的差异 D6 不适用于 -F）
        let f = FixedMatcher::new(vec![b"a\0b".to_vec()], false);
        assert!(f.is_match(b"xa\0by"));
        assert!(!f.is_match(b"xab y"));
        assert_eq!(f.find(b"xa\0by"), Some(Match::new(1, 4)));
    }
}
