use crate::args::{Args, Directory};
use std::{
    collections::VecDeque,
    ffi::{CString, OsStr},
    fs, io,
    os::unix::ffi::OsStrExt,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
fn glob(pattern: &[u8], name: &OsStr) -> bool {
    let (Ok(p), Ok(n)) = (CString::new(pattern), CString::new(name.as_bytes())) else {
        return false;
    };
    unsafe { libc::fnmatch(p.as_ptr(), n.as_ptr(), 0) == 0 }
}
fn matches(p: &[u8], path: &Path, explicit: bool) -> bool {
    let b = path.as_os_str().as_bytes();
    if glob(p, path.as_os_str()) {
        return true;
    }
    if explicit {
        b.iter()
            .enumerate()
            .any(|(i, c)| *c == b'/' && glob(p, OsStr::from_bytes(&b[i + 1..])))
    } else {
        path.file_name().is_some_and(|n| glob(p, n))
    }
}
pub enum Entry {
    Stdin(bool),
    File(PathBuf, bool),
    Error(PathBuf, io::Error),
    Cycle(PathBuf),
}
type Visit = (PathBuf, bool, Vec<(u64, u64)>);
pub struct Walk<'a> {
    args: &'a Args,
    pending: VecDeque<Visit>,
    implicit: bool,
    many: bool,
}
impl<'a> Walk<'a> {
    pub fn new(a: &'a Args) -> Self {
        let implicit = a.files.is_empty() && a.directory == Directory::Recurse;
        let mut pending: VecDeque<_> = a
            .files
            .iter()
            .map(|p| (p.clone(), true, Vec::new()))
            .collect();
        if pending.is_empty() {
            pending.push_back((if implicit { "." } else { "-" }.into(), true, Vec::new()))
        }
        Self {
            args: a,
            pending,
            implicit,
            many: a.files.len() > 1,
        }
    }
    fn allow_file(&self, path: &Path, explicit: bool) -> bool {
        self.args
            .rules
            .iter()
            .rev()
            .find(|(_, g)| matches(g, path, explicit))
            .map_or_else(|| !self.args.rules.first().is_some_and(|r| r.0), |r| r.0)
    }
}
impl Iterator for Walk<'_> {
    type Item = Entry;
    fn next(&mut self) -> Option<Entry> {
        while let Some((path, explicit, mut ancestors)) = self.pending.pop_front() {
            let show = self.many || !explicit;
            if explicit && path.as_os_str().as_bytes() == b"-" {
                return Some(Entry::Stdin(show));
            }
            let md = match if explicit || self.args.follow {
                fs::metadata(&path)
            } else {
                fs::symlink_metadata(&path)
            } {
                Ok(m) => m,
                Err(e) => {
                    if self.allow_file(&path, explicit) {
                        return Some(Entry::Error(path, e));
                    }
                    continue;
                }
            };
            if md.file_type().is_symlink() {
                continue;
            }
            if md.is_dir() {
                if self.args.directory == Directory::Skip
                    || !(self.implicit && explicit)
                        && self
                            .args
                            .exclude_dirs
                            .iter()
                            .any(|g| matches(g, &path, explicit))
                {
                    continue;
                }
                if self.args.directory == Directory::Recurse {
                    let id = (md.dev(), md.ino());
                    if ancestors.contains(&id) {
                        return Some(Entry::Cycle(path));
                    }
                    ancestors.push(id);
                    let dir = match fs::read_dir(&path) {
                        Ok(d) => d,
                        Err(e) => return Some(Entry::Error(path, e)),
                    };
                    let mut children = Vec::new();
                    for e in dir {
                        match e {
                            Ok(e) => children.push(if self.implicit && explicit {
                                PathBuf::from(e.file_name())
                            } else {
                                e.path()
                            }),
                            Err(e) => return Some(Entry::Error(path, e)),
                        }
                    }
                    for child in children.into_iter().rev() {
                        self.pending.push_front((child, false, ancestors.clone()));
                    }
                    continue;
                }
            } else if !md.is_file() && self.args.skip_devices.unwrap_or(!explicit) {
                continue;
            }
            if self.allow_file(&path, explicit) {
                return Some(Entry::File(path, show));
            }
        }
        None
    }
}
