//! JSON and NDJSON, in and out.

mod feed;
mod infer;
mod input;
mod keep;
mod parse;
mod pipe;
mod read;
mod value;
mod write;

use std::io::Read;

use nql::package::files;
use nql::package::prelude::*;
use nql::package::Result;
use serde::Deserialize;

pub use parse::raw;
pub use value::Decoder;
pub use write::{to_json, write_base64, write_string, Style};

/// The names of the files it reads, and of those of a directory.
const EXTENSIONS: [&str; 6] = [
    "json",
    "ndjson",
    "jsonl",
    "json.gz",
    "ndjson.gz",
    "jsonl.gz",
];

pub fn package() -> Json {
    Json
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Json;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadOptions {
    pub location: Option<String>,
    pub path: Option<String>,
    pub lines: Option<bool>,
    #[serde(rename = "type")]
    pub ty: Option<String>,
    pub infer: Option<InferOption>,
    #[serde(default)]
    pub follow: bool,
}

/// `infer: true`, or the number of rows to infer from.
#[derive(Clone, Copy, Deserialize)]
#[serde(untagged)]
pub(crate) enum InferOption {
    All(bool),
    Rows(u64),
}

pub(crate) fn location(location: Option<String>, path: Option<String>) -> Result<Option<String>> {
    match (location, path) {
        (Some(_), Some(_)) => Err(PackageError::new(
            "options: both 'location' and 'path' given",
        )),
        (one, other) => Ok(one.or(other)),
    }
}

impl Json {
    /// Opens what `input` gives in place of a file, as standard input is: it can
    /// be read once, unless it is one document.
    pub fn open_stream(
        &self,
        name: &str,
        input: impl Read + Send + 'static,
        options: Options,
        context: &Context,
    ) -> Result<Source> {
        let options: ReadOptions = options.parse()?;
        if location(options.location.clone(), options.path.clone())?.is_some() {
            return Err(PackageError::new("options: a stream has no location"));
        }
        let stream = input::Input::stream(name, Box::new(input));
        read::open(context, vec![stream], false, options)
    }
}

impl Package for Json {
    fn manifest(&self) -> Manifest {
        Manifest::new("json", "JSON and NDJSON files and streams")
            .extensions(&EXTENSIONS)
            .option(
                "location",
                "the file, or a directory or glob of files read as one list; '-' is standard input",
            )
            .option("path", "the same as location")
            .option(
                "lines",
                "one value per line; by default from the extension or detected",
            )
            .option("type", "reading: the type of each row, written in NQL")
            .option(
                "infer",
                "reading: true, or a number of rows, to infer the type from them",
            )
            .option("follow", "reading lines: wait for appended lines")
            .option(
                "compact",
                "writing: no spaces or new lines inside a value (NaN and infinities \
                 are written as null)",
            )
            .writes()
    }

    fn recognizes(&self, location: &str) -> bool {
        location == "-"
    }

    fn open(&self, options: Options, context: &Context) -> Result<Source> {
        let options: ReadOptions = options.parse()?;
        let Some(place) = location(options.location.clone(), options.path.clone())? else {
            return Err(PackageError::new("options: no 'location'"));
        };
        let (inputs, many) = match place.as_str() {
            "-" => {
                let stream = Box::new(std::io::stdin());
                (vec![input::Input::stream("standard input", stream)], false)
            }
            path if files::is_many(path) => {
                let found = files::find(path, "JSON", &EXTENSIONS)?;
                let inputs = found
                    .iter()
                    .map(|file| input::Input::file(&file.to_string_lossy()));
                (inputs.collect(), true)
            }
            // A named pipe is a stream: opening it waits for who writes to it,
            // and what it gives is given once.
            path if pipe::is(path) => {
                let stream = Box::new(pipe::Pipe::new(path));
                (vec![input::Input::stream(path, stream)], false)
            }
            path => (vec![input::Input::file(path)], false),
        };
        read::open(context, inputs, many, options)
    }

    fn create(&self, options: Options) -> Result<Box<dyn Writer>> {
        write::create(options)
    }

    fn keep(&self, options: Options) -> Result<Box<dyn Replica>> {
        write::keep(options)?
            .ok_or_else(|| PackageError::new("package 'json' does not keep values current"))
    }
}
