use std::io::{self, BufRead, Write};

pub fn search(mut input: impl BufRead, mut output: impl Write, pattern: &[u8]) -> io::Result<bool> {
    let patterns: Vec<&[u8]> = pattern.split(|&byte| byte == b'\n').collect();
    let mut found = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        let selected = patterns
            .iter()
            .any(|p| p.is_empty() || text.windows(p.len()).any(|window| window == *p));
        if selected {
            output.write_all(text)?;
            output.write_all(b"\n")?;
            found = true;
        }
    }
    Ok(found)
}
