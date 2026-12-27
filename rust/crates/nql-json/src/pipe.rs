//! A named pipe, opened when it is first read.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::PathBuf;

/// Whether `path` is neither a file nor a directory, as a named pipe.
pub(crate) fn is(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|found| !found.is_file() && !found.is_dir())
}

pub(crate) struct Pipe {
    path: PathBuf,
    file: Option<File>,
}

impl Pipe {
    pub fn new(path: &str) -> Pipe {
        Pipe {
            path: PathBuf::from(path),
            file: None,
        }
    }
}

impl Read for Pipe {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.file.is_none() {
            self.file = Some(File::open(&self.path)?);
        }
        self.file.as_mut().expect("opened").read(out)
    }
}
