//! Where the bytes come from, and how they are cut into rows.

use std::io::{self, BufRead, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use flate2::read::MultiGzDecoder;
use nql::package::Result;
use nql::package::{path_of, PackageError};

use crate::parse::{Fail, Keys, Parser};

const BUFFER: usize = 1 << 16;

pub(crate) type Bytes = BufReader<Box<dyn Read + Send>>;

/// A file, read afresh each time, or a stream, read once.
#[derive(Clone)]
pub(crate) struct Input {
    pub name: Arc<str>,
    from: From,
}

#[derive(Clone)]
enum From {
    File(PathBuf),
    Stream(Arc<Mutex<Stream>>),
    /// A stream that is one document, taken whole.
    Memory(Arc<[u8]>),
}

/// What is left of a stream: what was read while opening it is kept, to be read
/// again, until the one read takes it all.
struct Stream {
    head: Vec<u8>,
    rest: Option<Box<dyn Read + Send>>,
}

impl Input {
    pub fn file(path: &str) -> Input {
        Input {
            name: Arc::from(path),
            from: From::File(path_of(path)),
        }
    }

    pub fn stream(name: &str, input: Box<dyn Read + Send>) -> Input {
        let stream = Stream {
            head: Vec::new(),
            rest: Some(input),
        };
        Input {
            name: Arc::from(name),
            from: From::Stream(Arc::new(Mutex::new(stream))),
        }
    }

    /// The file's path; None for a stream.
    pub fn path(&self) -> Option<&Path> {
        match &self.from {
            From::File(path) => Some(path),
            From::Stream(_) | From::Memory(_) => None,
        }
    }

    pub fn is_stream(&self) -> bool {
        matches!(self.from, From::Stream(_))
    }

    /// The whole of a stream kept in memory, to be read any number of times.
    pub fn into_memory(self) -> Result<Input> {
        let mut bytes = Vec::new();
        let mut all = self.read()?;
        all.read_to_end(&mut bytes).map_err(|e| self.fail(e))?;
        Ok(Input {
            name: self.name,
            from: From::Memory(bytes.into()),
        })
    }

    /// The extension, without a `.gz`.
    pub fn extension(&self) -> Option<String> {
        let From::File(path) = &self.from else {
            return None;
        };
        extension(path)
    }

    fn fail(&self, error: impl std::fmt::Display) -> PackageError {
        PackageError::new(format!("{}: {error}", self.name))
    }

    /// A look at the start, which a later `read` sees again.
    pub fn peek(&self) -> Result<Bytes> {
        match &self.from {
            From::File(path) => open_file(path).map_err(|e| self.fail(e)),
            From::Stream(stream) => {
                decode(Box::new(Recording(stream.clone(), 0))).map_err(|e| self.fail(e))
            }
            From::Memory(_) => self.read(),
        }
    }

    /// All of it. A stream gives this only once.
    pub fn read(&self) -> Result<Bytes> {
        match &self.from {
            From::File(path) => open_file(path).map_err(|e| self.fail(e)),
            From::Stream(stream) => {
                let mut stream = stream.lock().expect("stream");
                let rest = stream
                    .rest
                    .take()
                    .ok_or_else(|| self.fail("can be read only once"))?;
                let head = std::mem::take(&mut stream.head);
                decode(Box::new(Cursor::new(head).chain(rest))).map_err(|e| self.fail(e))
            }
            From::Memory(bytes) => {
                let bytes = Cursor::new(bytes.clone());
                Ok(BufReader::with_capacity(BUFFER, Box::new(bytes)))
            }
        }
    }
}

/// Reads a stream from the start, keeping what it takes from it.
struct Recording(Arc<Mutex<Stream>>, usize);

impl Read for Recording {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let mut stream = self.0.lock().expect("stream");
        let Stream { head, rest } = &mut *stream;
        if self.1 == head.len() {
            let Some(rest) = rest else { return Ok(0) };
            let read = rest.read(out)?;
            head.extend_from_slice(&out[..read]);
        }
        let n = out.len().min(head.len() - self.1);
        out[..n].copy_from_slice(&head[self.1..self.1 + n]);
        self.1 += n;
        Ok(n)
    }
}

pub(crate) fn extension(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let name = name.strip_suffix(".gz").unwrap_or(&name);
    name.rsplit_once('.').map(|(_, ext)| ext.to_string())
}

fn open_file(path: &Path) -> io::Result<Bytes> {
    let file = std::fs::File::open(path)?;
    if file.metadata()?.is_dir() {
        return Err(io::Error::other("is a directory"));
    }
    decode(Box::new(file))
}

/// Buffers, and unpacks gzip, told by its first bytes.
fn decode(mut input: Box<dyn Read + Send>) -> io::Result<Bytes> {
    let mut magic = Vec::with_capacity(2);
    let mut byte = [0];
    while magic.len() < 2 && input.read(&mut byte)? == 1 {
        magic.push(byte[0]);
        if magic[0] != 0x1f {
            break;
        }
    }
    let gzip = magic == [0x1f, 0x8b];
    let whole = Cursor::new(magic).chain(input);
    let unpacked: Box<dyn Read + Send> = if gzip {
        Box::new(MultiGzDecoder::new(BufReader::with_capacity(BUFFER, whole)))
    } else {
        Box::new(whole)
    };
    Ok(BufReader::with_capacity(BUFFER, unpacked))
}

/// How the input holds rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Framing {
    /// One value per line.
    Lines,
    /// Values one after another.
    Values,
    /// One document, an array: its elements.
    Array,
    /// One document: itself.
    One,
}

const BOM: &[u8] = b"\xef\xbb\xbf";

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

/// Where a column is once `bytes` are read: a count of characters.
fn advance(column: &mut u64, bytes: &[u8]) {
    let new_line = bytes.iter().rposition(|b| *b == b'\n');
    if new_line.is_some() {
        *column = 0;
    }
    let tail = &bytes[new_line.map_or(0, |i| i + 1)..];
    // Every byte but those that continue a character.
    *column += tail.iter().filter(|b| **b & 0xc0 != 0x80).count() as u64;
}

/// Skips white space, counting lines and columns, and gives the byte after it.
fn skip_space(input: &mut Bytes, line: &mut u64, column: &mut u64) -> io::Result<Option<u8>> {
    loop {
        let buffer = input.fill_buf()?;
        if buffer.is_empty() {
            return Ok(None);
        }
        let spaces = buffer.iter().take_while(|b| is_space(**b)).count();
        *line += buffer[..spaces].iter().filter(|b| **b == b'\n').count() as u64;
        let next = buffer.get(spaces).copied();
        advance(column, &buffer[..spaces]);
        input.consume(spaces);
        if next.is_some() {
            return Ok(next);
        }
    }
}

fn skip_bom(input: &mut Bytes) -> io::Result<()> {
    // A BOM is three bytes, which a pipe may give one by one.
    let mut seen = 0;
    while seen < BOM.len() {
        let buffer = input.fill_buf()?;
        let n = buffer
            .iter()
            .zip(&BOM[seen..])
            .take_while(|(a, b)| a == b)
            .count();
        if n == 0 {
            break;
        }
        input.consume(n);
        seen += n;
    }
    if seen > 0 && seen < BOM.len() {
        return Err(io::Error::other("is not UTF-8"));
    }
    Ok(())
}

/// Takes the bytes of one value into `out`, only as far as finding its end
/// needs: the parser checks it. Gives the new lines in it.
fn take_value(input: &mut Bytes, out: &mut Vec<u8>) -> io::Result<u64> {
    let (mut depth, mut quoted, mut escaped) = (0u64, false, false);
    let mut lines = 0;
    let mut first = None;
    loop {
        let buffer = input.fill_buf()?;
        if buffer.is_empty() {
            return Ok(lines);
        }
        let mut used = 0;
        let mut done = false;
        for &byte in buffer {
            let first = *first.get_or_insert(byte);
            // A number or a word ends before what cannot be in one.
            let bare = !matches!(first, b'{' | b'[' | b'"');
            if bare && used + out.len() > 0 && (is_space(byte) || b"{}[]\",:".contains(&byte)) {
                done = true;
                break;
            }
            used += 1;
            lines += u64::from(byte == b'\n');
            if quoted {
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    quoted = false;
                    done = depth == 0;
                }
            } else {
                match byte {
                    b'"' => quoted = true,
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth = depth.saturating_sub(1);
                        done = depth == 0;
                    }
                    _ => {}
                }
            }
            if done {
                break;
            }
        }
        out.extend_from_slice(&buffer[..used]);
        input.consume(used);
        if done {
            return Ok(lines);
        }
    }
}

/// How an input with no `lines` said holds its rows: its first value, and
/// whether anything follows it.
pub(crate) fn detect(input: &Input, extension: Option<&str>) -> Result<Framing> {
    let fail = |e: io::Error| PackageError::new(format!("{}: {e}", input.name));
    let mut bytes = input.peek()?;
    skip_bom(&mut bytes).map_err(fail)?;
    let mut line = 1;
    let Some(first) = skip_space(&mut bytes, &mut line, &mut 0).map_err(fail)? else {
        return match extension {
            Some("json") => Err(PackageError::new(format!("{}: is empty", input.name))),
            _ => Ok(Framing::Values),
        };
    };
    take_value(&mut bytes, &mut Vec::new()).map_err(fail)?;
    Ok(
        match skip_space(&mut bytes, &mut line, &mut 0).map_err(fail)? {
            Some(_) => Framing::Values,
            None => document(first),
        },
    )
}

fn document(first: u8) -> Framing {
    if first == b'[' {
        Framing::Array
    } else {
        Framing::One
    }
}

/// Which of the two a document said to be one is.
pub(crate) fn document_framing(input: &Input) -> Result<Framing> {
    let fail = |e: io::Error| PackageError::new(format!("{}: {e}", input.name));
    let mut bytes = input.peek()?;
    skip_bom(&mut bytes).map_err(fail)?;
    match skip_space(&mut bytes, &mut 1, &mut 0).map_err(fail)? {
        Some(first) => Ok(document(first)),
        None => Err(PackageError::new(format!("{}: is empty", input.name))),
    }
}

/// Gives the rows of an input one by one to a parser.
pub(crate) struct Rows {
    name: Arc<str>,
    input: Bytes,
    framing: Framing,
    /// The row's bytes, or the whole of an array document.
    buffer: Vec<u8>,
    /// The line `buffer` starts on.
    line: u64,
    /// Lines read so far.
    lines: u64,
    /// Values only: the characters read of the line the input is on.
    column: u64,
    /// Where an array document's next element is.
    at: usize,
    started: bool,
    done: bool,
    /// Lines only: wait for more at the end.
    pub follow: bool,
    keys: Keys,
    /// What the rows are of, and the bytes of it read as lines.
    of: Input,
    consumed: u64,
}

/// What asking for a row gave.
pub(crate) enum Next<T> {
    Row(T),
    End,
    /// Following, and nothing whole has been appended yet.
    Wait,
}

impl Rows {
    pub fn new(input: &Input, bytes: Bytes, framing: Framing) -> Rows {
        Rows {
            name: input.name.clone(),
            input: bytes,
            framing,
            buffer: Vec::new(),
            line: 1,
            lines: 0,
            column: 0,
            at: 0,
            started: false,
            done: false,
            follow: false,
            keys: Keys::default(),
            of: input.clone(),
            consumed: 0,
        }
    }

    /// Whether more is buffered, so that asking for a row will not wait long.
    pub fn has_buffered(&self) -> bool {
        match self.framing {
            Framing::Array | Framing::One => true,
            Framing::Lines => self.input.buffer().contains(&b'\n'),
            Framing::Values => !self.input.buffer().iter().all(|b| is_space(*b)),
        }
    }

    fn io(&self, error: io::Error) -> PackageError {
        PackageError::new(format!("{}:{}: {error}", self.name, self.lines + 1))
    }

    /// A followed file that became shorter than what was read of it was
    /// written anew: its lines are read from the start.
    fn start_over_if_shorter(&mut self) -> Result<()> {
        let From::File(path) = &self.of.from else {
            return Ok(());
        };
        // Compressed bytes are not what was counted.
        let compressed = path.extension().is_some_and(|e| e == "gz");
        let shorter = std::fs::metadata(path).is_ok_and(|m| m.len() < self.consumed);
        if compressed || !shorter {
            return Ok(());
        }
        self.input = self.of.read()?;
        self.buffer.clear();
        self.consumed = 0;
        self.lines = 0;
        Ok(())
    }

    /// Runs `row` on a parser at the next row, which must take the whole of it.
    pub fn next<T>(
        &mut self,
        row: impl FnOnce(&mut Parser<'_>) -> std::result::Result<T, Fail>,
    ) -> Result<Next<T>> {
        if self.done {
            return Ok(Next::End);
        }
        if !self.started {
            self.started = true;
            // A file followed from empty has no BOM to look for yet.
            if !self.follow {
                skip_bom(&mut self.input).map_err(|e| self.io(e))?;
            }
            if matches!(self.framing, Framing::Array | Framing::One) {
                self.input
                    .read_to_end(&mut self.buffer)
                    .map_err(|e| self.io(e))?;
            }
        }
        match self.framing {
            Framing::Lines => loop {
                if self.buffer.ends_with(b"\n") {
                    self.buffer.clear();
                }
                let read = self.input.read_until(b'\n', &mut self.buffer);
                self.consumed += read.map_err(|e| self.io(e))? as u64;
                let whole = self.buffer.ends_with(b"\n");
                if !whole && self.follow {
                    self.start_over_if_shorter()?;
                    return Ok(Next::Wait);
                }
                if self.buffer.is_empty() {
                    self.done = true;
                    return Ok(Next::End);
                }
                self.lines += 1;
                self.done = !whole;
                let start = if self.lines == 1 && self.buffer.starts_with(BOM) {
                    BOM.len()
                } else {
                    0
                };
                if !self.buffer[start..].iter().all(|b| is_space(*b)) {
                    // Without its end, so that an error stays on this line.
                    let mut text = &self.buffer[start..];
                    while let [rest @ .., b'\n' | b'\r'] = text {
                        text = rest;
                    }
                    return whole_text(&self.name, (self.lines, 0), text, &mut self.keys, row);
                }
                if self.done {
                    return Ok(Next::End);
                }
            },
            Framing::Values => {
                let found = skip_space(&mut self.input, &mut self.lines, &mut self.column)
                    .map_err(|e| self.io(e))?;
                if found.is_none() {
                    self.done = true;
                    return Ok(Next::End);
                }
                self.buffer.clear();
                let start = (self.lines + 1, self.column);
                self.lines +=
                    take_value(&mut self.input, &mut self.buffer).map_err(|e| self.io(e))?;
                advance(&mut self.column, &self.buffer);
                whole_text(&self.name, start, &self.buffer, &mut self.keys, row)
            }
            Framing::One => {
                self.done = true;
                whole_text(&self.name, (1, 0), &self.buffer, &mut self.keys, row)
            }
            Framing::Array => self.element(row),
        }
    }

    /// The next element of an array document.
    fn element<T>(
        &mut self,
        row: impl FnOnce(&mut Parser<'_>) -> std::result::Result<T, Fail>,
    ) -> Result<Next<T>> {
        let first = self.at == 0;
        // The whole text is checked once; after that only where we are.
        let text = if first {
            std::str::from_utf8(&self.buffer)
                .map_err(|e| utf8_error(&self.name, &self.buffer, 1, e))?
        } else {
            // SAFETY: checked when `at` was 0, and unchanged since.
            unsafe { std::str::from_utf8_unchecked(&self.buffer) }
        };
        let mut parser = Parser::new(text, &self.name, 1, &mut self.keys);
        parser.resume(self.at, self.line);
        let step = |parser: &mut Parser<'_>| {
            let mut found = None;
            let empty = first && {
                parser.expect(b'[')?;
                parser.eat(b']')
            };
            let end = empty || {
                found = Some(row(parser)?);
                if parser.eat(b',') {
                    false
                } else {
                    parser.expect(b']')?;
                    true
                }
            };
            if end {
                parser.end()?;
            }
            Ok((found, end))
        };
        let (found, end) = step(&mut parser).map_err(|fail| parser.error(fail))?;
        self.at = parser.position();
        (self.line, self.done) = (parser.line_at(self.at), end);
        // `line` is that of `at`, so that lines are counted once.
        self.lines = self.line;
        Ok(found.map_or(Next::End, Next::Row))
    }
}

fn utf8_error(name: &str, bytes: &[u8], line: u64, error: std::str::Utf8Error) -> PackageError {
    let before = &bytes[..error.valid_up_to()];
    let line = line + before.iter().filter(|b| **b == b'\n').count() as u64;
    PackageError::new(format!("{name}:{line}: is not UTF-8"))
}

/// Parses `bytes`, which start on `line`, `column` characters into it.
pub(crate) fn whole_text<T>(
    name: &str,
    (line, column): (u64, u64),
    bytes: &[u8],
    keys: &mut Keys,
    row: impl FnOnce(&mut Parser<'_>) -> std::result::Result<T, Fail>,
) -> Result<Next<T>> {
    let text = std::str::from_utf8(bytes).map_err(|e| utf8_error(name, bytes, line, e))?;
    let mut parser = Parser::new(text, name, line, keys);
    parser.indent(column);
    let found = row(&mut parser).and_then(|found| parser.end().map(|()| found));
    found.map(Next::Row).map_err(|fail| parser.error(fail))
}
