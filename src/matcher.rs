use crate::{
    args::{Args, Syntax},
    regex_engine::{Perl, Posix},
};
use std::{ffi::CStr, ops::Range};
unsafe extern "C" {
    fn iswalnum(c: u32) -> i32;
}
pub fn utf8() -> bool {
    unsafe { CStr::from_ptr(libc::nl_langinfo(libc::CODESET)) }
        .to_bytes()
        .eq_ignore_ascii_case(b"UTF-8")
}
enum Engine {
    Literal(Vec<u8>),
    Posix(Posix),
    Perl(Perl),
}
pub struct Matcher {
    engines: Vec<Engine>,
    selectors: Vec<Option<(Posix, bool)>>,
    nullable_gap: bool,
    word: bool,
    whole: bool,
    utf: bool,
}
impl Matcher {
    pub fn compile(a: &Args) -> Result<Self, String> {
        let utf = utf8();
        let mut engines = Vec::new();
        let mut selectors = Vec::new();
        let mut nullable_gap = false;
        let mut seen = std::collections::HashSet::new();
        for pattern in &a.patterns {
            if !seen.insert(pattern) {
                continue;
            }
            let mut selector = None;
            let engine = match a.syntax {
                Syntax::Perl => {
                    if !engines.is_empty() {
                        return Err("the -P option only supports a single pattern".into());
                    }
                    let mut bytes = Vec::new();
                    let (l, r): (&[u8], &[u8]) = if a.whole {
                        (br"\A(?:", br")\z")
                    } else if a.word {
                        (br"(?<!\w)(?:", br")(?!\w)")
                    } else {
                        (b"", b"")
                    };
                    bytes.extend(l);
                    bytes.extend(pattern);
                    bytes.extend(r);
                    Engine::Perl(Perl::new(&bytes, a.insensitive, utf)?)
                }
                Syntax::Fixed if !a.insensitive => Engine::Literal(pattern.clone()),
                _ => {
                    let mut bytes = Vec::new();
                    if a.syntax == Syntax::Fixed {
                        for b in pattern {
                            if br"\.^$[]*+?{}()|".contains(b) {
                                bytes.push(b'\\')
                            }
                            bytes.push(*b)
                        }
                    } else {
                        bytes.extend(pattern)
                    }
                    if a.syntax != Syntax::Fixed {
                        let lex = crate::selection::prepare(&bytes, a.syntax == Syntax::Extended)?;
                        let mut compiled = lex.pattern;
                        if lex.orphan_close && (a.word || a.whole) {
                            let (left, right): (&[u8], &[u8]) = if a.whole {
                                (b"^(", b")$")
                            } else {
                                (b"(^|[^[:alnum:]_])(", b")($|[^[:alnum:]_])")
                            };
                            compiled = [left, &compiled, right].concat();
                        }
                        if compiled != bytes {
                            selector = Some((
                                Posix::new(&compiled, a.syntax == Syntax::Extended, a.insensitive)?,
                                lex.orphan_close && (a.word || a.whole),
                            ));
                        }
                    }
                    Engine::Posix(Posix::new(
                        &bytes,
                        a.syntax != Syntax::Basic,
                        a.insensitive,
                    )?)
                }
            };
            if utf
                && a.word
                && !a.whole
                && (!a.insensitive || a.syntax == Syntax::Fixed)
                && (a.syntax == Syntax::Fixed
                    || !pattern
                        .windows(2)
                        .any(|b| matches!(b, br"\B" | br"\b" | br"\<" | br"\>")))
            {
                nullable_gap |= match &engine {
                    Engine::Literal(p) => p.is_empty(),
                    Engine::Perl(_) => false,
                    Engine::Posix(rx) => [b"ab", b"a!", b"!a", b"!!"]
                        .iter()
                        .all(|s| rx.find(*s, 1, 1).ok().flatten() == Some(1..1)),
                };
            }
            selectors.push(selector);
            engines.push(engine)
        }
        Ok(Self {
            engines,
            selectors,
            nullable_gap,
            whole: a.whole,
            word: a.word && !a.whole,
            utf,
        })
    }
    fn char_len(&self, line: &[u8], i: usize) -> usize {
        if self.utf {
            char_at(&line[i..]).map_or(1, char::len_utf8)
        } else {
            1
        }
    }
    fn word_at(&self, line: &[u8]) -> bool {
        if self.utf {
            char_at(line).is_some_and(|c| c == '_' || unsafe { iswalnum(c as u32) } != 0)
        } else {
            line.first()
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        }
    }
    fn left_word(&self, line: &[u8], i: usize) -> bool {
        if i == 0 {
            return false;
        }
        let mut j = i - 1;
        if self.utf {
            while j > 0 && i - j < 4 && line[j] & 0xc0 == 0x80 {
                j -= 1
            }
        }
        self.word_at(&line[j..i])
    }
    fn candidate(
        &self,
        e: &Engine,
        line: &[u8],
        from: usize,
        override_rx: Option<&Posix>,
    ) -> Result<Option<Range<usize>>, String> {
        let mut at = from;
        while at <= line.len() {
            let r = match e {
                Engine::Perl(p) => return p.find(line, at),
                Engine::Literal(p) => {
                    if p.is_empty() {
                        Some(at..at)
                    } else {
                        line[at..]
                            .windows(p.len())
                            .position(|w| w == p)
                            .map(|i| at + i..at + i + p.len())
                    }
                }
                Engine::Posix(p) => override_rx.unwrap_or(p).find(line, at, line.len())?,
            };
            let Some(mut r) = r else { return Ok(None) };
            if self.whole {
                return Ok((r.start == 0 && r.end == line.len()).then_some(r));
            }
            if !self.word {
                return Ok(Some(r));
            }
            if !self.left_word(line, r.start) {
                loop {
                    if !self.word_at(&line[r.end..]) {
                        return Ok(Some(r));
                    }
                    if r.end <= r.start {
                        break;
                    }
                    if let Engine::Posix(p) = e
                        && let Some(s) = override_rx.unwrap_or(p).find(line, r.start, r.end - 1)?
                        && s.start == r.start
                        && s.end < r.end
                    {
                        r = s;
                        continue;
                    }
                    break;
                }
            }
            at = r.start + self.char_len(line, r.start);
        }
        Ok(None)
    }
    pub fn selects(&self, line: &[u8]) -> Result<bool, String> {
        for (e, other) in self.engines.iter().zip(&self.selectors) {
            if let Some((rx, wrapped)) = other {
                if *wrapped {
                    if rx.find(line, 0, line.len())?.is_some()
                        && (!self.utf || self.whole || self.candidate(e, line, 0, None)?.is_some())
                    {
                        return Ok(true);
                    }
                } else if self.candidate(e, line, 0, Some(rx))?.is_some() {
                    return Ok(true);
                }
            } else if self.candidate(e, line, 0, None)?.is_some() {
                return Ok(true);
            }
        }
        Ok(self.nullable_gap
            && line.utf8_chunks().any(|chunk| {
                chunk
                    .valid()
                    .chars()
                    .any(|ch| !ch.is_ascii() && unsafe { iswalnum(ch as u32) } == 0)
            }))
    }
    pub fn first(&self, line: &[u8], from: usize) -> Result<Option<Range<usize>>, String> {
        let mut best: Option<Range<usize>> = None;
        for e in &self.engines {
            if let Some(r) = self.candidate(e, line, from, None)?
                && best
                    .as_ref()
                    .is_none_or(|b| r.start < b.start || (r.start == b.start && r.end > b.end))
            {
                best = Some(r)
            }
        }
        Ok(best)
    }
    pub fn spans(&self, line: &[u8]) -> Result<Vec<Range<usize>>, String> {
        let mut out = Vec::new();
        let mut at = 0;
        while at <= line.len() {
            let Some(r) = self.first(line, at)? else {
                break;
            };
            if r.is_empty() {
                at = r.start + self.char_len(line, r.start)
            } else {
                at = r.end;
                out.push(r)
            }
        }
        Ok(out)
    }
}
fn char_at(s: &[u8]) -> Option<char> {
    let b = *s.first()?;
    let len = match b {
        0..=127 => 1,
        194..=223 => 2,
        224..=239 => 3,
        240..=244 => 4,
        _ => return None,
    };
    std::str::from_utf8(s.get(..len)?).ok()?.chars().next()
}
