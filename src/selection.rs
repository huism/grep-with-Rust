//! GNU's line-selection syntax accepts leading repetitions in ERE, although
//! its POSIX fragment extractor still uses the original expression.
pub struct Selection {
    pub pattern: Vec<u8>,
    pub orphan_close: bool,
}
pub fn prepare(p: &[u8], ere: bool) -> Result<Selection, String> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut branch = true;
    let mut anchor = false;
    let mut depth = 0usize;
    let mut orphan = false;
    while i < p.len() {
        let b = p[i];
        let prev_anchor = anchor;
        anchor = false;
        if b == b'[' {
            if p.get(i + 1) == Some(&b':')
                && p[i + 2..].iter().position(|b| *b == b']').is_some_and(|j| {
                    j > 1
                        && p[i + 2..i + 2 + j].ends_with(b":")
                        && !p[i + 2..i + 2 + j]
                            .iter()
                            .any(|b| matches!(b, b'[' | b'-' | b'\\'))
                })
            {
                return Err("character class syntax is [[:space:]], not [:space:]".into());
            }
            let start = i;
            i += 1;
            if p.get(i) == Some(&b'^') {
                i += 1
            }
            if p.get(i) == Some(&b']') {
                i += 1
            }
            while i < p.len() {
                if p[i] == b'[' && matches!(p.get(i + 1), Some(b':' | b'.' | b'=')) {
                    let tag = p[i + 1];
                    if let Some(j) = p[i + 2..].windows(2).position(|v| v == [tag, b']']) {
                        i += j + 4;
                        continue;
                    }
                }
                let c = p[i];
                i += 1;
                if c == b']' {
                    break;
                }
            }
            out.extend_from_slice(&p[start..i]);
            branch = false;
            continue;
        }
        if b == b'\\' {
            if !ere
                && p.get(i + 1) == Some(&b'{')
                && let Some(k) = p[i + 2..].windows(2).position(|s| s == br"\}")
                && p[i + 2..i + 2 + k].windows(2).any(|s| s == br"\,")
            {
                return Err(r"invalid content of \{\}".into());
            }
            let end = (i + 2).min(p.len());
            out.extend_from_slice(&p[i..end]);
            i = end;
            branch = false;
            continue;
        }
        if ere {
            let quant = match b {
                b'*' | b'+' | b'?' => Some((1, String::from(char::from(b)))),
                b'{' => p[i + 1..]
                    .iter()
                    .position(|v| *v == b'}')
                    .filter(|k| {
                        *k > 0
                            && p[i + 1..i + 1 + k]
                                .iter()
                                .all(|b| b.is_ascii_digit() || *b == b',')
                    })
                    .map(|k| (k + 2, "{...}".into())),
                _ => None,
            };
            if let Some((len, name)) = quant {
                if branch {
                    crate::diagnostic(format!("warning: {name} at start of expression").as_bytes());
                }
                if prev_anchor && matches!(b, b'*' | b'?') {
                    out.pop();
                    i += len;
                    continue;
                }
                if branch {
                    i += len;
                    continue;
                }
            }
            match b {
                b'(' => {
                    depth += 1;
                    branch = true
                }
                b'|' => branch = true,
                b')' => {
                    if depth == 0 {
                        orphan = true
                    } else {
                        depth -= 1
                    }
                    branch = false
                }
                b'^' | b'$' => {
                    anchor = true;
                }
                _ => branch = false,
            }
        }
        out.push(b);
        i += 1;
    }
    Ok(Selection {
        pattern: out,
        orphan_close: orphan,
    })
}
