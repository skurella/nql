//! `nq run`: the views of `nq.yaml` kept current, each on a thread of its own.

use std::collections::{HashMap, HashSet};
use std::thread;

use nql::package::{expand_environment, Run};
use nql::session::Prepared;

use crate::args::Args;
use crate::config::Place;
use crate::failure::{Failure, Result};
use crate::inputs::Target;
use crate::keep::{keep, Every, Keeper};
use crate::state;
use crate::workspace::Workspace;
use crate::write;

/// A view ready to be kept.
struct Job {
    name: String,
    prepared: Prepared,
    keeper: Keeper,
}

/// The place of `to`: a sink of that name, or a place as it is written.
fn target(workspace: &Workspace, key: &str, line: u64, to: &Place) -> Result<Target> {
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

fn job(workspace: &mut Workspace, name: &str, rebuild: bool) -> Result<Job> {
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
    // Its own `state:`, or the file's.
    let state = match (&entry.value.state, &config.state) {
        (Some(place), _) => Some((place.clone(), format!("{key}.state"), line)),
        (None, Some(all)) => Some((all.value.clone(), "state".to_string(), all.line)),
        (None, None) => None,
    };

    // The query: one of `queries`, or written here.
    let written = entry.value.query.as_deref().unwrap_or(name);
    let query = match config.queries.get(written) {
        Some(named) => named.value.clone(),
        None if entry.value.query.is_some() => written.to_string(),
        None => {
            let message = "no query of this name, and no 'query:'";
            return Err(config.fail(line, &key, message));
        }
    };
    let prepared = workspace.prepare(&query)?;

    let target = target(workspace, &key, line, &to)?;
    let package = write::package(workspace, &target)?;
    let rows = prepared.rows_only_come();
    let mut keeper = Keeper::new(package, target.options, every, rows).map_err(|mut failure| {
        failure.message = format!("to: {}", failure.message);
        failure
    })?;
    if let Some((place, key, line)) = state {
        if prepared.can_change() {
            keeper.state = Some(state::open(workspace, &place, &key, line, name)?);
            keeper.facts = state::source_facts(workspace, &query);
        }
    }
    (keeper.rebuild, keeper.each_commit) = (rebuild, each_commit);
    keeper.reader = Some(name.to_string());
    Ok(Job {
        name: name.to_string(),
        prepared,
        keeper,
    })
}

/// Notes what the view's place takes; an error where an earlier view took it.
fn claim(job: Job, claimed: &mut HashMap<String, String>) -> Result<Job> {
    for claim in job.keeper.claims() {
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
fn report(name: &str, failure: &Failure) -> u8 {
    if !failure.message.is_empty() {
        eprintln!("{name}: {}", failure.message);
    }
    failure.code
}

pub fn run(args: &Args) -> Result<()> {
    let mut workspace = Workspace::new(args)?;
    let views = workspace.config.as_ref().map(|config| &config.views);
    let Some(views) = views.filter(|views| !views.is_empty()) else {
        return Err(Failure::wrong(
            "no views: nq run keeps those of the views: section of nq.yaml",
        ));
    };
    let all: Vec<String> = views.keys().cloned().collect();
    if let Some(unknown) = args.views.iter().find(|name| !all.contains(name)) {
        return Err(Failure::wrong(format!(
            "no view '{unknown}'; the views are {}",
            all.join(", ")
        )));
    }
    let all_views = all.clone();
    let names = if args.views.is_empty() {
        all
    } else {
        args.views.clone()
    };

    // Every view is prepared first; one that cannot be does not stop the rest.
    let mut jobs = Vec::new();
    let mut codes = Vec::new();
    let mut claimed = HashMap::new();
    for name in &names {
        match job(&mut workspace, name, args.rebuild).and_then(|job| claim(job, &mut claimed)) {
            Ok(job) => jobs.push(job),
            Err(failure) => codes.push(report(name, &failure)),
        }
    }

    for line in left_behind(&all_views, &jobs) {
        eprintln!("{line}");
    }

    let cancel = Run::new();
    crate::interrupt_following(&cancel);
    thread::scope(|scope| {
        let mut threads = Vec::new();
        for job in jobs {
            let (once, cancel) = (args.once, cancel.clone());
            let name = job.name.clone();
            // Queries are run by recursion.
            let builder = thread::Builder::new()
                .name(format!("view {name}"))
                .stack_size(64 << 20);
            let spawned = builder.spawn_scoped(scope, move || {
                let Job {
                    name,
                    prepared,
                    keeper,
                } = job;
                let kept = keep(&prepared, keeper, &cancel, once, Some(&name));
                kept.map_or_else(|failure| report(&name, &failure), |()| 0)
            });
            threads.push((name, spawned));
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
        }),
        None => Ok(()),
    }
}
