use crate::matcher::Matcher;
use std::io::{self, BufRead};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScanMode {
    All,
    FirstSelected,
}

pub struct SearchResult {
    pub selected_count: u64,
    pub read_error: Option<io::Error>,
}

/// Read one input. A read error preserves the partial result. A callback
/// error (e.g. stdout is full) stops the scan and propagates to the caller.
pub fn scan(
    mut input: impl BufRead,
    matcher: &Matcher<'_>,
    mode: ScanMode,
    mut on_selected: impl FnMut(u64, &[u8]) -> io::Result<()>,
) -> io::Result<SearchResult> {
    let mut line = Vec::new();
    let mut number = 0;
    let mut selected_count = 0;
    let read_error = loop {
        line.clear();
        match input.read_until(b'\n', &mut line) {
            Ok(0) => break None,
            Ok(_) => {}
            Err(err) => break Some(err),
        }
        number += 1;
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        if matcher.selects(text) {
            selected_count += 1;
            on_selected(number, text)?;
            if mode == ScanMode::FirstSelected {
                break None;
            }
        }
    };
    Ok(SearchResult {
        selected_count,
        read_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor, Read};
    struct FailedRead;
    impl Read for FailedRead {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("input failed"))
        }
    }

    #[test]
    fn a_late_read_error_preserves_the_count_of_complete_lines() {
        let input = Cursor::new(b"hit\nmiss\nhit\n").chain(FailedRead);
        let matcher = Matcher::compile(b"hit", true, false).unwrap();
        let mut numbers = Vec::new();
        let result = scan(BufReader::new(input), &matcher, ScanMode::All, |n, _| {
            numbers.push(n);
            Ok(())
        })
        .unwrap();
        assert_eq!(numbers, [1, 3]);
        assert_eq!(result.selected_count, 2);
        assert_eq!(result.read_error.unwrap().kind(), io::ErrorKind::Other);
    }

    #[test]
    fn callback_failure_is_not_an_input_error() {
        let matcher = Matcher::compile(b"", true, false).unwrap();
        let result = scan(&b"x\n"[..], &matcher, ScanMode::All, |_, _| {
            Err(io::ErrorKind::BrokenPipe.into())
        });
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::BrokenPipe);
    }
}
