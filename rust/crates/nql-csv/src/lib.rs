//! CSV and TSV, in and out.

mod follow;
mod read;
mod write;

use std::path::Path;

use nql::package::prelude::*;
use nql::package::{path_of, Result};
use serde::Deserialize;

/// The names of the files it reads, and of those of a directory.
const EXTENSIONS: [&str; 4] = ["csv", "tsv", "csv.gz", "tsv.gz"];

pub fn package() -> Csv {
    Csv
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Csv;

impl Package for Csv {
    fn manifest(&self) -> Manifest {
        Manifest::new("csv", "CSV and TSV files")
            .extensions(&EXTENSIONS)
            .option(
                "location",
                "the file, or a directory or glob of files read as one list; '-' is standard input",
            )
            .option("path", "the same as location")
            .option("header", "the first line names the columns (default true)")
            .option("delimiter", "one character; a comma, or a tab for .tsv")
            .option(
                "type",
                "reading: the type of each row, a struct of the columns, in place of inferring it",
            )
            .option(
                "types",
                "reading: 'infer' from the whole file (default) or 'text'",
            )
            .writes()
    }

    fn open(&self, options: Options, context: &Context) -> Result<Source> {
        read::open(options.parse()?, context)
    }

    fn create(&self, options: Options) -> Result<Box<dyn Writer>> {
        write::create(options.parse()?)
    }
}

/// The options that reading and writing share.
#[derive(Deserialize)]
pub(crate) struct Place {
    location: Option<String>,
    path: Option<String>,
    header: Option<bool>,
    delimiter: Option<String>,
}

pub(crate) struct Layout {
    /// The path and as it was written; None for a standard stream.
    pub file: Option<(std::path::PathBuf, String)>,
    pub header: bool,
    /// None: by each file's name.
    delimiter: Option<u8>,
}

impl Layout {
    /// The delimiter given, or a tab for a `.tsv` file, or a comma.
    pub fn delimiter(&self, path: Option<&Path>) -> u8 {
        let name = path.and_then(Path::file_name).unwrap_or_default();
        let name = name.to_string_lossy().to_ascii_lowercase();
        let name = name.strip_suffix(".gz").unwrap_or(&name);
        let by_name = if name.ends_with(".tsv") { b'\t' } else { b',' };
        self.delimiter.unwrap_or(by_name)
    }
}

impl Place {
    pub fn layout(self) -> Result<Layout> {
        let location = match (self.location, self.path) {
            (Some(_), Some(_)) => {
                return Err(PackageError::new(
                    "options: both 'location' and 'path' given",
                ))
            }
            (one, other) => one.or(other),
        };
        let file = location.filter(|l| l != "-").map(|l| (path_of(&l), l));
        let delimiter = match self.delimiter.as_deref() {
            None => None,
            Some(one) if one.len() == 1 => Some(one.as_bytes()[0]),
            Some(other) => {
                return Err(PackageError::new(format!(
                    "options: a delimiter is one ASCII character, not {other:?}"
                )))
            }
        };
        Ok(Layout {
            file,
            header: self.header.unwrap_or(true),
            delimiter,
        })
    }
}
