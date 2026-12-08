use crate::args::ListKind;
use std::io::{self, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputMode {
    Quiet,
    Lines { numbered: bool },
    Count,
    Files { kind: ListKind, include_count: bool },
}

pub struct OutputFormat {
    pub mode: OutputMode,
    pub prefix: bool,
}

impl OutputFormat {
    pub fn selected_line(
        &self,
        out: &mut impl Write,
        name: &[u8],
        number: u64,
        line: &[u8],
    ) -> io::Result<()> {
        if let OutputMode::Lines { numbered } = self.mode {
            self.write_prefix(out, name)?;
            if numbered {
                write!(out, "{number}:")?;
            }
            out.write_all(line)?;
            out.write_all(b"\n")?;
        }
        Ok(())
    }

    pub fn finish_input(&self, out: &mut impl Write, name: &[u8], count: u64) -> io::Result<()> {
        if matches!(
            self.mode,
            OutputMode::Count
                | OutputMode::Files {
                    include_count: true,
                    ..
                }
        ) {
            self.write_prefix(out, name)?;
            writeln!(out, "{count}")?;
        }
        let list_name = match self.mode {
            OutputMode::Files {
                kind: ListKind::WithMatches,
                ..
            } => count > 0,
            OutputMode::Files {
                kind: ListKind::WithoutMatches,
                ..
            } => count == 0,
            _ => false,
        };
        if list_name {
            out.write_all(name)?;
            out.write_all(b"\n")?;
        }
        Ok(())
    }

    fn write_prefix(&self, out: &mut impl Write, name: &[u8]) -> io::Result<()> {
        if self.prefix {
            out.write_all(name)?;
            out.write_all(b":")?;
        }
        Ok(())
    }
}
