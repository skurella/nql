//! A directory as an NQL source: a file is a record, and what is in a
//! directory, its text and its lines are links. Read only.
//!
//! `rust/guide/tutorials/write-a-package.md` explains this code.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use nql::package::prelude::*;
use nql::package::{function, path_of};
use nql::types::time::Timestamp;
use serde::Deserialize;

pub fn package() -> Fs {
    Fs
}

pub struct Fs;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FsOptions {
    location: Option<String>,
    path: Option<String>,
}

impl Package for Fs {
    fn manifest(&self) -> Manifest {
        Manifest::new("fs", "A directory: its files, their text and lines")
            .schemes(&["fs"])
            .option("location", "the directory, or fs:DIR")
            .option("path", "the same as location")
    }

    fn types(&self) -> Vec<PrimitiveType> {
        vec![kind_type()]
    }

    fn functions(&self) -> Vec<ScalarFunction> {
        let text = || PrimitiveType::new("text");
        let parameters = [("path", text()), ("pattern", text())];
        let glob = function("glob", &parameters, PrimitiveType::bool())
            .doc(
                "Whether a path matches a pattern of `*`, `**` and `?`.",
                r#"glob("src/lib.rs", "*.rs")"#,
            )
            .kernel(|args| match args {
                [Value::Text(path), Value::Text(pattern)] => {
                    Ok(Value::Bool(matches(path, pattern)))
                }
                _ => Err("glob takes two texts".to_string()),
            });
        vec![glob]
    }

    fn open(&self, options: Options, _context: &Context) -> Result<Source> {
        let FsOptions { location, path } = options.parse()?;
        let Some(place) = location.or(path) else {
            return Err(PackageError::new("options: no 'location' or 'path'"));
        };
        let root = path_of(place.strip_prefix("fs:").unwrap_or(&place));
        let root = root
            .canonicalize()
            .map_err(|e| PackageError::from(e).while_(format!("opening {place}")))?;
        if !root.is_dir() {
            return Err(PackageError::new(format!("{place} is not a directory")));
        }
        let row = row(&root, ".", &Request::default())?;
        Ok(Source::value(file_type(&Arc::new(root)), row))
    }
}

/// Whether `path` matches `pattern`: `*` is any characters but `/`, `**` any,
/// `?` one but `/`. A pattern without a `/` is of the file's name alone.
fn matches(path: &str, pattern: &str) -> bool {
    let path = match pattern.contains('/') {
        true => path,
        false => path.rsplit('/').next().unwrap_or(path),
    };
    let path: Vec<char> = path.chars().collect();
    // The ends of `path` that the pattern read so far can reach.
    let mut ends = vec![false; path.len() + 1];
    ends[0] = true;
    let mut pattern = pattern.chars().peekable();
    while let Some(c) = pattern.next() {
        let any = c == '*' && pattern.next_if_eq(&'*').is_some();
        let mut next = vec![false; path.len() + 1];
        if c == '*' {
            let mut open = false;
            for end in 0..=path.len() {
                if end > 0 && !any && path[end - 1] == '/' {
                    open = false;
                }
                open |= ends[end];
                next[end] = open;
            }
        } else {
            for end in 1..=path.len() {
                let one = c == path[end - 1] || (c == '?' && path[end - 1] != '/');
                next[end] = ends[end - 1] && one;
            }
        }
        ends = next;
    }
    ends[path.len()]
}

fn kind_type() -> PrimitiveType {
    let kinds = ["file", "dir", "symlink", "other"].map(Arc::from);
    let domain = Domain::OneOf(Arc::from(kinds));
    PrimitiveType::of_package("fs", "kind", domain, Storage::Utf8)
}

fn file_type(root: &Arc<PathBuf>) -> NqlType {
    let std = |name| primitive(&PrimitiveType::new(name));
    let (string, int, time) = (std("text"), std("int"), std("timestamp"));
    let file = record(
        "file",
        vec![
            field("name", string.clone()),
            field("path", string.clone()),
            field("size", int.clone()),
            field("modified", time),
            field("kind", primitive(&kind_type())),
            field("extension", optional(string.clone())),
        ],
    );
    let line = vec![field("number", int), field("text", string.clone())];
    let line = NqlType::structure(line, false);
    let reader = |what| FsLink {
        root: root.clone(),
        what,
    };
    file.link("entries", list(file.ty()), &["path"], reader(What::Entries));
    file.link(
        "parent",
        optional(file.ty()),
        &["path"],
        reader(What::Parent),
    );
    file.link("text", optional(string), &["path"], reader(What::Text));
    file.link("lines", list(line), &["path"], reader(What::Lines));
    file.ty()
}

/// The values of one file's fields, in the type's order. Those the query does
/// not use may be null.
fn row(root: &Path, path: &str, request: &Request) -> Result<Value> {
    let full = root.join(path);
    let reading =
        |e: std::io::Error| PackageError::from(e).while_(format!("reading {}", full.display()));
    let name = match path {
        "." => root.file_name(),
        _ => full.file_name(),
    };
    let name = name.unwrap_or_default().to_string_lossy();
    let extension = Path::new(&*name).extension();
    let extension = extension.map_or(Value::Null, |e| Value::Text(e.to_string_lossy().into()));
    // A stat per file, only where the query needs one.
    let (mut size, mut modified, mut kind) = (Value::Null, Value::Null, Value::Null);
    if ["size", "modified", "kind"].iter().any(|f| request.uses(f)) {
        let found = fs::symlink_metadata(&full).map_err(reading)?;
        let is = found.file_type();
        size = Value::Int(if is.is_file() { found.len() as i64 } else { 0 });
        let since = found
            .modified()
            .map_err(reading)?
            .duration_since(UNIX_EPOCH);
        let since = since.unwrap_or_default();
        modified = Timestamp::new(since.as_secs() as i64, since.subsec_nanos())
            .map_or(Value::Error("no such time".into()), Value::Timestamp);
        kind = Value::Text(
            match (is.is_file(), is.is_dir(), is.is_symlink()) {
                (true, ..) => "file",
                (_, true, _) => "dir",
                (_, _, true) => "symlink",
                _ => "other",
            }
            .into(),
        );
    }
    Ok(Value::Struct(vec![
        Value::Text(name.into()),
        Value::Text(path.into()),
        size,
        modified,
        kind,
        extension,
    ]))
}

#[derive(Clone, Copy)]
enum What {
    Entries,
    Parent,
    Text,
    Lines,
}

struct FsLink {
    root: Arc<PathBuf>,
    what: What,
}

impl FsLink {
    /// The rows of the file at `path`.
    fn rows(&self, path: &str, request: &Request) -> Result<Vec<Value>> {
        let full = self.root.join(path);
        let reading =
            |e: std::io::Error| PackageError::from(e).while_(format!("reading {}", full.display()));
        // Only a real directory has entries, and only a real file has text.
        let is = fs::symlink_metadata(&full).map_err(reading)?.file_type();
        let text = || match is.is_file() {
            false => Ok(None),
            true => match fs::read_to_string(&full) {
                Ok(text) => Ok(Some(text)),
                // Not UTF-8.
                Err(e) if e.kind() == ErrorKind::InvalidData => Ok(None),
                Err(e) => Err(reading(e)),
            },
        };
        match self.what {
            What::Entries if is.is_dir() => {
                let names = fs::read_dir(&full)
                    .map_err(reading)?
                    .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
                    .collect::<std::io::Result<Vec<String>>>();
                let mut names = names.map_err(reading)?;
                names.sort();
                let paths = request.limited(names).map(|name| match path {
                    "." => name,
                    _ => format!("{path}/{name}"),
                });
                paths.map(|p| row(&self.root, &p, request)).collect()
            }
            What::Entries => Ok(Vec::new()),
            What::Parent if path == "." => Ok(Vec::new()),
            What::Parent => {
                let parent = path.rsplit_once('/').map_or(".", |(parent, _)| parent);
                Ok(vec![row(&self.root, parent, request)?])
            }
            What::Text => Ok(text()?.map(|t| Value::Text(t.into())).into_iter().collect()),
            What::Lines => {
                let lines = text()?.unwrap_or_default();
                let lines = lines.lines().enumerate().map(|(i, line)| {
                    let number = Value::Int(i as i64 + 1);
                    Value::Struct(vec![number, Value::Text(line.into())])
                });
                Ok(request.limited(lines).collect())
            }
        }
    }
}

impl Reader for FsLink {
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        let mut found = Vec::new();
        for (index, key) in keys.iter().enumerate() {
            if run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            let [Value::Text(path)] = key.as_slice() else {
                return Err(PackageError::new(format!("not a path: {key:?}")));
            };
            let rows = self.rows(path, request)?;
            found.extend(rows.into_iter().map(|row| (index, row)));
        }
        Ok(Batches::keyed(found))
    }

    /// The fields used and a limit; a filter or an order is the plan's to do.
    fn accept(&self, request: &Request) -> Accept {
        match request.asks_only(&[Part::Limit, Part::Fields]) {
            true => Accept::Exactly,
            false => Accept::No,
        }
    }

    fn describe(&self, request: &Request) -> String {
        // `nq explain` says which link; we say where and how much.
        let mut line = self.root.display().to_string();
        if let Some(take) = request.limit.and_then(|l| l.take) {
            line += &format!(", at most {take} each");
        }
        let stat = ["size", "modified", "kind"];
        if matches!(self.what, What::Entries) && !stat.iter().any(|f| request.uses(f)) {
            line += ", names only";
        }
        line
    }
}

#[cfg(doctest)]
#[doc = include_str!("../../../guide/tutorials/write-a-package.md")]
pub struct Tutorial;

#[cfg(doctest)]
#[doc = include_str!("../../../guide/docs/packages.md")]
pub struct PackagesGuide;

#[cfg(doctest)]
#[doc = include_str!("../../../guide/docs/types.md")]
pub struct TypesGuide;
