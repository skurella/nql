//! The whole lines of a file that grows, or of a pipe, as they come: what a
//! log in lines is followed with. Offsets count the bytes of the lines, after
//! unpacking.
//!
//! A file may only be appended to. One that is shorter than what was read,
//! another file at the path, and other bytes where the last ones were read, are
//! errors. A truncated file that grows again with the same [`CHECKED`] bytes
//! before the place read to is not noticed.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::{PackageError, Result};
use crate::types::value::{Object, Value};

/// How many of the bytes before a place are looked at again.
const CHECKED: usize = 64;

/// How often a file is looked at.
const POLL: Duration = Duration::from_millis(20);
const CHUNK: usize = 1 << 16;

/// Turns the bytes of a file into the bytes of its lines, as they come.
pub trait Unpack: Send {
    fn unpack(&mut self, packed: &[u8], out: &mut Vec<u8>) -> io::Result<()>;
}

enum From {
    File {
        path: PathBuf,
        file: File,
        /// The bytes of the file read.
        read: u64,
        /// The last of them, up to [`CHECKED`].
        last: Vec<u8>,
    },
    Stream(Receiver<io::Result<Vec<u8>>>),
}

/// Lines as they are appended. A last line without its new line waits, except
/// at the end of a pipe.
pub struct Lines {
    name: String,
    from: From,
    unpack: Option<Box<dyn Unpack>>,
    buffer: Vec<u8>,
    /// Where the next line starts in `buffer`.
    start: usize,
    /// How far `buffer` was searched for the end of that line.
    searched: usize,
    /// The offset of that line.
    offset: u64,
    /// The bytes before it, up to [`CHECKED`].
    before: Vec<u8>,
    /// The pipe is closed.
    closed: bool,
}

impl Lines {
    /// The file at `path`, named `name` in errors.
    pub fn file(name: &str, path: PathBuf) -> Result<Lines> {
        let file = File::open(&path).map_err(|e| PackageError(format!("{name}: {e}")))?;
        let from = From::File {
            path,
            file,
            read: 0,
            last: Vec::new(),
        };
        Ok(Lines::new(name, from))
    }

    /// What `open` gives, read on a thread of its own, so that waiting for it
    /// can end.
    pub fn stream(
        name: &str,
        open: impl FnOnce() -> io::Result<Box<dyn Read + Send>> + Send + 'static,
    ) -> Lines {
        let (send, receive) = sync_channel(4);
        thread::spawn(move || {
            let mut input = match open() {
                Ok(input) => input,
                Err(error) => return drop(send.send(Err(error))),
            };
            let mut chunk = vec![0; CHUNK];
            loop {
                let got = match input.read(&mut chunk) {
                    Ok(0) => return,
                    Ok(n) => Ok(chunk[..n].to_vec()),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => Err(e),
                };
                let failed = got.is_err();
                if send.send(got).is_err() || failed {
                    return;
                }
            }
        });
        Lines::new(name, From::Stream(receive))
    }

    fn new(name: &str, from: From) -> Lines {
        Lines {
            name: name.to_string(),
            from,
            unpack: None,
            buffer: Vec::new(),
            start: 0,
            searched: 0,
            offset: 0,
            before: Vec::new(),
            closed: false,
        }
    }

    pub fn unpacked(mut self, unpack: Box<dyn Unpack>) -> Lines {
        self.unpack = Some(unpack);
        self
    }

    /// The place after the last line taken, to [`resume`](Lines::resume) at:
    /// `{byte, tail, file}`, a hash of the bytes before it and which file it is.
    pub fn mark(&self) -> Value {
        let file = match &self.from {
            From::File { file, .. } => identity(file),
            From::Stream(_) => 0,
        };
        let entries = [
            ("byte", self.offset as i64),
            ("tail", hash(&self.before)),
            ("file", file),
        ];
        let entries = entries.map(|(name, n)| (name, Value::Int(n)));
        Value::Object(Arc::new(Object::from_pairs(entries)))
    }

    /// Goes on at a [`mark`](Lines::mark) of the same file. Only of a file that
    /// is not packed, before any line is taken.
    pub fn resume(&mut self, mark: &Value) -> Result<()> {
        let name = &self.name;
        let From::File {
            file, read, last, ..
        } = &mut self.from
        else {
            return Err(PackageError(format!(
                "{name}: cannot be read again from a position"
            )));
        };
        let number = |key: &str| match mark {
            Value::Object(object) => match object.get(key) {
                Some(&Value::Int(n)) => Some(n),
                _ => None,
            },
            _ => None,
        };
        let (Some(offset), Some(tail), Some(id)) = (number("byte"), number("tail"), number("file"))
        else {
            return Err(PackageError(format!("{name}: not a position of a file")));
        };
        let offset = offset as u64;
        let fail = |e: io::Error| PackageError(format!("{name}: {e}"));
        let length = file.metadata().map_err(fail)?.len();
        let mut before = vec![0; offset.min(CHECKED as u64) as usize];
        if offset <= length {
            file.seek(SeekFrom::Start(offset - before.len() as u64))
                .map_err(fail)?;
            file.read_exact(&mut before).map_err(fail)?;
        }
        if offset > length || identity(file) != id || hash(&before) != tail {
            return Err(PackageError(format!(
                "{name}: byte {offset} is not where it was: the file was truncated or replaced"
            )));
        }
        file.seek(SeekFrom::Start(offset)).map_err(fail)?;
        (*read, *last) = (offset, before.clone());
        (self.offset, self.before) = (offset, before);
        Ok(())
    }

    /// The offset after the last line taken.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// No line will ever come again: a closed pipe, all taken.
    pub fn ended(&self) -> bool {
        self.closed && self.start == self.buffer.len()
    }

    /// Whether a line is at hand without reading.
    pub fn has_line(&self) -> bool {
        self.buffer[self.searched.max(self.start)..].contains(&b'\n')
    }

    /// Reads until a whole line is at hand, or nothing more is there now;
    /// whether one is.
    pub fn ready(&mut self) -> Result<bool> {
        while !self.has_line() {
            self.searched = self.buffer.len();
            if !self.fill(Duration::ZERO)? {
                break;
            }
        }
        Ok(self.has_line())
    }

    /// The next whole line, without its new line, and its offset; None where
    /// none is there now.
    pub fn take(&mut self) -> Result<Option<(u64, &[u8])>> {
        self.ready()?;
        let from = self.searched.max(self.start);
        let (length, used) = match self.buffer[from..].iter().position(|b| *b == b'\n') {
            Some(end) => (from + end - self.start, from + end + 1 - self.start),
            None if self.closed && self.start < self.buffer.len() => {
                let rest = self.buffer.len() - self.start;
                (rest, rest)
            }
            None => return Ok(None),
        };
        let (start, offset) = (self.start, self.offset);
        self.start += used;
        self.searched = self.start;
        self.offset += used as u64;
        keep_last(&mut self.before, &self.buffer[start..start + used]);
        Ok(Some((offset, &self.buffer[start..start + length])))
    }

    /// Waits up to `wait` for more; whether any came.
    pub fn wait(&mut self, wait: Duration) -> Result<bool> {
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if self.fill(left.min(POLL))? {
                return Ok(true);
            }
            if left.is_zero() || self.closed {
                return Ok(false);
            }
        }
    }

    /// Reads one chunk, waiting up to `wait` for it; whether there was one.
    fn fill(&mut self, wait: Duration) -> Result<bool> {
        if self.closed {
            return Ok(false);
        }
        let name = &self.name;
        let fail = |e: io::Error| PackageError(format!("{name}: {e}"));
        let chunk = match &mut self.from {
            From::File {
                path,
                file,
                read,
                last,
            } => {
                let mut chunk = vec![0; CHUNK];
                let n = file.read(&mut chunk).map_err(fail)?;
                chunk.truncate(n);
                if n == 0 {
                    check_same(name, path, file, *read)?;
                }
                // Looked at after the read, so that what it gave follows these.
                let mut again = vec![0; last.len()];
                file.seek(SeekFrom::Start(*read - last.len() as u64))
                    .map_err(fail)?;
                let same = file.read_exact(&mut again).is_ok() && again == *last;
                if !same {
                    return Err(PackageError(format!(
                        "{name}: the file was truncated and written again"
                    )));
                }
                *read += n as u64;
                file.seek(SeekFrom::Start(*read)).map_err(fail)?;
                keep_last(last, &chunk);
                if n == 0 {
                    thread::sleep(wait);
                    return Ok(false);
                }
                chunk
            }
            From::Stream(receiver) => {
                let got = if wait.is_zero() {
                    receiver.try_recv().map_err(|e| match e {
                        TryRecvError::Empty => RecvTimeoutError::Timeout,
                        TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                    })
                } else {
                    receiver.recv_timeout(wait)
                };
                match got {
                    Ok(chunk) => chunk.map_err(fail)?,
                    Err(RecvTimeoutError::Timeout) => return Ok(false),
                    Err(RecvTimeoutError::Disconnected) => {
                        self.closed = true;
                        return Ok(false);
                    }
                }
            }
        };

        // What is taken is dropped, and the chunk added.
        self.buffer.drain(..self.start);
        self.searched = self.searched.saturating_sub(self.start);
        self.start = 0;
        match &mut self.unpack {
            Some(unpack) => unpack.unpack(&chunk, &mut self.buffer).map_err(fail)?,
            None => self.buffer.extend_from_slice(&chunk),
        }
        Ok(true)
    }
}

/// `bytes` added to `last`, of which the last [`CHECKED`] are kept.
fn keep_last(last: &mut Vec<u8>, bytes: &[u8]) {
    let bytes = &bytes[bytes.len().saturating_sub(CHECKED)..];
    let over = (last.len() + bytes.len()).saturating_sub(CHECKED);
    last.drain(..over);
    last.extend_from_slice(bytes);
}

/// FNV-1a.
fn hash(bytes: &[u8]) -> i64 {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    });
    hash as i64
}

/// Which file it is, however it is named; 0 where the system does not say.
fn identity(file: &File) -> i64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        file.metadata().map_or(0, |m| m.ino() as i64)
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        0
    }
}

/// An error where the file at `path` is not the one being read, or is shorter
/// than what was read of it: rotated, replaced or truncated.
fn check_same(name: &str, path: &PathBuf, file: &File, read: u64) -> Result<()> {
    let Ok(at_path) = std::fs::metadata(path) else {
        return Err(PackageError(format!("{name}: the file is gone")));
    };
    let open = file
        .metadata()
        .map_err(|e| PackageError(format!("{name}: {e}")))?;
    if open.len() < read {
        return Err(PackageError(format!(
            "{name}: the file was truncated: {} bytes where {read} were read",
            open.len()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (at_path.dev(), at_path.ino()) != (open.dev(), open.ino()) {
            return Err(PackageError(format!("{name}: the file was replaced")));
        }
    }
    let _ = at_path;
    Ok(())
}
