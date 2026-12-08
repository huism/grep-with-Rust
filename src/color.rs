use crate::args::Args;
use std::io::{self, IsTerminal, Write};
pub struct Theme {
    pub ms: String,
    pub mc: String,
    pub sl: String,
    pub cx: String,
    pub fn_: String,
    pub ln: String,
    pub bn: String,
    pub se: String,
    pub reverse: bool,
    erase: bool,
}
impl Theme {
    pub fn from_env(a: &Args) -> Option<Self> {
        if !a.color.unwrap_or_else(|| {
            a.auto_color
                && io::stdout().is_terminal()
                && std::env::var_os("TERM").is_some_and(|v| v != "dumb")
        }) {
            return None;
        }
        let mut t = Self {
            ms: "01;31".into(),
            mc: "01;31".into(),
            sl: String::new(),
            cx: String::new(),
            fn_: "35".into(),
            ln: "32".into(),
            bn: "32".into(),
            se: "36".into(),
            reverse: false,
            erase: true,
        };
        let legacy = std::env::var("GREP_COLOR").ok().filter(|v| !v.is_empty());
        let mut overridden = false;
        if let Some(s) = &legacy {
            t.ms = s.clone();
            t.mc = s.clone()
        }
        for kv in std::env::var("GREP_COLORS").unwrap_or_default().split(':') {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            if !v.bytes().all(|c| c.is_ascii_digit() || c == b';') {
                continue;
            }
            match k {
                "mt" => {
                    t.ms = v.into();
                    t.mc = v.into();
                    overridden = true
                }
                "ms" => {
                    t.ms = v.into();
                    overridden = true
                }
                "mc" => t.mc = v.into(),
                "sl" => t.sl = v.into(),
                "cx" => t.cx = v.into(),
                "fn" => t.fn_ = v.into(),
                "ln" => t.ln = v.into(),
                "bn" => t.bn = v.into(),
                "se" => t.se = v.into(),
                "rv" => t.reverse = true,
                "ne" => t.erase = false,
                _ => {}
            }
        }
        if let Some(s) = legacy
            && !overridden
        {
            crate::diagnostic(
                format!("warning: GREP_COLOR='{s}' is deprecated; use GREP_COLORS='mt={s}'")
                    .as_bytes(),
            )
        }
        Some(t)
    }
    pub fn code(&self, w: &mut dyn Write, code: &str) -> io::Result<()> {
        write!(w, "\x1b[{code}m")?;
        if self.erase {
            w.write_all(b"\x1b[K")?
        }
        Ok(())
    }
    pub fn paint(&self, w: &mut dyn Write, color: &str, b: &[u8]) -> io::Result<()> {
        if color.is_empty() || b.is_empty() {
            return w.write_all(b);
        }
        self.code(w, color)?;
        w.write_all(b)?;
        self.code(w, "")
    }
}
