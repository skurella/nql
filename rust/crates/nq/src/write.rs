//! `-o`: a result written to a location or a configured sink.

use std::io::{BufWriter, Write};
use std::sync::Arc;

use nql::package::{path_of, AtomicFile, Package, Run, Writer, Written};
use nql::session::Prepared;
use nql::types::ty::NqlType;
use nql::types::value::Value;

use crate::args::{Args, Format};
use crate::failure::{Failure, Result};
use crate::inputs::{self, option_value, Target};
use crate::layout::Paint;
use crate::output;
use crate::workspace::Workspace;

fn no_writer(workspace: &Workspace, output: &str) -> Failure {
    let extensions: Vec<String> = inputs::manifests(&workspace.session)
        .into_iter()
        .filter(|m| m.writes)
        .flat_map(|m| m.extensions)
        .map(|e| format!(".{e}"))
        .collect();
    Failure::source(format!(
        "-o {output}: no package writes a file of this name; the names end in {}, \
         and -t says the format of any other",
        extensions.join(" ")
    ))
}

pub fn target(workspace: &Workspace, args: &Args, output: &str) -> Result<Target> {
    let sink = workspace
        .config
        .as_ref()
        .and_then(|config| config.sinks.get(output));
    let mut target = match sink {
        Some(entry) => workspace.place(&format!("sinks.{output}"), entry.line, &entry.value)?,
        None => match args.format {
            // `-t` says the format of the file.
            Some(format) => {
                let package = match format {
                    Format::Json | Format::Ndjson => "json",
                    Format::Csv => "csv",
                    Format::Changes => "changes",
                    Format::Table | Format::Raw => unreachable!("written as text"),
                };
                let mut target = inputs::target(&workspace.session, Some(package), output, &[])?;
                if format == Format::Ndjson {
                    target.options = target.options.with("lines", true);
                }
                target
            }
            None => inputs::target(&workspace.session, None, output, &[])
                .map_err(|_| no_writer(workspace, output))?,
        },
    };
    for (name, value) in &args.output_options {
        target.options = option_value(target.options, name, value);
    }
    Ok(target)
}

/// The package of `target`.
pub fn package(workspace: &Workspace, target: &Target) -> Result<Arc<dyn Package>> {
    workspace
        .session
        .packages()
        .iter()
        .find(|p| p.manifest().name == target.package)
        .cloned()
        .ok_or_else(|| Failure::source(format!("no package '{}'", target.package)))
}

pub fn write(
    workspace: &Workspace,
    prepared: &Prepared,
    args: &Args,
    output: &str,
    run: &Run,
) -> Result<Written> {
    if matches!(output, "json" | "ndjson" | "table" | "raw") {
        return Err(Failure::wrong(format!(
            "-o names a file or a sink; for the format {output} use -t {output}"
        )));
    }
    // What Ctrl-C leaves half written beside a file is removed.
    if !output.contains("://") {
        crate::writing(output.split('?').next().unwrap_or(output));
    }
    if matches!(args.format, Some(Format::Raw | Format::Table)) {
        return text_file(prepared, args, output, run);
    }
    let target = target(workspace, args, output)?;
    let package = package(workspace, &target)?;
    // A database is written a table at a time, which the report names.
    let table = (target.package == "sqlite")
        .then(|| target.options.text("table").map(str::to_string))
        .flatten();
    let mut writer = package
        .create(target.options)
        .map_err(|error| Failure::source(format!("-o {output}: {}", how(output, &error.0))))?;
    let mut noted = Noted {
        writer: writer.as_mut(),
        unsaid: false,
    };
    let mut written = prepared
        .write_in(&mut noted, run.clone())
        .map_err(|error| {
            let mut failure = Failure::from(error);
            failure.message = how(output, &failure.message);
            failure
        })?;
    if noted.unsaid {
        eprintln!("note: the result is null, so there are no rows");
    }
    if let Some(table) = table {
        written.to = written.to.map(|file| format!("{table} in {file}"));
    }
    Ok(written)
}

/// A writer, and whether what it wrote leaves unsaid that the result is null.
struct Noted<'a> {
    writer: &'a mut dyn Writer,
    unsaid: bool,
}

impl Writer for Noted<'_> {
    fn begin(&mut self, ty: &NqlType) -> nql::package::Result<()> {
        self.writer.begin(ty)
    }

    fn write(&mut self, rows: Vec<Value>) -> nql::package::Result<()> {
        self.writer.write(rows)
    }

    fn null(&mut self) -> nql::package::Result<bool> {
        let said = self.writer.null()?;
        self.unsaid = !said;
        Ok(said)
    }

    fn finish(&mut self) -> nql::package::Result<Written> {
        self.writer.finish()
    }

    fn abort(&mut self) {
        self.writer.abort();
    }
}

/// A writer's message, with what to write on the command line where that is
/// the remedy.
fn how(output: &str, message: &str) -> String {
    let joined = if output.contains('?') { '&' } else { '?' };
    if message.contains("missing field `table`") {
        return format!("say which table to write, as {output}{joined}table=NAME");
    }
    if message.contains("already exists") {
        // The database's own words after what was being written are its SQL.
        let writing = message.split(": ").next().unwrap_or(message);
        return format!(
            "{writing}: it is there already; say {output}{joined}mode=append or \
             {output}{joined}mode=replace"
        );
    }
    message.to_string()
}

/// `-t raw` or `-t table` into a file: the text that would be printed.
fn text_file(prepared: &Prepared, args: &Args, output: &str, run: &Run) -> Result<Written> {
    let format = args.format.expect("-t was given");
    let path = path_of(output);
    let failed = |e: std::io::Error| Failure::source(format!("writing {output}: {e}"));
    let (atomic, file) = AtomicFile::create(&path).map_err(failed)?;
    let mut out = BufWriter::new(file);
    output::lines(prepared, format, Paint(false), run, None, false, &mut out).map_err(
        |mut failure| {
            failure.message = failure.message.replace("standard output", output);
            failure
        },
    )?;
    out.flush().map_err(failed)?;
    drop(out);
    atomic.commit().map_err(failed)?;
    // What was written is not counted in rows.
    Ok(Written { rows: 0, to: None })
}
