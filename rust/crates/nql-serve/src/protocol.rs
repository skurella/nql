//! Version 3 of the Postgres protocol: the frames, and the backend's messages.

use std::io::{self, BufWriter, Read, Write};
use std::net::TcpStream;

/// The longest message taken from a client.
const MAX_MESSAGE: usize = 16 << 20;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// A message without a tag, as a startup is: the body after the length.
pub fn read_untagged(input: &mut impl Read, max: usize) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    input.read_exact(&mut length)?;
    let length = (u32::from_be_bytes(length) as usize)
        .checked_sub(4)
        .filter(|n| *n <= max)
        .ok_or_else(|| invalid("a message of a wrong length"))?;
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    Ok(body)
}

pub fn read_message(input: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let mut tag = [0];
    input.read_exact(&mut tag)?;
    Ok((tag[0], read_untagged(input, MAX_MESSAGE)?))
}

/// Takes a message's fields in order.
pub struct Fields<'a>(pub &'a [u8]);

impl<'a> Fields<'a> {
    pub fn bytes(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if n > self.0.len() {
            return Err(invalid("a message that ends early"));
        }
        let (taken, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(taken)
    }

    pub fn u8(&mut self) -> io::Result<u8> {
        Ok(self.bytes(1)?[0])
    }

    pub fn i16(&mut self) -> io::Result<i16> {
        let b = self.bytes(2)?;
        Ok(i16::from_be_bytes([b[0], b[1]]))
    }

    pub fn count(&mut self) -> io::Result<usize> {
        Ok(self.i16()? as u16 as usize)
    }

    pub fn i32(&mut self) -> io::Result<i32> {
        let b = self.bytes(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// A text ending in a zero byte.
    pub fn cstr(&mut self) -> io::Result<&'a [u8]> {
        let end = self
            .0
            .iter()
            .position(|b| *b == 0)
            .ok_or_else(|| invalid("a text without an end"))?;
        let text = self.bytes(end)?;
        self.bytes(1)?;
        Ok(text)
    }

    pub fn name(&mut self) -> io::Result<String> {
        Ok(String::from_utf8_lossy(self.cstr()?).into_owned())
    }
}

pub fn put_i16(out: &mut Vec<u8>, n: i16) {
    out.extend_from_slice(&n.to_be_bytes());
}

pub fn put_i32(out: &mut Vec<u8>, n: i32) {
    out.extend_from_slice(&n.to_be_bytes());
}

pub fn put_cstr(out: &mut Vec<u8>, text: &str) {
    // A zero byte would end the text early and break the message.
    out.extend(text.bytes().filter(|b| *b != 0));
    out.push(0);
}

/// An ErrorResponse.
#[derive(Clone, Debug, Default)]
pub struct ErrorReply {
    /// The SQLSTATE.
    pub code: &'static str,
    pub message: String,
    pub detail: Option<String>,
    pub hint: Option<String>,
    /// The character of the query, counted from 1.
    pub position: Option<usize>,
}

impl ErrorReply {
    pub fn new(code: &'static str, message: impl Into<String>) -> ErrorReply {
        ErrorReply {
            code,
            message: message.into(),
            ..ErrorReply::default()
        }
    }

    pub fn cancelled() -> ErrorReply {
        ErrorReply::new("57014", "canceling statement due to user request")
    }
}

/// What the server writes to a client.
pub struct Out {
    stream: BufWriter<TcpStream>,
    body: Vec<u8>,
}

impl Out {
    pub fn new(stream: TcpStream) -> Out {
        Out {
            stream: BufWriter::with_capacity(1 << 16, stream),
            body: Vec::new(),
        }
    }

    pub fn message(&mut self, tag: u8, fill: impl FnOnce(&mut Vec<u8>)) -> io::Result<()> {
        self.body.clear();
        fill(&mut self.body);
        let length = i32::try_from(self.body.len() + 4).map_err(|_| invalid("a row too long"))?;
        self.stream.write_all(&[tag])?;
        self.stream.write_all(&length.to_be_bytes())?;
        self.stream.write_all(&self.body)?;
        // A very long row does not stay allocated.
        if self.body.capacity() > 1 << 20 {
            self.body = Vec::new();
        }
        Ok(())
    }

    /// A byte outside any message, as the answer to an SSLRequest.
    pub fn byte(&mut self, byte: u8) -> io::Result<()> {
        self.stream.write_all(&[byte])?;
        self.stream.flush()
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }

    pub fn empty(&mut self, tag: u8) -> io::Result<()> {
        self.message(tag, |_| {})
    }

    pub fn command_complete(&mut self, tag: &str) -> io::Result<()> {
        self.message(b'C', |body| put_cstr(body, tag))
    }

    pub fn ready(&mut self, status: u8) -> io::Result<()> {
        self.message(b'Z', |body| body.push(status))?;
        self.flush()
    }

    pub fn parameter(&mut self, name: &str, value: &str) -> io::Result<()> {
        self.message(b'S', |body| {
            put_cstr(body, name);
            put_cstr(body, value);
        })
    }

    pub fn error(&mut self, error: &ErrorReply) -> io::Result<()> {
        self.report("ERROR", error)
    }

    /// An error that ends the connection.
    pub fn fatal(&mut self, error: &ErrorReply) -> io::Result<()> {
        self.report("FATAL", error)?;
        self.flush()
    }

    fn report(&mut self, severity: &str, error: &ErrorReply) -> io::Result<()> {
        self.message(b'E', |body| {
            let mut field = |code: u8, text: &str| {
                body.push(code);
                put_cstr(body, text);
            };
            field(b'S', severity);
            field(b'V', severity);
            field(b'C', error.code);
            field(b'M', &error.message);
            if let Some(detail) = &error.detail {
                field(b'D', detail);
            }
            if let Some(hint) = &error.hint {
                field(b'H', hint);
            }
            if let Some(position) = error.position {
                field(b'P', &position.to_string());
            }
            body.push(0);
        })
    }
}
