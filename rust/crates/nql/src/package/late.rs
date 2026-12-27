//! The file rows set aside are written to (`late:`), each once however often
//! its source is read: by single runs, followed ones and restarts, in one
//! process or several.
//!
//! A row is named by its place in the source, its partition and how many rows
//! of the partition came up to it, together with its line. What was written is
//! noted beside the file, in `FILE.places`, a line `place line` of hashes for
//! each row.
//!
//! A line of the file that no place claims, as of a run that was stopped
//! between the two writes, is taken by the next new place with that line. Where
//! the file holds less than the places say, it was emptied or replaced, and
//! they are forgotten.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// One row to write.
pub(super) struct SetAside {
    pub part: i64,
    /// The rows of the partition up to and with this one.
    pub row: u64,
    pub line: String,
}

/// The `late` file of one source, and what has been read of it and of its
/// places.
#[derive(Default)]
pub(super) struct LateFile(Mutex<Known>);

#[derive(Default)]
struct Known {
    file: Tail,
    places: Tail,
    /// The lines the file holds, and those the places claim, by their hashes.
    held: HashMap<u64, u64>,
    claimed: HashMap<u64, u64>,
    written: HashSet<u64>,
}

/// How far a file that is only appended to has been read.
#[derive(Default)]
struct Tail {
    identity: u64,
    /// The bytes of the whole lines read.
    read: u64,
}

impl Tail {
    /// Whether `file` is not the one read so far, or is shorter.
    fn replaced(&mut self, file: &File) -> io::Result<bool> {
        let found = file.metadata()?;
        #[cfg(unix)]
        let identity = std::os::unix::fs::MetadataExt::ino(&found);
        #[cfg(not(unix))]
        let identity = 0;
        let replaced = identity != self.identity || found.len() < self.read;
        self.identity = identity;
        Ok(replaced && self.read > 0)
    }

    /// The whole lines appended since, and whether an unfinished one follows.
    fn more(&mut self, mut file: &File) -> io::Result<(Vec<Vec<u8>>, bool)> {
        file.seek(SeekFrom::Start(self.read))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        self.read += whole as u64;
        let lines = bytes[..whole].split(|b| *b == b'\n');
        let lines = lines.filter(|line| !line.is_empty());
        Ok((lines.map(<[u8]>::to_vec).collect(), whole < bytes.len()))
    }
}

/// FNV-1a: the places are kept on disk, so the hash is one that stays.
fn hash(parts: &[&[u8]]) -> u64 {
    let bytes = parts.iter().flat_map(|part| part.iter());
    bytes.fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    })
}

fn beside(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".places");
    PathBuf::from(name)
}

fn open(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).append(true).create(true).open(path)
}

impl Known {
    /// Reads what others have written since.
    fn catch_up(&mut self, file: &File, places: &File) -> io::Result<(bool, bool)> {
        let file_replaced = self.file.replaced(file)?;
        let places_replaced = self.places.replaced(places)?;
        if file_replaced || places_replaced {
            let (file, places) = (self.file.identity, self.places.identity);
            *self = Known::default();
            (self.file.identity, self.places.identity) = (file, places);
        }
        let (lines, unfinished) = self.file.more(file)?;
        for line in lines {
            *self.held.entry(hash(&[&line])).or_default() += 1;
        }
        let (notes, torn) = self.places.more(places)?;
        for note in notes {
            // Two hashes of 16 digits; else a note that was never finished.
            let note = std::str::from_utf8(&note).ok();
            let note = note.filter(|note| note.len() == 33);
            let note = note.and_then(|note| note.split_once(' '));
            let of = |hex| u64::from_str_radix(hex, 16).ok();
            if let Some((Some(place), Some(line))) = note.map(|(p, l)| (of(p), of(l))) {
                self.written.insert(place);
                *self.claimed.entry(line).or_default() += 1;
            }
        }
        // The file holds less than was written to it: it starts over.
        let lost = self.claimed.iter();
        let lost = lost
            .filter(|(line, claimed)| self.held.get(line).is_none_or(|held| held < claimed))
            .count();
        if lost > 0 {
            places.set_len(0)?;
            self.places.read = 0;
            self.written.clear();
            self.claimed.clear();
        }
        Ok((unfinished, torn && lost == 0))
    }
}

impl LateFile {
    /// Appends to the file at `path` the lines of the `rows` not written yet.
    pub fn write(&self, path: &Path, rows: &[SetAside]) -> io::Result<()> {
        // One writer at a time, of this process or another.
        let mut places = open(&beside(path))?;
        places.lock()?;
        let mut file = open(path)?;
        let mut known = self.0.lock().expect("the late rows written");
        let (unfinished, torn) = known.catch_up(&file, &places)?;

        let end = |needed: bool| String::from(if needed { "\n" } else { "" });
        let (mut lines, mut notes) = (end(unfinished), end(torn));
        for row in rows {
            let line = hash(&[row.line.as_bytes()]);
            let (part, number) = (row.part.to_le_bytes(), row.row.to_le_bytes());
            let place = hash(&[&part, &number, row.line.as_bytes()]);
            if !known.written.insert(place) {
                continue;
            }
            let claimed = known.claimed.entry(line).or_default();
            *claimed += 1;
            let claimed = *claimed;
            let held = known.held.entry(line).or_default();
            if *held < claimed {
                *held = claimed;
                lines.push_str(&row.line);
                lines.push('\n');
            }
            notes.push_str(&format!("{place:016x} {line:016x}\n"));
        }

        // The file first: a line without its note is claimed by the row when
        // it is read again, where a note without its line would lose it.
        file.write_all(lines.as_bytes())?;
        places.write_all(notes.as_bytes())?;
        known.file.read = file.metadata()?.len();
        known.places.read = places.metadata()?.len();
        Ok(())
    }
}
