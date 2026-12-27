//! `nq run`: the views of `nq.yaml` kept current, each on a thread of its own.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;

use nql::package::{expand_environment, Run};
use nql::session::Prepared;

use crate::args::Args;
use crate::config::{Config, Place};
use crate::failure::{Failure, Result};
use crate::inputs::Target;
use crate::keep::{say, Every, Keeper};
use crate::live;
use crate::places;
use crate::state;
use crate::workspace::Workspace;
use crate::write;

/// A view ready to be kept.
pub struct Job {
    /// A source it reads that cannot be read again: such a view is not
    /// started again.
    pub once_only: Option<String>,
    pub name: String,
    pub prepared: Prepared,
    pub keeper: Keeper,
    /// The file or table it is kept in, where it is one.
    pub at: Option<String>,
    pub final_rows: bool,
}

/// The place of `to`: a sink of that name, or a place as it is written.
pub fn target(workspace: &Workspace, key: &str, line: u64, to: &Place) -> Result<Target> {
    let config = workspace.config.as_ref().expect("views are configured");
    if let Place::Location(name) = to {
        if let Some(sink) = config.sinks.get(name) {
            return workspace.place(&format!("sinks.{name}"), sink.line, &sink.value);
        }
        // Standard output, as a log of changes.
        if expand_environment(name)? == "changes:-" {
            return workspace.place(key, line, &Place::Location("changes:".to_string()));
        }
    }
    workspace.place(key, line, to)
}

/// Where a view's state is: its own `state:`, or the file's; with the key and
/// line that say so.
pub fn state_of(config: &Config, name: &str) -> Option<(Place, String, u64)> {
    let entry = &config.views[name];
    let key = format!("views.{name}.state");
    match (&entry.value.state, &config.state) {
        (Some(place), _) => Some((place.clone(), key, entry.line)),
        (None, Some(all)) => Some((all.value.clone(), "state".to_string(), all.line)),
        (None, None) => None,
    }
}

/// A view's query: one of `queries`, or written with the view.
pub fn query_of(config: &Config, name: &str) -> Result<String> {
    let entry = &config.views[name];
    let written = entry.value.query.as_deref().unwrap_or(name);
    match config.queries.get(written) {
        Some(named) => Ok(named.value.clone()),
        None if entry.value.query.is_some() => Ok(written.to_string()),
        None => {
            let message = "no query of this name, and no 'query:'";
            Err(config.fail(entry.line, &format!("views.{name}"), message))
        }
    }
}

/// The views a command is about: those named, or all there are.
pub fn named(workspace: &Workspace, names: &[String]) -> Result<Vec<String>> {
    let views = workspace.config.as_ref().map(|config| &config.views);
    let Some(views) = views.filter(|views| !views.is_empty()) else {
        return Err(Failure::wrong(
            "no views: nq run keeps those of the views: section of nq.yaml",
        ));
    };
    let all: Vec<String> = views.keys().cloned().collect();
    if let Some(unknown) = names.iter().find(|name| !all.contains(name)) {
        return Err(Failure::wrong(format!(
            "no view '{unknown}'; the views are {}",
            all.join(", ")
        )));
    }
    Ok(match names.is_empty() {
        true => all,
        false => names.to_vec(),
    })
}

pub fn job(workspace: &mut Workspace, name: &str, rebuild: bool) -> Result<Job> {
    let config = workspace.config.as_ref().expect("views are configured");
    let entry = &config.views[name];
    let (line, key) = (entry.line, format!("views.{name}"));
    let to = entry.value.to.clone();
    let every = match &entry.value.every {
        Some(text) => Some(Every::parse(text).ok_or_else(|| {
            let message = format!("every: a time as 1s, or commit, not '{text}'");
            config.fail(line, &key, message)
        })?),
        None => None,
    };
    let (every, each_commit) = Every::split(every);
    let state = state_of(config, name);
    let query = query_of(config, name)?;
    let once_only = state::read_once(workspace, &query);
    let config = workspace.config.as_ref().expect("views are configured");
    let final_rows = config.views[name].value.final_rows;
    // A source that infers its type is read with the one the state began with.
    let types = match &state {
        Some((place, key, line)) if !rebuild && workspace.any_infers() => {
            state::types(workspace, place, key, *line, name)
        }
        _ => Vec::new(),
    };
    workspace.remember(types);
    let prepared = workspace.prepare(&query)?;
    // Refused before anything runs.
    if final_rows {
        prepared.check_final()?;
    }

    let target = target(workspace, &key, line, &to)?;
    let at = places::at(&target).and_then(|at| at.claim());
    let package = write::package(workspace, &target)?;
    let rows = final_rows || prepared.rows_only_come();
    let mut keeper =
        Keeper::new(package, target.options.clone(), every, rows).map_err(|mut failure| {
            failure.message = format!("to: {}", failure.message);
            failure
        })?;
    if let Some((place, key, line)) = state {
        if prepared.can_change() {
            keeper.state = Some(state::open(workspace, &place, &key, line, name)?);
            keeper.facts = state::source_facts(workspace, &query);
        }
    }
    make_directory(name, &target)?;
    (keeper.rebuild, keeper.each_commit) = (rebuild, each_commit);
    keeper.reader = Some(name.to_string());
    Ok(Job {
        once_only,
        name: name.to_string(),
        prepared,
        keeper,
        at,
        final_rows,
    })
}

/// The file a place is in, where it is one.
fn file_of(target: &Target) -> Option<&str> {
    let options = &target.options;
    let file = options.text("location").or_else(|| options.text("path"));
    let file = file.or_else(|| options.text("url"))?;
    let other = matches!(file, "" | "-" | "changes:" | "changes:-") || target.package == "kafka";
    (!other).then_some(file)
}

/// Makes the directory a view's file is to be in, saying so.
fn make_directory(view: &str, target: &Target) -> Result<()> {
    let Some(file) = file_of(target).filter(|file| !file.contains("://")) else {
        return Ok(());
    };
    let parent = Path::new(file).parent();
    let Some(directory) = parent.filter(|d| !d.as_os_str().is_empty()) else {
        return Ok(());
    };
    if directory.exists() {
        return Ok(());
    }
    let failed = |e| Failure::wrong(format!("to: {}: {e}", directory.display()));
    fs::create_dir_all(directory).map_err(failed)?;
    eprintln!("{view}: made the directory {}", directory.display());
    Ok(())
}

/// Notes what the view's place takes; an error where an earlier view took it.
fn claim(job: Job, claimed: &mut HashMap<String, String>) -> Result<Job> {
    let claims = job.keeper.claims().into_iter().chain(job.at.clone());
    for claim in claims {
        if let Some(other) = claimed.insert(claim.clone(), job.name.clone()) {
            return Err(Failure::wrong(format!(
                "views '{other}' and '{}' both take {claim}",
                job.name
            )));
        }
    }
    Ok(job)
}

/// What a server still keeps for readers that no view of `nq.yaml` is: a view
/// that was removed or renamed. `views` are all there are.
fn left_behind(views: &[String], jobs: &[Job]) -> Vec<String> {
    let logs: Vec<_> = jobs.iter().flat_map(|job| job.prepared.logs()).collect();
    let used: HashSet<String> = logs
        .iter()
        .flat_map(|log| views.iter().filter_map(|view| log.for_reader(view, true)))
        .filter_map(|log| log.holds())
        .collect();
    let mut said = HashSet::new();
    let mut lines = Vec::new();
    for log in &logs {
        // A server that cannot be asked fails the views themselves.
        for (name, drop) in log.left().unwrap_or_default() {
            if !used.contains(&name) && said.insert(name.clone()) {
                lines.push(format!(
                    "no view reads the slot '{name}', which keeps the server's changes: {drop}"
                ));
            }
        }
    }
    lines
}

/// Says why a view failed; its exit code.
pub fn report(name: &str, failure: &Failure) -> u8 {
    if !failure.message.is_empty() {
        say(format!("{name}: {}", failure.message));
    }
    failure.code
}

/// How long between two looks for what a view waits for.
const RETRY: Duration = Duration::from_millis(200);

/// What a source says where it is not there yet and may come: under `nq run`
/// its views wait for it.
const NOT_YET: &str = "no stream of changes there yet";

/// Prepares a view; None where it waits for a source, which is said the first
/// time.
fn ready(
    workspace: &mut Workspace,
    name: &str,
    args: &Args,
    claimed: &mut HashMap<String, String>,
    said: &mut HashSet<String>,
) -> Option<std::result::Result<Job, u8>> {
    let prepared = live::guarded(|| job(workspace, name, args.rebuild));
    match prepared.and_then(|job| claim(job, claimed)) {
        Ok(job) => Some(Ok(job)),
        Err(failure) if !args.once && failure.message.contains(NOT_YET) => {
            if said.insert(name.to_string()) {
                say(format!("{name}: waiting: {}", failure.message));
            }
            None
        }
        Err(failure) => Some(Err(report(name, &failure))),
    }
}

pub fn run(args: &Args) -> Result<()> {
    let mut workspace = Workspace::new(args)?;
    let names = named(&workspace, &args.views)?;
    let all_views = named(&workspace, &[])?;

    // Every view is prepared first; one that cannot be does not stop the rest.
    let mut jobs = Vec::new();
    let mut codes = Vec::new();
    let mut claimed = HashMap::new();
    let mut said = HashSet::new();
    let mut waiting = Vec::new();
    let loops = places::loops(&workspace, &all_views);
    for name in &names {
        live::cleared(&workspace, name);
        if let Some(why) = loops.get(name) {
            codes.push(report(name, &Failure::wrong(why.clone())));
            continue;
        }
        match ready(&mut workspace, name, args, &mut claimed, &mut said) {
            Some(Ok(job)) => jobs.push(job),
            Some(Err(code)) => codes.push(code),
            None => waiting.push(name.clone()),
        }
    }

    // Which readers are no view's is known only with every view prepared.
    if waiting.is_empty() {
        for line in left_behind(&all_views, &jobs) {
            say(line);
        }
    }

    // A view that starts again reads this, not the file as it has become.
    let config = workspace.config.clone();
    let cancel = Run::new();
    crate::interrupt_following(&cancel);
    thread::scope(|scope| {
        let mut threads = Vec::new();
        let start = |job: Job| {
            let cancel = cancel.clone();
            let name = job.name.clone();
            // Queries are run by recursion.
            let builder = thread::Builder::new()
                .name(format!("view {name}"))
                .stack_size(64 << 20);
            let config = config.clone();
            let spawned =
                builder.spawn_scoped(scope, move || live::live(args, config, job, &cancel));
            (name, spawned)
        };
        threads.extend(jobs.into_iter().map(start));

        // The views that wait start as what they read comes.
        while !waiting.is_empty() && !cancel.is_cancelled() {
            thread::sleep(RETRY);
            waiting.retain(|name| {
                match ready(&mut workspace, name, args, &mut claimed, &mut said) {
                    Some(Ok(job)) => threads.push(start(job)),
                    Some(Err(code)) => codes.push(code),
                    None => return true,
                }
                false
            });
        }

        for (name, spawned) in threads {
            let code = match spawned {
                Ok(thread) => thread.join().unwrap_or(crate::failure::RUNNING),
                Err(error) => report(&name, &Failure::source(error.to_string())),
            };
            codes.push(code);
        }
    });
    match codes.into_iter().find(|code| *code != 0) {
        Some(code) => Err(Failure {
            code,
            message: String::new(),
            cause: None,
        }),
        None => Ok(()),
    }
}
