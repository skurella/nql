//! A file that appears whole or not at all.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A temporary file next to a target, renamed to it on `commit` and removed
/// when dropped before that. What is written goes to the `File` that `create`
/// gives, which the caller closes or flushes before committing.
#[derive(Debug)]
pub struct AtomicFile {
    target: PathBuf,
    temporary: Option<PathBuf>,
}

impl AtomicFile {
    pub fn create(target: &Path) -> io::Result<(AtomicFile, File)> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut name = target.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{}-{number}.tmp", std::process::id()));
        let temporary = target.with_file_name(name);
        let file = File::create_new(&temporary)?;
        let atomic = AtomicFile {
            target: target.to_path_buf(),
            temporary: Some(temporary),
        };
        Ok((atomic, file))
    }

    pub fn commit(mut self) -> io::Result<()> {
        if let Some(temporary) = &self.temporary {
            std::fs::rename(temporary, &self.target)?;
            self.temporary = None;
        }
        Ok(())
    }
}

impl Drop for AtomicFile {
    fn drop(&mut self) {
        if let Some(temporary) = &self.temporary {
            let _ = std::fs::remove_file(temporary);
        }
    }
}
