#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrepFlavor {
    Gnu,
    Bsd,
}

impl GrepFlavor {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Bsd
        } else {
            Self::Gnu
        }
    }
}
