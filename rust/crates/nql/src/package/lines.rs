//! The whole lines of a file that grows, or of a pipe, as they come: what a
//! log in lines is followed with. Offsets count the bytes of the lines, after
//! unpacking.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use super::{PackageError, Result};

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
            closed: false,
        }
    }

    pub fn unpacked(mut self, unpack: Box<dyn Unpack>) -> Lines {
        self.unpack = Some(unpack);
        self
    }

    /// Goes on at `offset`, where a line started. Only of a file that is not
    /// packed, before any line is taken.
    pub fn start_at(&mut self, offset: u64) -> Result<()> {
        let From::File { file, read, .. } = &mut self.from else {
            return Err(PackageError(format!(
                "{}: cannot be read again from a position",
                self.name
            )));
        };
        let fail = |e: io::Error| PackageError(format!("{}: {e}", self.name));
        let length = file.metadata().map_err(fail)?.len();
        let mut before = *b"\n";
        if offset > 0 && offset <= length {
            file.seek(SeekFrom::Start(offset - 1)).map_err(fail)?;
            file.read_exact(&mut before).map_err(fail)?;
        }
        if offset > length || before != *b"\n" {
            return Err(PackageError(format!(
                "{}: no line starts at byte {offset} any more: the file was truncated or replaced",
                self.name
            )));
        }
        file.seek(SeekFrom::Start(offset)).map_err(fail)?;
        (*read, self.offset) = (offset, offset);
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

    /// The next whole line, without its new line, and its offset; None where
    /// none is there now.
    pub fn take(&mut self) -> Result<Option<(u64, &[u8])>> {
        while !self.has_line() {
            self.searched = self.buffer.len();
            if !self.fill(Duration::ZERO)? {
                break;
            }
        }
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
            From::File { path, file, read } => {
                let mut chunk = vec![0; CHUNK];
                let n = file.read(&mut chunk).map_err(fail)?;
                chunk.truncate(n);
                *read += n as u64;
                if n == 0 {
                    check_same(name, path, file, *read)?;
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
