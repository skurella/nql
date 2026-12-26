//! Logs of changes: a value, then what happens to it, as lines of JSON.
//!
//! ```text
//! {"nql":1,"stream":"9f2c…","type":"list(struct(id: int, name: text))"}
//! {"n":0,"at":{"orders":40},"set":[{"id":1,"name":"ann"}]}
//! {"n":1,"at":{"orders":41},"change":{"each":[[0,{"in":{"name":{"set":"bo"}}}]]}}
//! {"n":2,"at":{"orders":45}}
//! ```
//!
//! A log is only appended to, by one writer at a time. Each run of a writer is
//! a `stream`, whose header says which message it goes on from,
//! `"after":{"stream":…,"n":…}`; a line that ends in the byte 0x18 was never
//! finished and is skipped. A header without `after` starts a log of its own.
//! Each message's `n` is one more than the last; `time`, where the source says,
//! is when it committed; `at` says the positions of the sources that moved. A value may come in
//! parts, `"more":true` on all but the last. A change is `{"set": V}`,
//! `{"in": {name: change}}` of a struct or a dynamic object,
//! `{"each": [[id, change, place?]]}` of a list, where a change may also be
//! `{"add": V}`, `{"del": true}` or null (only moved), or
//! `{"append": [first id, [V, …]]}` for rows that are only added.
//!
//! The location ending in `.zst`, or `compress`, packs the lines with zstd.

mod decode;
mod decoder;
mod encode;
mod encoder;
mod message;
mod raw;
mod read;
mod replay;
#[cfg(test)]
mod tests;
mod types;
mod write;

pub use decoder::{Decoder, Said};
pub use encoder::Encoder;

use std::path::PathBuf;

use nql::package::prelude::*;
use nql::package::{path_of, Result};
use serde::Deserialize;

pub fn package() -> Changes {
    Changes
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Changes;

/// Where a log is.
pub(crate) enum Target {
    Standard,
    /// The path, and as it was written.
    File(PathBuf, String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadOptions {
    location: Option<String>,
    path: Option<String>,
    #[serde(default)]
    raw: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteOptions {
    location: Option<String>,
    path: Option<String>,
    compress: Option<bool>,
    #[serde(default)]
    sync: bool,
}

/// The place an option names, `changes:` before it or not; `-` and none are
/// standard input or output.
fn target(location: Option<String>, path: Option<String>) -> Result<Target> {
    if location.is_some() && path.is_some() {
        return Err(PackageError::new(
            "options: both 'location' and 'path' given",
        ));
    }
    let written = location.or(path).unwrap_or_default();
    let written = written.strip_prefix("changes:").unwrap_or(&written);
    Ok(match written {
        "" | "-" => Target::Standard,
        file => Target::File(path_of(file), file.to_string()),
    })
}

fn write_options(options: Options) -> Result<(Target, bool, bool)> {
    let options: WriteOptions = options.parse()?;
    let target = target(options.location, options.path)?;
    let zst = matches!(&target, Target::File(_, name) if name.ends_with(".zst"));
    Ok((target, options.compress.unwrap_or(zst), options.sync))
}

impl Package for Changes {
    fn manifest(&self) -> Manifest {
        Manifest::new("changes", "logs of changes to a value, as lines of JSON")
            .schemes(&["changes"])
            .extensions(&["changes", "changes.zst"])
            .option("location", "the file; '-' is standard input or output")
            .option("path", "the same as location")
            .option("raw", "reading: the changes themselves as a list")
            .option("compress", "writing: zstd; by default where named .zst")
            .option("sync", "keeping: write through to disk after each message")
            .writes()
    }

    fn open(&self, options: Options, context: &Context) -> Result<Source> {
        let options: ReadOptions = options.parse()?;
        read::open(
            target(options.location, options.path)?,
            options.raw,
            context,
        )
    }

    fn create(&self, options: Options) -> Result<Box<dyn Writer>> {
        let (target, compress, _) = write_options(options)?;
        Ok(Box::new(write::LogWriter::new(target, compress)))
    }

    fn keep(&self, options: Options) -> Result<Box<dyn Replica>> {
        let (target, compress, sync) = write_options(options)?;
        Ok(Box::new(write::LogReplica::new(target, compress, sync)))
    }
}
