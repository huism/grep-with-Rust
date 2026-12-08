/// Compiled once per invocation. Borrow the pattern bytes without decoding them.
pub struct Matcher<'a> {
    patterns: Vec<&'a [u8]>,
    inverted: bool,
}

impl<'a> Matcher<'a> {
    pub fn compile(pattern: &'a [u8], fixed: bool, inverted: bool) -> Result<Self, String> {
        if !fixed && pattern.iter().any(|b| b".[*^$\\".contains(b)) {
            return Err("basic regular expressions are pending; use -F for literal text".into());
        }
        Ok(Self {
            patterns: pattern.split(|&b| b == b'\n').collect(),
            inverted,
        })
    }

    pub fn selects(&self, line: &[u8]) -> bool {
        let matched = self
            .patterns
            .iter()
            .any(|p| p.is_empty() || line.windows(p.len()).any(|w| w == *p));
        matched != self.inverted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selects_raw_bytes_and_applies_inversion_after_all_patterns() {
        let m = Matcher::compile(b"\xff\nok", true, true).unwrap();
        assert!(!m.selects(b"\xff"));
        assert!(!m.selects(b"looks ok"));
        assert!(m.selects(b"none"));
        assert!(Matcher::compile(b"x\n", true, false).unwrap().selects(b""));
    }
}
