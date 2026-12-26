//! Where the views' states are: `state:` of `nq.yaml`, or `--state`.
//!
//! A directory holds an SQLite file for each view and a lock file that a second
//! process is refused by. In a database, each view has a table of its own, and
//! a second process is refused as of a kept table: by its commit number.

use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::path::Path;

use nql::package::{Context, Options, PackageError, Replicated, Request, Run, StateStore};
use nql::syntax::parser::parse;
use nql::types::value::Value;

use crate::config::Place;
use crate::failure::{Failure, Result};
use crate::inputs::Target;
use crate::refs::Refs;
use crate::workspace::Workspace;
use crate::write;

/// The state of one view, and what keeps another process from it.
pub struct State {
    pub store: Box<dyn StateStore>,
    pub lock: Option<File>,
}

/// Whether `location` is a database's rather than a directory.
fn database(location: &str) -> bool {
    let file = location.split_once('?').map_or(location, |(file, _)| file);
    let extension = Path::new(file).extension().and_then(|e| e.to_str());
    location.contains("://") || matches!(extension, Some("db" | "sqlite" | "sqlite3"))
}

/// The state of `view` in `place`; `key` and `line` say where that was written.
pub fn open(
    workspace: &Workspace,
    place: &Place,
    key: &str,
    line: u64,
    view: &str,
) -> Result<State> {
    let target = match place {
        Place::Location(location) if !database(location) => {
            let directory = match &workspace.config {
                Some(config) => config.resolve(location),
                None => location.clone(),
            };
            return in_directory(workspace, Path::new(&directory), view);
        }
        Place::Location(_) | Place::Options(_) if workspace.config.is_some() => {
            workspace.place(key, line, place)?
        }
        Place::Location(location) => {
            crate::inputs::target(&workspace.session, None, location, &[])?
        }
        Place::Options(_) => unreachable!("options come from a configuration"),
    };
    in_database(workspace, target, view)
}

fn in_directory(workspace: &Workspace, directory: &Path, view: &str) -> Result<State> {
    if view.contains(['/', '\\']) || view.starts_with('.') {
        return Err(Failure::wrong(format!(
            "'{view}' cannot name a file of a state"
        )));
    }
    let failed = |e: std::io::Error| Failure::source(format!("{}: {e}", directory.display()));
    fs::create_dir_all(directory).map_err(failed)?;
    let lock = File::create(directory.join(format!("{view}.lock"))).map_err(failed)?;
    if let Err(error) = lock.try_lock() {
        return Err(Failure::source(match error {
            fs::TryLockError::WouldBlock => format!(
                "another process keeps this view: its state in {} is locked",
                directory.display()
            ),
            fs::TryLockError::Error(error) => format!("{}: {error}", directory.display()),
        }));
    }
    let location = directory.join(format!("{view}.db")).display().to_string();
    let target = Target {
        package: "sqlite".to_string(),
        options: Options::at(&location).with("table", "state"),
    };
    let mut state = in_database(workspace, target, view)?;
    state.lock = Some(lock);
    Ok(state)
}

fn in_database(workspace: &Workspace, mut target: Target, view: &str) -> Result<State> {
    if target.options.text("table").is_none() {
        let table = format!("nq_state_{view}");
        target.options = target.options.with("table", table);
    }
    let package = write::package(workspace, &target)?;
    let replica = package.keep(target.options.clone())?;
    let table = target.options.remove("table");
    let table = table.and_then(|t| t.as_str().map(str::to_string));
    let table = table.ok_or_else(|| Failure::source("state: 'table' is a name"))?;
    let options = target.options;
    let read = move || rows(package.open(options.clone(), &Context::none())?, &table);
    Ok(State {
        store: Box::new(Replicated::new(replica, read)),
        lock: None,
    })
}

/// The rows of `table` of a database, the fields in the order a state has them.
fn rows(
    database: nql::package::Source,
    table: &str,
) -> std::result::Result<Vec<Value>, PackageError> {
    let missing = || PackageError(format!("no table '{table}' with a view's state"));
    let record = database.ty.kind.as_struct().ok_or_else(missing)?;
    let link = record.link(table).ok_or_else(missing)?;
    let fields = &nql::types::ty::struct_element(&link.ty).fields;
    let places = ["node", "key", "value"].map(|name| fields.iter().position(|f| f.name == name));
    let [Some(node), Some(key), Some(value)] = places else {
        return Err(missing());
    };
    let rows = link
        .reader
        .read(&[Vec::new()], &Request::default(), &Run::new())?
        .collect_rows()?;
    Ok(rows
        .into_iter()
        .map(|row| match row {
            Value::Struct(mut cells) => {
                let mut take = |at: usize| std::mem::replace(&mut cells[at], Value::Null);
                Value::Struct(vec![take(node), take(key), take(value)])
            }
            other => other,
        })
        .collect())
}

/// What `nq.yaml` says of the sources that `query` reads: what of them a state
/// belongs to. Empty without a configuration, where their readers say it.
pub fn source_facts(workspace: &Workspace, query: &str) -> Vec<(String, String)> {
    let Some(config) = &workspace.config else {
        return Vec::new();
    };
    let mut refs = Refs::default();
    let mut texts = vec![query.to_string()];
    let mut seen = HashSet::new();
    let mut facts = Vec::new();
    while let Some(text) = texts.pop() {
        if let Ok(ast) = parse(&text) {
            refs.add(&ast);
        }
        let new: Vec<String> = refs.names.difference(&seen).cloned().collect();
        for name in new {
            seen.insert(name.clone());
            if let Some(query) = config.queries.get(&name) {
                texts.push(query.value.clone());
            }
        }
    }
    for name in BTreeSet::from_iter(seen) {
        if let Some(source) = config.sources.get(&name) {
            let written = match &source.value {
                Place::Location(location) => location.clone(),
                Place::Options(options) => {
                    serde_json::to_string(options).expect("options as JSON")
                }
            };
            facts.push((format!("source '{name}'"), written));
        }
    }
    facts
}
