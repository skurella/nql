//! Where the views' states are: `state:` of `nq.yaml`, or `--state`.
//!
//! A directory holds an SQLite file for each view and a lock file that a second
//! process is refused by. In a database, each view has a table of its own, and
//! a second process is refused as of a kept table: by its commit number.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::path::Path;

use nql::maintain::Stored;
use nql::package::{Cause, Context, Options, PackageError, Replicated, Request, Run, StateStore};
use nql::session::saved_types;
use nql::syntax::parser::parse;
use nql::types::syntax::type_syntax;
use nql::types::value::Value;
use serde_json::Value as Json;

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

/// What is stored of a view's state.
pub struct Held {
    pub entries: Vec<Stored>,
    /// The size of its file, in a directory.
    pub file: Option<u64>,
}

/// Reads the state of `view` in `place` beside whoever keeps it; None: there is
/// none yet.
pub fn read(
    workspace: &Workspace,
    place: &Place,
    key: &str,
    line: u64,
    view: &str,
) -> Result<Option<Held>> {
    let mut file = None;
    if let Place::Location(location) = place {
        let resolved = match &workspace.config {
            Some(config) => config.resolve(location),
            None => location.clone(),
        };
        if !database(location) {
            let path = Path::new(&resolved).join(format!("{view}.db"));
            let Ok(found) = fs::metadata(&path) else {
                return Ok(None);
            };
            file = Some(found.len());
        }
    }
    let mut store = store(workspace, place, key, line, view, false)?.store;
    let entries = store.load()?;
    Ok((!entries.is_empty()).then_some(Held { entries, file }))
}

/// The types of the sources as the state of `view` remembers them; none where
/// there is no state, or it cannot be read now.
pub fn types(
    workspace: &Workspace,
    place: &Place,
    key: &str,
    line: u64,
    view: &str,
) -> Vec<(String, String)> {
    let held = read(workspace, place, key, line, view).ok().flatten();
    held.map_or_else(Vec::new, |held| saved_types(&held.entries))
}

/// The state of `view` in `place`; `key` and `line` say where that was written.
pub fn open(
    workspace: &Workspace,
    place: &Place,
    key: &str,
    line: u64,
    view: &str,
) -> Result<State> {
    store(workspace, place, key, line, view, true)
}

/// `open`; with `keep`, for the one process that keeps the view.
fn store(
    workspace: &Workspace,
    place: &Place,
    key: &str,
    line: u64,
    view: &str,
    keep: bool,
) -> Result<State> {
    let target = match place {
        Place::Location(location) if !database(location) => {
            let directory = match &workspace.config {
                Some(config) => config.resolve(location),
                None => location.clone(),
            };
            return in_directory(workspace, Path::new(&directory), view, keep);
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

fn in_directory(workspace: &Workspace, directory: &Path, view: &str, keep: bool) -> Result<State> {
    if view.contains(['/', '\\']) || view.starts_with('.') {
        return Err(Failure::wrong(format!(
            "'{view}' cannot name a file of a state"
        )));
    }
    let lock = keep.then(|| locked(directory, view)).transpose()?;
    let location = directory.join(format!("{view}.db")).display().to_string();
    let target = Target {
        package: "sqlite".to_string(),
        options: Options::at(&location).with("table", "state"),
    };
    let mut state = in_database(workspace, target, view)?;
    state.lock = lock;
    Ok(state)
}

/// The lock file of `view`, held: a second process is refused by it.
fn locked(directory: &Path, view: &str) -> Result<File> {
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
        })
        .because(Cause::Refused));
    }
    Ok(lock)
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
    let missing = || PackageError::new(format!("no table '{table}' with a view's state"));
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

/// What of the sources that `query` reads a state belongs to: what each was
/// opened from, and each link of `nq.yaml` that it may follow. Empty where
/// nothing was opened by a name, where the readers say it.
pub fn source_facts(workspace: &Workspace, query: &str) -> Vec<(String, String)> {
    let mut refs = Refs::default();
    let mut texts = vec![query.to_string()];
    let mut seen = HashSet::new();
    let mut followed = BTreeSet::new();
    let mut facts = Vec::new();
    while let Some(text) = texts.pop() {
        if let Ok(ast) = parse(&text) {
            refs.add(&ast);
        }

        // A link whose name is read may be followed, to what it leads to.
        let links = workspace.config.iter().flat_map(|config| &config.links);
        let mut targets = Vec::new();
        for (key, link) in links {
            let name = key.rsplit_once('.').map_or(key.as_str(), |(_, name)| name);
            if !refs.mentions(name) || !followed.insert(key.clone()) {
                continue;
            }
            let link = &link.value;
            let on = link.on.iter().map(|(own, other)| format!("{own}={other}"));
            let mut on: Vec<String> = on.collect();
            on.sort();
            let fact = format!(
                "to {} on {}, one: {}, replace: {}",
                link.to,
                on.join(","),
                link.one,
                link.replace
            );
            facts.push((format!("link '{key}'"), fact));
            targets.push(link.to.clone());
        }

        // The names read, and what named queries among them read.
        let targets = targets.iter().map(|to| to.split('.').next().unwrap_or(to));
        let targets = targets.map(str::to_string);
        let names: Vec<String> = refs.names.iter().cloned().chain(targets).collect();
        for name in names {
            if !seen.insert(name.clone()) {
                continue;
            }
            let queries = workspace.config.as_ref().map(|config| &config.queries);
            if let Some(query) = queries.and_then(|queries| queries.get(&name)) {
                texts.push(query.value.clone());
            }
        }
    }

    for name in BTreeSet::from_iter(seen) {
        if let Some(target) = workspace.targets.get(&name) {
            facts.push((format!("source '{name}'"), written(workspace, target)));
        }
    }
    facts.sort();
    facts
}

/// A source's package and options, written one way however they were: by name,
/// paths whole, a type as the session writes it.
fn written(workspace: &Workspace, target: &Target) -> String {
    let options = target.options.clone().parse::<BTreeMap<String, Json>>();
    let mut options = options.expect("options are a map");
    for (name, value) in &mut options {
        let Some(text) = value.as_str() else {
            continue;
        };
        let text = match name.as_str() {
            "location" | "path" | "late" => whole_path(text),
            "type" => match workspace.session.parse_type(text) {
                Ok(ty) => type_syntax(&ty),
                Err(_) => text.to_string(),
            },
            _ => continue,
        };
        *value = Json::String(text);
    }
    let options = serde_json::to_string(&options).expect("options as JSON");
    format!("{} {options}", target.package)
}

/// `location`, where it is a path, from the root.
fn whole_path(location: &str) -> String {
    if location == "-" || location.contains("://") || location.starts_with('~') {
        return location.to_string();
    }
    // After a `package:` prefix.
    let (prefix, path) = match location.split_once(':') {
        Some((prefix, path)) if prefix.len() > 1 && crate::args::is_name(prefix) => {
            (format!("{prefix}:"), path)
        }
        _ => (String::new(), location),
    };
    if matches!(path, "" | "-") {
        return location.to_string();
    }
    let whole = std::fs::canonicalize(path).or_else(|_| std::path::absolute(path));
    match whole {
        Ok(whole) => format!("{prefix}{}", whole.display()),
        Err(_) => location.to_string(),
    }
}
