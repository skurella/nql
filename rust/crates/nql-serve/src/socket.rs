//! A client's socket, which does not wait for a client without end: a client
//! that stops reading or never finishes asking gives up its place.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::{Duration, Instant};

pub struct Socket {
    stream: TcpStream,
    timeout: Duration,
    /// When all that is read until `patient` must have arrived.
    deadline: Option<Instant>,
}

impl Socket {
    /// What is read of it must arrive within `timeout`, and a write waits that
    /// long at most for the client to take some of it.
    pub fn new(stream: &TcpStream, timeout: Duration) -> io::Result<Socket> {
        stream.set_write_timeout(Some(timeout))?;
        Ok(Socket {
            stream: stream.try_clone()?,
            timeout,
            deadline: Instant::now().checked_add(timeout),
        })
    }

    /// Reads wait as long as they take from here on: an idle client is one
    /// that may ask again.
    pub fn patient(&mut self) -> io::Result<()> {
        self.deadline = None;
        self.stream.set_read_timeout(None)
    }
}

impl Read for Socket {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if let Some(deadline) = self.deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.stream.set_read_timeout(Some(left))?;
        }
        self.stream.read(buffer)
    }
}

impl Write for Socket {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let started = Instant::now();
        let mut written = self.stream.write(data);
        // A write that waited its whole time and placed only a part is of a
        // client that takes next to nothing. It would succeed again and again,
        // as the kernel finds a little more room.
        let waited = started.elapsed() >= self.timeout.mul_f32(0.9);
        if waited && written.as_ref().is_ok_and(|n| *n < data.len()) {
            written = Err(io::ErrorKind::TimedOut.into());
        }
        if let Err(error) = &written {
            if error.kind() != io::ErrorKind::Interrupted {
                // Nothing more is waited for, such as the flush of a buffer
                // that is dropped.
                let _ = self.stream.shutdown(Shutdown::Both);
            }
        }
        written
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
