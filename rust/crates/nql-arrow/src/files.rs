//! What the two file packages share: finding the files, their one row type,
//! reading them batch by batch, and writing to a temporary file.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use arrow_array::RecordBatch;
use arrow_schema::{ArrowError, Schema};
use nql::package::prelude::*;
use nql::package::{list, path_of, record};
use nql::types::ty::same_type_with;
use parquet::arrow::ArrowWriter;
use parquet::file::properties::WriterProperties;

use crate::decode::{transpose, values};
use crate::encode::{check_type, Encoder};
use crate::types::fields_of;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Parquet,
    Ipc,
}

impl Format {
    fn name(self) -> &'static str {
        match self {
            Format::Parquet => "parquet",
            Format::Ipc => "arrow",
        }
    }

    fn extensions(self) -> &'static [&'static str] {
        match self {
            Format::Parquet => &["parquet"],
            Format::Ipc => &["arrow", "feather"],
        }
    }

    fn schema(self, path: &Path) -> Result<Schema> {
        match self {
            Format::Parquet => crate::parquet_file::schema(path),
            Format::Ipc => crate::ipc::schema(path),
        }
    }
}

/// An error that names the file.
pub(crate) fn failed(path: &Path, error: impl std::fmt::Display) -> PackageError {
    PackageError(format!("{}: {error}", path.display()))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadOptions {
    location: Option<String>,
    path: Option<String>,
}

fn one_path(location: Option<String>, path: Option<String>) -> Result<String> {
    match (location, path) {
        (Some(one), None) | (None, Some(one)) => Ok(one),
        _ => Err(PackageError::new(
            "options: give one of 'location' and 'path'",
        )),
    }
}

/// The files a path names: itself, those of a directory with the format's
/// extension, or those a glob matches; in name order.
fn find(format: Format, text: &str) -> Result<Vec<PathBuf>> {
    let path = path_of(text);
    let mut files = Vec::new();
    if path.is_dir() {
        for entry in fs::read_dir(&path).map_err(|e| failed(&path, e))? {
            let file = entry.map_err(|e| failed(&path, e))?.path();
            let extension = file.extension().and_then(|e| e.to_str());
            let ours = extension.is_some_and(|e| format.extensions().contains(&e));
            let hidden = file
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(['.', '_']));
            if ours && !hidden && file.is_file() {
                files.push(file);
            }
        }
    } else if !path.exists() && text.contains(['*', '?', '[']) {
        let pattern = path.to_string_lossy();
        for file in glob::glob(&pattern).map_err(|e| failed(&path, e))? {
            let file = file.map_err(|e| failed(&path, e))?;
            if file.is_file() {
                files.push(file);
            }
        }
    } else {
        return Ok(vec![path]);
    }
    if files.is_empty() {
        return Err(PackageError(format!("{text}: no {} files", format.name())));
    }
    files.sort();
    Ok(files)
}

/// The record's name: the file's stem, or for many files their directory's name.
fn row_name(text: &str, files: &[PathBuf]) -> String {
    let path = path_of(text);
    let named = if files.len() == 1 && files[0] == path {
        path.file_stem()
    } else if path.is_dir() {
        path.file_name()
    } else {
        files[0].parent().and_then(Path::file_name)
    };
    let name = named.or_else(|| files[0].file_stem());
    name.map_or_else(|| "row".to_string(), |n| n.to_string_lossy().into_owned())
}

/// `into` made optional wherever `other`, of the same shape, is.
fn merge_optional(into: &mut NqlType, other: &NqlType) {
    into.optional |= other.optional;
    match (&mut into.kind, &other.kind) {
        (Kind::List(a), Kind::List(b)) => merge_optional(&mut a.item, &b.item),
        (Kind::Struct(a), Kind::Struct(b)) => {
            for (a, b) in a.fields.iter_mut().zip(&b.fields) {
                merge_optional(&mut a.ty, &b.ty);
            }
        }
        _ => {}
    }
}

/// Takes the columns of one more file into `fields`, or says how they differ.
fn merge(fields: &mut [FieldDef], more: &[FieldDef], first: &Path, file: &Path) -> Result<()> {
    let differs = |what: String| {
        Err(PackageError(format!(
            "{}: {what} in {}",
            file.display(),
            first.display()
        )))
    };
    for (i, field) in fields.iter_mut().enumerate() {
        let Some(other) = more.get(i) else {
            return differs(format!("column '{}' is missing, which is", field.name));
        };
        if other.name != field.name {
            return differs(format!(
                "column {} is '{}', but '{}'",
                i + 1,
                other.name,
                field.name
            ));
        }
        if !same_type_with(&field.ty, &other.ty, false, false) {
            return differs(format!(
                "column '{}' is {}, but {}",
                field.name,
                nql::types::syntax::type_syntax(&other.ty),
                nql::types::syntax::type_syntax(&field.ty)
            ));
        }
        merge_optional(&mut field.ty, &other.ty);
    }
    match more.get(fields.len()) {
        Some(extra) => differs(format!("column '{}' is not", extra.name)),
        None => Ok(()),
    }
}

/// Opens the files a source's options name.
pub(crate) fn open(format: Format, options: Options) -> Result<Source> {
    let ReadOptions { location, path } = options.parse()?;
    let text = one_path(location, path)?;
    let files = find(format, &text)?;
    let mut fields: Vec<FieldDef> = Vec::new();
    for (i, file) in files.iter().enumerate() {
        let more = fields_of(&format.schema(file)?);
        if i == 0 {
            for (i, field) in more.iter().enumerate() {
                if more[..i].iter().any(|f| f.name == field.name) {
                    return Err(failed(file, format!("two columns named '{}'", field.name)));
                }
            }
            fields = more;
        } else {
            merge(&mut fields, &more, &files[0], file)?;
        }
    }
    let row = record(&row_name(&text, &files), fields.clone()).ty();
    let reader = Files {
        format,
        text,
        files,
        fields,
    };
    Ok(Source::new(list(row), reader))
}

struct Files {
    format: Format,
    text: String,
    files: Vec<PathBuf>,
    fields: Vec<FieldDef>,
}

/// The batches of one file, after what was skipped inside it.
pub(crate) type FileBatches =
    Box<dyn Iterator<Item = std::result::Result<RecordBatch, ArrowError>> + Send>;

/// What is left to do for one read.
struct Scan {
    format: Format,
    files: VecDeque<PathBuf>,
    fields: Vec<FieldDef>,
    /// The columns to read, in the file's order.
    columns: Vec<String>,
    filter: Vec<RowExpr>,
    skip: u64,
    take: u64,
    current: Option<(PathBuf, FileBatches)>,
    run: Run,
}

impl Scan {
    fn next_batch(&mut self) -> Result<Option<Batch>> {
        loop {
            if self.run.is_cancelled() {
                return Err(PackageError::new("cancelled"));
            }
            if self.take == 0 {
                return Ok(None);
            }
            let Some((path, batches)) = &mut self.current else {
                // Open the next file; it takes what it can of `skip`.
                let Some(path) = self.files.pop_front() else {
                    return Ok(None);
                };
                let batches = match self.format {
                    Format::Parquet => crate::parquet_file::batches(
                        &path,
                        &self.columns,
                        &self.fields,
                        &self.filter,
                        &mut self.skip,
                        self.take,
                    )?,
                    Format::Ipc => crate::ipc::batches(&path, &self.columns)?,
                };
                self.current = Some((path, batches));
                continue;
            };
            let Some(batch) = batches.next() else {
                self.current = None;
                continue;
            };
            let mut batch = batch.map_err(|e| failed(path, e))?;
            // Skip and take what the file did not.
            let skipped = self.skip.min(batch.num_rows() as u64);
            self.skip -= skipped;
            let left = batch.num_rows() as u64 - skipped;
            let taken = left.min(self.take);
            self.take -= taken;
            if taken == 0 {
                continue;
            }
            if taken < batch.num_rows() as u64 {
                batch = batch.slice(skipped as usize, taken as usize);
            }
            let mut columns = Vec::with_capacity(self.fields.len());
            for field in &self.fields {
                let column = match batch.schema_ref().column_with_name(&field.name) {
                    Some((index, arrow)) => Some(values(arrow, batch.column(index))),
                    None if !self.columns.contains(&field.name) => None,
                    None => {
                        let gone = format!("column '{}' is gone since it was opened", field.name);
                        return Err(failed(path, gone));
                    }
                };
                columns.push(column);
            }
            let rows = transpose(columns, batch.num_rows());
            return Ok(Some(Batch::of_rows(rows)));
        }
    }
}

impl Reader for Files {
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        let columns = self.fields.iter().map(|f| f.name.clone());
        let columns = columns.filter(|name| request.uses(name)).collect();
        // A limit counts the rows the filter keeps, which only the plan knows.
        let limit = request.limit.filter(|_| request.filter.is_empty());
        let mut scan = Scan {
            format: self.format,
            files: match keys {
                [] => VecDeque::new(),
                _ => self.files.iter().cloned().collect(),
            },
            fields: self.fields.clone(),
            columns,
            filter: request.filter.clone(),
            skip: limit.map_or(0, |l| l.skip),
            take: limit.and_then(|l| l.take).unwrap_or(u64::MAX),
            current: None,
            run: run.clone(),
        };
        let mut done = false;
        Ok(Batches::new(std::iter::from_fn(move || {
            if done {
                return None;
            }
            let next = scan.next_batch().transpose();
            done = !matches!(next, Some(Ok(_)));
            next
        })))
    }

    fn accept(&self, request: &Request) -> Accept {
        let beyond = !request.by.is_empty() || !request.order.is_empty();
        if beyond || request.aggregate.is_some() {
            return Accept::No;
        }
        if request.filter.is_empty() {
            return Accept::Exactly;
        }
        let skips = self.format == Format::Parquet
            && request
                .filter
                .iter()
                .any(|f| crate::parquet_file::can_skip(f, &self.fields));
        if skips {
            Accept::AtLeast
        } else {
            Accept::No
        }
    }

    fn describe(&self, request: &Request) -> String {
        let mut notes = Vec::new();
        if request.fields.is_some() {
            let used = self.fields.iter().filter(|f| request.uses(&f.name)).count();
            notes.push(format!("{used} of {} columns", self.fields.len()));
        }
        for filter in &request.filter {
            if self.format == Format::Parquet && crate::parquet_file::can_skip(filter, &self.fields)
            {
                let written = filter.to_string();
                let bare = written.strip_prefix('(').and_then(|w| w.strip_suffix(')'));
                notes.push(bare.map_or_else(|| written.clone(), str::to_string));
            }
        }
        if let (Some(limit), true) = (request.limit, request.filter.is_empty()) {
            if limit.skip > 0 {
                notes.push(format!("skip {}", limit.skip));
            }
            if let Some(take) = limit.take {
                notes.push(format!("limit {take}"));
            }
        }
        let mut line = format!("{} {}", self.format.name(), self.text);
        if !notes.is_empty() {
            line = format!("{line} [{}]", notes.join("; "));
        }
        line
    }
}

// --- Writing ----------------------------------------------------------------

/// How a writer compresses, and for Parquet how large its row groups are.
pub(crate) enum Settings {
    Parquet(Box<WriterProperties>),
    Ipc(Option<arrow_ipc::CompressionType>),
}

enum Sink {
    Parquet(Box<ArrowWriter<File>>),
    Ipc(Box<arrow_ipc::writer::FileWriter<BufWriter<File>>>),
}

/// A file being written beside its destination.
struct Writing {
    encoder: Encoder,
    temporary: PathBuf,
    /// Made with the first rows, which complete the schema.
    sink: Option<Sink>,
    rows: u64,
}

pub(crate) struct FileWriter {
    path: PathBuf,
    settings: Settings,
    writing: Option<Writing>,
}

static TEMPORARY: AtomicU64 = AtomicU64::new(0);

impl FileWriter {
    pub(crate) fn new(
        location: Option<String>,
        path: Option<String>,
        settings: Settings,
    ) -> Result<FileWriter> {
        Ok(FileWriter {
            path: path_of(&one_path(location, path)?),
            settings,
            writing: None,
        })
    }

    /// Encodes `rows` and writes them, making the file's writer first.
    fn put(&mut self, rows: &[Value]) -> Result<()> {
        let path = &self.path;
        let writing = self
            .writing
            .as_mut()
            .ok_or_else(|| PackageError::new("write before begin"))?;
        let batch = writing.encoder.encode(rows)?;
        if writing.sink.is_none() {
            let file = File::create(&writing.temporary).map_err(|e| failed(path, e))?;
            let schema = batch.schema();
            writing.sink = Some(match &self.settings {
                Settings::Parquet(properties) => Sink::Parquet(Box::new(
                    ArrowWriter::try_new(file, schema, Some(properties.as_ref().clone()))
                        .map_err(|e| failed(path, e))?,
                )),
                Settings::Ipc(compression) => {
                    let options = arrow_ipc::writer::IpcWriteOptions::default()
                        .try_with_compression(*compression)
                        .map_err(|e| failed(path, e))?;
                    Sink::Ipc(Box::new(
                        arrow_ipc::writer::FileWriter::try_new_with_options(
                            BufWriter::new(file),
                            &schema,
                            options,
                        )
                        .map_err(|e| failed(path, e))?,
                    ))
                }
            });
        }
        match writing.sink.as_mut().expect("made above") {
            Sink::Parquet(writer) => writer.write(&batch).map_err(|e| failed(path, e))?,
            Sink::Ipc(writer) => writer.write(&batch).map_err(|e| failed(path, e))?,
        }
        writing.rows += rows.len() as u64;
        Ok(())
    }
}

impl Writer for FileWriter {
    fn begin(&mut self, ty: &NqlType) -> Result<()> {
        let Kind::List(list) = &ty.kind else {
            return Err(PackageError(format!(
                "{}: only a list can be written to a file, and the result is {}",
                self.path.display(),
                nql::types::syntax::type_syntax(ty)
            )));
        };
        check_type(&list.item, "value").map_err(|e| failed(&self.path, e))?;
        let parent = self.path.parent().filter(|p| !p.as_os_str().is_empty());
        let parent = parent.unwrap_or(Path::new("."));
        fs::create_dir_all(parent).map_err(|e| failed(parent, e))?;
        let name = self
            .path
            .file_name()
            .ok_or_else(|| failed(&self.path, "not a file's path"))?;
        let temporary = parent.join(format!(
            ".{}.{}-{}.tmp",
            name.to_string_lossy(),
            std::process::id(),
            TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
        // Fails here, not after the query, where the directory cannot be written.
        File::create(&temporary).map_err(|e| failed(&self.path, e))?;
        self.writing = Some(Writing {
            encoder: Encoder::new(&list.item)?,
            temporary,
            sink: None,
            rows: 0,
        });
        Ok(())
    }

    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        self.put(&rows)
    }

    fn finish(&mut self) -> Result<Written> {
        // A result without rows is still a file with its columns.
        if self.writing.as_ref().is_some_and(|w| w.sink.is_none()) {
            self.put(&[])?;
        }
        let writing = self.writing.as_mut();
        let writing = writing.ok_or_else(|| PackageError::new("finish before begin"))?;
        let path = &self.path;
        match writing.sink.take() {
            Some(Sink::Parquet(writer)) => {
                writer.close().map_err(|e| failed(path, e))?;
            }
            Some(Sink::Ipc(mut writer)) => {
                writer.finish().map_err(|e| failed(path, e))?;
                let buffered = writer.into_inner().map_err(|e| failed(path, e))?;
                buffered.into_inner().map_err(|e| failed(path, e))?;
            }
            None => return Err(failed(path, "nothing to finish")),
        }
        fs::rename(&writing.temporary, path).map_err(|e| failed(path, e))?;
        let rows = writing.rows;
        self.writing = None;
        Ok(Written {
            rows,
            to: Some(path.display().to_string()),
        })
    }

    fn abort(&mut self) {
        if let Some(writing) = self.writing.take() {
            drop(writing.sink);
            // Nothing to do where it is already gone.
            let _ = fs::remove_file(writing.temporary);
        }
    }
}

impl Drop for FileWriter {
    fn drop(&mut self) {
        self.abort();
    }
}
