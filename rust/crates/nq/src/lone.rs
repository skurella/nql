//! `nq FILE` and `nq .`: a location given alone is shown.

use std::path::Path;

use nql::package::files;

use crate::args::{self, Args, Command, InputArg};
use crate::failure::Result;
use crate::inputs;
use crate::workspace::{self, Workspace};

pub struct Lone {
    pub input: InputArg,
    /// A database, a repository or a directory, which is shown by what can be
    /// queried; anything else by what it holds.
    pub holds_tables: bool,
}

/// The location `query` is, where it is one and no query.
pub fn location(args: &Args, query: &str) -> Result<Option<Lone>> {
    if args.command != Command::Query || !args.inputs.is_empty() || args.file.is_some() {
        return Ok(None);
    }
    let base = inputs::split_query(query).map_or(query, |(base, _)| base);
    let session = workspace::session();
    let manifests = inputs::manifests(&session);
    let prefixed = manifests
        .iter()
        .any(|m| query.starts_with(&format!("{}:", m.name)));
    // A glob of files that a package's name says how to read is there too.
    let glob = files::is_glob(base)
        && session.package_of(base).is_ok()
        && files::find(base, "such", &[]).is_ok();
    let there = Path::new(query).exists() || Path::new(base).exists() || glob;
    let url = query.contains("://");
    if !there && !url && !prefixed {
        return Ok(None);
    }
    // A query that the configuration's names answer stays one.
    let mut alone = Workspace::new(args)?;
    alone.keep_stdin();
    if alone.prepare(query).is_ok() {
        return Ok(None);
    }
    let target = inputs::target(&session, None, query, &[])?;
    let tables = matches!(
        target.package.as_str(),
        "sqlite" | "postgres" | "git" | "fs"
    );
    Ok(Some(Lone {
        input: args::input(query.to_string()),
        holds_tables: tables || Path::new(base).is_dir() && target.package != "parquet",
    }))
}
