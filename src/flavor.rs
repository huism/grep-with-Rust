#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrepFlavor {
    Gnu,
    Bsd,
}

#[allow(dead_code)]
impl GrepFlavor {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Bsd
        } else {
            Self::Gnu
        }
    }

    pub const fn is_gnu() -> bool {
        matches!(Self::current(), Self::Gnu)
    }

    pub const fn is_bsd() -> bool {
        matches!(Self::current(), Self::Bsd)
    }
}
