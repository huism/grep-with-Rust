use std::{
    ffi::OsStr,
    fs::{File, Metadata},
    io::{self, BufReader},
    os::{
        fd::AsFd,
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::Path,
};

// Initial regular-file read observed on Debian GNU grep 3.11. A pipe can
// supply less. Each operand owns and discards its own read-ahead.
const READ_BUFFER_SIZE: usize = 96 * 1024;

pub enum Input<'a> {
    Stdin(&'a OsStr),
    File(&'a Path),
}

impl<'a> Input<'a> {
    pub fn new(path: &'a Path, label: Option<&'a OsStr>) -> Self {
        if path.as_os_str().as_bytes() == b"-" {
            Self::Stdin(label.unwrap_or(OsStr::new("(standard input)")))
        } else {
            Self::File(path)
        }
    }
    pub fn name(&self) -> &'a OsStr {
        match self {
            Self::Stdin(label) => label,
            Self::File(path) => path.as_os_str(),
        }
    }
    pub fn open(&self, destination: Option<&Metadata>) -> io::Result<BufReader<File>> {
        let file = match self {
            Self::Stdin(_) => File::from(io::stdin().as_fd().try_clone_to_owned()?),
            Self::File(path) => File::open(path)?,
        };
        if let Some(output) = destination {
            let input = file.metadata()?;
            if input.is_file() && input.dev() == output.dev() && input.ino() == output.ino() {
                return Err(io::Error::other("input file is also the output"));
            }
        }
        Ok(BufReader::with_capacity(READ_BUFFER_SIZE, file))
    }
}

pub fn regular_file_metadata(output: &impl AsFd) -> io::Result<Option<Metadata>> {
    let meta = File::from(output.as_fd().try_clone_to_owned()?).metadata()?;
    Ok(meta.is_file().then_some(meta))
}
