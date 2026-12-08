use crate::{
    args::{Args, ListKind},
    flavor::GrepFlavor,
    matcher::Matcher,
    output::{OutputFormat, OutputMode},
    searcher::ScanMode,
};
use std::os::unix::ffi::OsStrExt;

/// Resolve option precedence and platform differences once, before opening inputs.
pub struct SearchPlan<'a> {
    pub matcher: Matcher<'a>,
    pub scan: ScanMode,
    pub output: OutputFormat,
    pub skip_inputs: bool,
}

impl<'a> SearchPlan<'a> {
    pub fn compile(args: &'a Args, flavor: GrepFlavor) -> Result<Self, String> {
        let matcher = Matcher::compile(
            args.pattern.as_bytes(),
            args.fixed_strings,
            args.invert_match,
        )?;
        let mode = if args.quiet {
            OutputMode::Quiet
        } else {
            match args.list {
                Some(kind) => OutputMode::Files {
                    kind,
                    include_count: flavor == GrepFlavor::Bsd && args.count,
                },
                None if args.count => OutputMode::Count,
                None => OutputMode::Lines {
                    numbered: args.line_number,
                },
            }
        };
        let scan = if args.quiet {
            ScanMode::FirstSelected
        } else {
            match (args.list, flavor) {
                (Some(ListKind::WithMatches), _)
                | (Some(ListKind::WithoutMatches), GrepFlavor::Gnu) => ScanMode::FirstSelected,
                _ => ScanMode::All,
            }
        };
        Ok(Self {
            matcher,
            scan,
            output: OutputFormat {
                mode,
                prefix: args.show_filename.unwrap_or(args.files.len() > 1),
            },
            skip_inputs: flavor == GrepFlavor::Gnu
                && args.invert_match
                && args.pattern.is_empty()
                && args.list != Some(ListKind::WithoutMatches),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn count_and_list_without_matches_resolve_per_flavor() {
        let args = Args::parse(["-Lc", "hit", "a", "b"].map(Into::into)).unwrap();
        for (flavor, scan, expected) in [
            (GrepFlavor::Gnu, ScanMode::FirstSelected, &b"b\n"[..]),
            (GrepFlavor::Bsd, ScanMode::All, &b"b:0\nb\n"[..]),
        ] {
            let plan = SearchPlan::compile(&args, flavor).unwrap();
            assert_eq!(plan.scan, scan);
            let mut out = Vec::new();
            plan.output.finish_input(&mut out, b"b", 0).unwrap();
            assert_eq!(out, expected);
        }
    }
}
