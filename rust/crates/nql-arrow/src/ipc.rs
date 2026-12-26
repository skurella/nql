//! The `arrow` package: the Arrow types, and Arrow IPC files (Feather 2), or
//! streams.

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use arrow_ipc::reader::{FileReader, StreamReader};
use arrow_ipc::CompressionType;
use arrow_schema::Schema;
use nql::package::prelude::*;
use nql::package::Result;

use crate::files::{self, failed, FileBatches, FileWriter, Format, Settings};

/// The `arrow` package.
pub struct Arrow;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteOptions {
    location: Option<String>,
    path: Option<String>,
    compression: Option<String>,
}

impl Package for Arrow {
    fn manifest(&self) -> Manifest {
        Manifest::new("arrow", "Arrow types, and Arrow IPC (Feather) files")
            .extensions(&["arrow", "feather"])
            .option("path", "a file; to read, also a directory or a glob")
            .option("compression", "none (default), lz4, zstd")
            .writes()
    }

    fn types(&self) -> Vec<PrimitiveType> {
        crate::types::declared()
    }

    fn type_named(&self, text: &str) -> Option<PrimitiveType> {
        crate::types::parse(text)
    }

    fn open(&self, options: Options) -> Result<Source> {
        files::open(Format::Ipc, options)
    }

    fn create(&self, options: Options) -> Result<Box<dyn Writer>> {
        let options: WriteOptions = options.parse()?;
        let compression = match options.compression.as_deref() {
            None | Some("none") => None,
            Some("lz4") => Some(CompressionType::LZ4_FRAME),
            Some("zstd") => Some(CompressionType::ZSTD),
            Some(other) => {
                return Err(PackageError(format!(
                    "compression '{other}' is not one of none, lz4, zstd"
                )))
            }
        };
        let settings = Settings::Ipc(compression);
        let writer = FileWriter::new(options.location, options.path, settings)?;
        Ok(Box::new(writer))
    }
}

/// Whether the file is in the file format, not the stream format.
fn is_file_format(file: &mut File) -> std::io::Result<bool> {
    let mut magic = [0; 6];
    let read = file.read(&mut magic)?;
    file.rewind()?;
    Ok(read == magic.len() && &magic == b"ARROW1")
}

pub(crate) fn schema(path: &Path) -> Result<Schema> {
    let mut file = File::open(path).map_err(|e| failed(path, e))?;
    let schema = if is_file_format(&mut file).map_err(|e| failed(path, e))? {
        FileReader::try_new(BufReader::new(file), None).map(|r| r.schema())
    } else {
        StreamReader::try_new(BufReader::new(file), None).map(|r| r.schema())
    };
    Ok(schema.map_err(|e| failed(path, e))?.as_ref().clone())
}

/// The batches of one file, with the named columns only.
pub(crate) fn batches(path: &Path, columns: &[String]) -> Result<FileBatches> {
    let all = schema(path)?;
    let roots: Vec<usize> = columns
        .iter()
        .filter_map(|c| all.index_of(c).ok())
        .collect();
    let mut file = File::open(path).map_err(|e| failed(path, e))?;
    Ok(
        if is_file_format(&mut file).map_err(|e| failed(path, e))? {
            let reader = FileReader::try_new(BufReader::new(file), Some(roots));
            Box::new(reader.map_err(|e| failed(path, e))?)
        } else {
            let reader = StreamReader::try_new(BufReader::new(file), Some(roots));
            Box::new(reader.map_err(|e| failed(path, e))?)
        },
    )
}
