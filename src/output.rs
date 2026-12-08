use crate::{
    args::ListKind,
    color::Theme,
    plan::{OutputMode, SearchPlan},
};
use std::io::{self, Write};
pub struct Output<'a, 'b> {
    pub w: &'a mut dyn Write,
    pub plan: &'a SearchPlan<'b>,
    pub theme: Option<&'a Theme>,
    pub name: &'a [u8],
    pub show: bool,
    pub width: usize,
    pub encoding_error: bool,
}
impl Output<'_, '_> {
    fn color(&mut self, choose: impl FnOnce(&Theme) -> &str, b: &[u8]) -> io::Result<()> {
        if let Some(t) = self.theme {
            t.paint(self.w, choose(t), b)
        } else {
            self.w.write_all(b)
        }
    }
    fn prefix_name(&mut self, sep: u8) -> io::Result<()> {
        if self.show {
            self.color(|t| &t.fn_, self.name)?;
            if self.plan.args.null_name {
                self.w.write_all(&[0])?
            } else {
                self.color(|t| &t.se, &[sep])?
            }
        }
        Ok(())
    }
    fn end(&mut self, c: u8) -> io::Result<()> {
        self.w.write_all(&[c])?;
        if self.plan.args.line_buffered {
            self.w.flush()?
        }
        Ok(())
    }
    fn prefix(&mut self, n: u64, off: u64, sep: u8, has_text: bool) -> io::Result<()> {
        self.prefix_name(sep)?;
        let a = self.plan.args;
        for (use_it, value, is_line) in [(a.line_number, n, true), (a.offset, off, false)] {
            if use_it {
                let s = format!("{value:>w$}", w = self.width);
                self.color(|t| if is_line { &t.ln } else { &t.bn }, s.as_bytes())?;
                self.color(|t| &t.se, &[sep])?;
            }
        }
        if has_text && a.tab && (self.show || a.line_number || a.offset) {
            self.w.write_all(b"\t")?
        }
        Ok(())
    }
    pub fn record(&mut self, n: u64, off: u64, line: &[u8], selected: bool) -> io::Result<()> {
        let a = self.plan.args;
        let sep = if selected { b':' } else { b'-' };
        let end = if a.null_data { 0 } else { b'\n' };
        let spans = if a.only || self.theme.is_some() {
            self.plan
                .matcher
                .spans(line)
                .map_err(crate::regex_engine::match_error)?
        } else {
            Vec::new()
        };
        if a.only {
            for r in spans {
                if self.plan.utf
                    && a.binary != crate::args::Binary::Text
                    && std::str::from_utf8(&line[r.clone()]).is_err()
                {
                    self.encoding_error = true;
                    break;
                }
                self.prefix(n, off + r.start as u64, sep, true)?;
                self.color(|t| if selected { &t.ms } else { &t.mc }, &line[r])?;
                self.end(end)?;
            }
        } else {
            if self.plan.utf
                && a.binary != crate::args::Binary::Text
                && std::str::from_utf8(line).is_err()
            {
                self.encoding_error = true;
                return Ok(());
            }
            self.prefix(n, off, sep, !line.is_empty())?;
            if let Some(t) = self.theme {
                let base = if selected ^ (a.invert_match && t.reverse) {
                    &t.sl
                } else {
                    &t.cx
                };
                let mark = if selected { &t.ms } else { &t.mc };
                let mut pos = 0;
                for r in spans {
                    if !base.is_empty() {
                        t.code(self.w, base)?;
                    }
                    self.w.write_all(&line[pos..r.start])?;
                    t.paint(self.w, mark, &line[r.clone()])?;
                    pos = r.end;
                }
                t.paint(self.w, base, &line[pos..])?;
            } else {
                self.w.write_all(line)?
            }
            self.end(end)?;
        }
        Ok(())
    }
    pub fn separator(&mut self) -> io::Result<()> {
        if let Some(s) = &self.plan.args.separator {
            self.color(|t| &t.se, s)?;
            self.end(b'\n')?
        }
        Ok(())
    }
    pub fn finish(&mut self, count: u64) -> io::Result<()> {
        if self.plan.mode == OutputMode::Count || self.plan.prior_count {
            self.prefix_name(b':')?;
            write!(self.w, "{count}")?;
            self.end(b'\n')?
        }
        if let OutputMode::Files(k) = self.plan.mode
            && ((count > 0) == (k == ListKind::WithMatches))
        {
            self.color(|t| &t.fn_, self.name)?;
            self.end(if self.plan.args.null_name { 0 } else { b'\n' })?
        }
        Ok(())
    }
}
