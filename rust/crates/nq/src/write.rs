//! `-o`: a result written to a location or a configured sink.

use nql::package::{Run, Written};
use nql::session::Prepared;

use crate::args::{Args, Format};
use crate::failure::{Failure, Result};
use crate::inputs::{self, option_value, Target};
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

fn target(workspace: &Workspace, args: &Args, output: &str) -> Result<Target> {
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
                    Format::Table | Format::Raw => {
                        return Err(Failure::wrong(
                            "-o writes files: -t with it is json, ndjson or csv",
                        ))
                    }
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
    // Followed, a result never ends: a topic shows each record as it is sent.
    if args.follow && target.package == "kafka" {
        target.options = target.options.with("atomic", false);
    }
    for (name, value) in &args.output_options {
        target.options = option_value(target.options, name, value);
    }
    Ok(target)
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
    let target = target(workspace, args, output)?;
    let package = workspace
        .session
        .packages()
        .iter()
        .find(|p| p.manifest().name == target.package)
        .ok_or_else(|| Failure::source(format!("no package '{}'", target.package)))?;
    let mut writer = package
        .create(target.options)
        .map_err(|error| Failure::source(format!("-o {output}: {}", error.0)))?;
    Ok(prepared.write_in(writer.as_mut(), run.clone())?)
}
