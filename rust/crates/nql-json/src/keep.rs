//! A file of lines that rows are appended to, for a result whose rows only
//! come.
//!
//! Beside `x.ndjson` is `x.ndjson.nq`: the positions the rows are at and the
//! length of the file that holds them, written anew after each append. What a
//! stop in between left behind that length is cut off.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use nql::change::bytes::{decode, encode};
use nql::change::{Change, Entry, Held};
use nql::package::prelude::*;
use nql::package::{Cause, Result};
use nql::types::element::Kind;

use crate::write::{to_json, Style};

/// What the file beside says.
struct Mark {
    length: u64,
    at: Value,
    ty: String,
}

pub(crate) struct Lines {
    path: PathBuf,
    /// As it was written, for messages.
    name: String,
    row: Option<NqlType>,
    /// The type as the mark has it.
    ty: String,
    file: Option<File>,
    length: u64,
    written: u64,
    /// The positions the mark has, where it has any.
    at: Option<Positions>,
}

impl Lines {
    pub fn new(path: PathBuf, name: String) -> Lines {
        Lines {
            path,
            name,
            row: None,
            ty: String::new(),
            file: None,
            length: 0,
            written: 0,
            at: None,
        }
    }

    fn failed(&self) -> impl Fn(io::Error) -> PackageError + '_ {
        |error| PackageError::new(format!("writing {}: {error}", self.name))
    }

    fn mark_path(&self) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(".nq");
        name.into()
    }

    fn mark(&self) -> Result<Option<Mark>> {
        let bytes = match fs::read(self.mark_path()) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(self.failed()(error)),
        };
        let mark = decode(&bytes, |r| {
            Some(Mark {
                length: r.number()?,
                at: r.value()?,
                ty: String::from_utf8(r.bytes()?.to_vec()).ok()?,
            })
        });
        Ok(mark)
    }

    fn set_mark(&self, at: &Positions) -> Result<()> {
        let bytes = encode(|w| {
            w.number(self.length);
            w.value(at);
            w.bytes(self.ty.as_bytes());
        });
        let (atomic, mut file) = AtomicFile::create(&self.mark_path()).map_err(self.failed())?;
        file.write_all(&bytes).map_err(self.failed())?;
        atomic.commit().map_err(self.failed())
    }

    /// Before the file is written anew: a stop from here on finds it at the
    /// positions it was at and holding nothing, or at none where it was at
    /// none, and what is kept to set it is given again.
    fn unmark(&mut self) -> Result<()> {
        self.file = None;
        self.length = 0;
        match self.at.clone() {
            Some(at) => self.set_mark(&at),
            None => match fs::remove_file(self.mark_path()) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(self.failed()(error)),
                _ => Ok(()),
            },
        }
    }

    fn line(&self, row: &Held, out: &mut String) -> Result<()> {
        let ty = self.row.as_ref().expect("begin was called");
        let line = to_json(ty, &row.to_value(), Style::Compact);
        // As the writer does, which has no form for an error either.
        if let Some(message) = error_in(&row.to_value()) {
            return Err(PackageError::new(format!(
                "cannot write an error value: {message}"
            )));
        }
        out.push_str(&line);
        out.push('\n');
        Ok(())
    }
}

/// The lines of the file from byte `from` on, an unended one too.
fn lines_from(path: &Path, from: u64) -> io::Result<u64> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(from))?;
    let mut chunk = [0; 1 << 16];
    let (mut lines, mut last) = (0, b'\n');
    loop {
        let read = file.read(&mut chunk)?;
        if read == 0 {
            return Ok(lines + u64::from(last != b'\n'));
        }
        lines += chunk[..read].iter().filter(|b| **b == b'\n').count() as u64;
        last = chunk[read - 1];
    }
}

fn error_in(value: &Value) -> Option<&str> {
    match value {
        Value::Error(message) => Some(message),
        Value::Struct(values) | Value::List(values) => values.iter().find_map(error_in),
        Value::Object(object) => object.iter().find_map(|(_, value)| error_in(value)),
        _ => None,
    }
}

impl Replica for Lines {
    fn begin(&mut self, shape: &Shape) -> Result<Option<Positions>> {
        let row = match &shape.ty.kind {
            Kind::List(list) if shape.grows => (*list.item).clone(),
            _ => {
                return Err(PackageError::new(format!(
                    "{}: the rows of this result change; a file of lines holds rows that only come",
                    self.name
                )))
            }
        };
        self.ty = nql::types::syntax::type_syntax(&row);
        self.row = Some(row);

        // What is there is gone on from only where the mark says all of it.
        let Some(mark) = self.mark()? else {
            return Ok(None);
        };
        let length = fs::metadata(&self.path).map(|m| m.len()).ok();
        if mark.ty != self.ty || length.is_none_or(|length| length < mark.length) {
            return Ok(None);
        }
        // What is there after that was not saved: it goes, and is said.
        let cut = lines_from(&self.path, mark.length).map_err(self.failed())?;
        if cut > 0 {
            let s = if cut == 1 { "" } else { "s" };
            // Standard error closed is no reason to stop.
            let _ = writeln!(
                io::stderr(),
                "{}: cut off {cut} line{s} after the last saved position: a run that was stopped \
                 wrote them and writes them again, or another program did, and only nq writes this \
                 file",
                self.name
            );
        }
        let file = OpenOptions::new().append(true).open(&self.path);
        let file = file.map_err(self.failed())?;
        file.set_len(mark.length).map_err(self.failed())?;
        self.file = Some(file);
        self.length = mark.length;
        self.at = Some(mark.at.clone());
        Ok(Some(mark.at))
    }

    fn reset(&mut self, value: &Held, at: &Positions) -> Result<()> {
        let Held::List(rows) = value else {
            return Err(PackageError::new(format!("{}: not a list", self.name)));
        };
        let mut text = String::new();
        for row in rows.values() {
            self.line(row, &mut text)?;
        }
        self.unmark()?;
        let (atomic, mut file) = AtomicFile::create(&self.path).map_err(self.failed())?;
        file.write_all(text.as_bytes()).map_err(self.failed())?;
        atomic.commit().map_err(self.failed())?;
        let file = OpenOptions::new().append(true).open(&self.path);
        self.file = Some(file.map_err(self.failed())?);
        self.length = text.len() as u64;
        self.written += rows.len() as u64;
        self.set_mark(at)?;
        self.at = Some(at.clone());
        Ok(())
    }

    fn apply(&mut self, change: Option<&Change>, at: &Positions) -> Result<()> {
        let changes = |what: &str| {
            PackageError::new(format!(
                "{}: {what}; a file of lines holds rows that only come",
                self.name
            ))
        };
        let mut added = Vec::new();
        match change {
            None => {}
            Some(Change::List(list)) => {
                for (id, entry) in list.entries() {
                    let Entry::Insert { place, value } = entry else {
                        return Err(changes("a row of the result changed"));
                    };
                    added.push((place.as_ref().unwrap_or(id), value));
                }
            }
            Some(_) => return Err(changes("the result was replaced")),
        }
        added.sort_by(|a, b| a.0.cmp(b.0));
        let mut text = String::new();
        for (_, row) in &added {
            self.line(row, &mut text)?;
        }

        let Some(file) = &mut self.file else {
            return Err(PackageError::new("a change before the value"));
        };
        // Another writer is told by the length.
        if file.metadata().map(|m| m.len()).ok() != Some(self.length) {
            return Err(PackageError::new(format!(
                "{}: another writer has changed the file",
                self.name
            ))
            .because(Cause::Refused));
        }
        file.write_all(text.as_bytes())
            .map_err(|error| PackageError::new(format!("writing {}: {error}", self.name)))?;
        self.length += text.len() as u64;
        self.written += added.len() as u64;
        self.set_mark(at)?;
        self.at = Some(at.clone());
        Ok(())
    }

    fn finish(&mut self) -> Result<Written> {
        Ok(Written {
            rows: self.written,
            to: Some(self.name.clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use nql::change::Rows;
    use nql::package::{list, primitive};
    use nql::types::element::PrimitiveType;

    use super::*;

    /// Killed while it is written anew: it goes on from where it was, empty.
    #[test]
    fn a_file_cut_short_while_it_is_written_anew_keeps_its_positions() {
        let directory = std::env::temp_dir().join(format!("nq-lines-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("out.ndjson");
        let shape = Shape {
            ty: list(primitive(&PrimitiveType::new("int"))),
            key: None,
            grows: true,
        };
        let lines = || Lines::new(path.clone(), "out.ndjson".to_string());
        let empty = Held::List(Rows::from_keyed([]));

        let mut first = lines();
        assert_eq!(first.begin(&shape).unwrap(), None);
        first.reset(&empty, &Value::Int(1)).unwrap();
        first.unmark().unwrap();
        let mut again = lines();
        assert_eq!(again.begin(&shape).unwrap(), Some(Value::Int(1)));
        again.reset(&empty, &Value::Int(2)).unwrap();
        assert_eq!(lines().begin(&shape).unwrap(), Some(Value::Int(2)));
        fs::remove_dir_all(&directory).unwrap();
    }
}
