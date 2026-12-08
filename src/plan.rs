use crate::{
    args::{Args, ListKind},
    flavor::GrepFlavor,
    matcher::Matcher,
};
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Lines,
    Count,
    Files(ListKind),
    Quiet,
}
pub struct SearchPlan<'a> {
    pub args: &'a Args,
    pub matcher: Matcher,
    pub mode: OutputMode,
    pub prior_count: bool,
    pub utf: bool,
    pub early_list: bool,
}
impl<'a> SearchPlan<'a> {
    pub fn compile(a: &'a Args, flavor: GrepFlavor) -> Result<Self, String> {
        let mode = if a.quiet {
            OutputMode::Quiet
        } else if let Some(kind) = a.list {
            OutputMode::Files(kind)
        } else if a.count {
            OutputMode::Count
        } else {
            OutputMode::Lines
        };
        Ok(Self {
            args: a,
            matcher: Matcher::compile(a)?,
            mode,
            prior_count: a.count && a.list.is_some() && !a.quiet && flavor == GrepFlavor::Bsd,
            utf: crate::matcher::utf8(),
            early_list: flavor == GrepFlavor::Gnu || a.list == Some(ListKind::WithMatches),
        })
    }
    pub fn skip_inputs(&self) -> bool {
        let a = self.args;
        self.mode != OutputMode::Files(ListKind::WithoutMatches)
            && ((!a.invert_match && a.patterns.is_empty())
                || (a.invert_match
                    && !a.word
                    && !a.whole
                    && !a.patterns.is_empty()
                    && a.patterns.iter().all(Vec::is_empty)))
    }
}
