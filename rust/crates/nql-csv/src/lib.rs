//! CSV and TSV, in and out.

mod read;
mod write;

use std::path::Path;

use nql::package::prelude::*;
use nql::package::{path_of, Result};
use serde::Deserialize;

pub fn package() -> Csv {
    Csv
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Csv;

impl Package for Csv {
    fn manifest(&self) -> Manifest {
        Manifest::new("csv", "CSV and TSV files")
            .extensions(&["csv", "tsv"])
            .option("location", "the file; '-' is standard input")
            .option("path", "the same as location")
            .option("header", "the first line names the columns (default true)")
            .option("delimiter", "one character; a comma, or a tab for .tsv")
            .option(
                "types",
                "reading: 'infer' from the whole file (default) or 'text'",
            )
            .writes()
    }

    fn open(&self, options: Options, _context: &Context) -> Result<Source> {
        read::open(options.parse()?)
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
    pub delimiter: u8,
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
        let tsv = file
            .as_ref()
            .is_some_and(|(path, _)| has_extension(path, "tsv"));
        let delimiter = match self.delimiter.as_deref() {
            None if tsv => b'\t',
            None => b',',
            Some(one) if one.len() == 1 => one.as_bytes()[0],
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

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}
