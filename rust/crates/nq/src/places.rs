//! Where a view's result is kept and what its query reads, compared by what
//! they are and not by how they are written: two names of one file, one table
//! in two cases, one server by two addresses.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Component, PathBuf};

use nql::package::{files, path_of, redact};
use nql::syntax::parser::parse;

use crate::config::{Config, Place};
use crate::inputs::Target;
use crate::refs::Refs;
use crate::views::{query_of, target};
use crate::workspace::Workspace;

/// What a source or a place is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum At {
    File(PathBuf),
    /// A table of a database; a database read as a source has no table.
    Table {
        database: String,
        table: Option<String>,
    },
    Topic(String),
}

/// The path a location names, whether or not the file is there yet: links and
/// `..` resolved as far as there is something to resolve.
pub fn canonical(written: &str) -> PathBuf {
    let path = path_of(written);
    let path = match path.is_relative() {
        true => std::env::current_dir().unwrap_or_default().join(path),
        false => path,
    };
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => continue,
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
        if let Ok(real) = fs::canonicalize(&out) {
            out = real;
        }
    }
    out
}

/// The server and database a Postgres location names, without who connects.
fn postgres(location: &str) -> String {
    let (mut host, mut port) = (String::new(), "5432".to_string());
    let (mut database, mut user) = (String::new(), String::new());
    let pairs: Vec<(&str, &str)> = match location.split_once("://") {
        Some((_, rest)) => {
            let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
            // A password may hold a slash, and ends at the last `@`.
            let (who, address) = address.rsplit_once('@').unwrap_or(("", address));
            user = who.split(':').next().unwrap_or_default().to_string();
            let (server, name) = address.split_once('/').unwrap_or((address, ""));
            database = name.to_string();
            match server.rsplit_once(':') {
                Some((name, number)) if number.bytes().all(|b| b.is_ascii_digit()) => {
                    (host, port) = (name.to_string(), number.to_string());
                }
                _ => host = server.to_string(),
            }
            query.split('&').filter_map(|p| p.split_once('=')).collect()
        }
        None => location
            .split_whitespace()
            .filter_map(|p| p.split_once('='))
            .collect(),
    };
    for (name, value) in pairs {
        match name {
            "host" => host = value.to_string(),
            "port" => port = value.to_string(),
            "dbname" => database = value.to_string(),
            "user" => user = value.to_string(),
            _ => {}
        }
    }
    let host = match &*host.to_ascii_lowercase() {
        "" | "127.0.0.1" | "[::1]" => "localhost".to_string(),
        other => other.to_string(),
    };
    if database.is_empty() {
        database = user;
    }
    format!("postgres://{host}:{port}/{database}")
}

/// What `target` is; None for a standard stream and what keeps nothing.
pub fn at(target: &Target) -> Option<At> {
    let options = &target.options;
    let location = ["location", "path", "url"]
        .iter()
        .find_map(|name| options.text(name));
    Some(match target.package.as_str() {
        "kafka" => {
            let written = location.unwrap_or_default();
            let written = written.strip_prefix("kafka://").unwrap_or(written);
            let (brokers, topic) = written.split_once('/').unwrap_or((written, ""));
            let brokers = options.text("brokers").unwrap_or(brokers);
            let topic = options.text("topic").unwrap_or(topic);
            let mut brokers: Vec<&str> = brokers.split(',').collect();
            brokers.sort_unstable();
            At::Topic(format!("{}/{topic}", brokers.join(",")))
        }
        "postgres" => {
            let schema = options.text("schema").unwrap_or("public");
            let database = format!("{} (schema {schema})", postgres(location?));
            let table = options.text("table").map(str::to_string);
            At::Table { database, table }
        }
        package => {
            let file = location?;
            if matches!(file, "" | "-" | "changes:" | "changes:-") {
                return None;
            }
            match package {
                // Table names are one whatever their case.
                "sqlite" => At::Table {
                    database: canonical(file).display().to_string(),
                    table: options.text("table").map(str::to_ascii_lowercase),
                },
                _ => At::File(canonical(file)),
            }
        }
    })
}

impl At {
    /// What two views cannot both be kept in.
    pub fn claim(&self) -> Option<String> {
        match self {
            At::File(path) => Some(path.display().to_string()),
            At::Table { database, table } => {
                let table = table.as_ref()?;
                Some(format!("the table {table} of {}", redact(database)))
            }
            // A topic says itself what it takes.
            At::Topic(_) => None,
        }
    }
}

/// Whether `name` is one the pattern of a glob gives.
fn matches(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some((b'*', rest)) => {
            let deep = rest.first() == Some(&b'*');
            let rest = &pattern[1 + usize::from(deep)..];
            let skipped = rest.strip_prefix(b"/").filter(|_| deep);
            if skipped.is_some_and(|rest| matches(rest, name)) {
                return true;
            }
            (0..=name.len())
                .take_while(|&i| deep || !name[..i].contains(&b'/'))
                .any(|i| matches(rest, &name[i..]))
        }
        Some((&first, rest)) => name
            .split_first()
            .is_some_and(|(&n, more)| (first == b'?' || first == n) && matches(rest, more)),
    }
}

/// One source a query reads.
struct Read {
    at: At,
    /// As it was written, for a directory or a glob.
    written: Option<String>,
}

/// What a query reads: its sources, and the names it mentions, among which are
/// the tables it reads of a database.
struct Reads {
    sources: Vec<Read>,
    words: HashSet<String>,
}

impl Reads {
    /// Whether what is kept at `place` is among what is read.
    fn read(&self, place: &At) -> bool {
        self.sources.iter().any(|source| match (place, &source.at) {
            (At::File(kept), At::File(read)) => {
                if kept == read {
                    return true;
                }
                let Some(written) = source.written.as_deref().filter(|w| files::is_many(w)) else {
                    return false;
                };
                let pattern = canonical(written);
                match path_of(written).is_dir() {
                    true => kept.parent() == Some(&pattern),
                    false => matches(
                        pattern.as_os_str().as_encoded_bytes(),
                        kept.as_os_str().as_encoded_bytes(),
                    ),
                }
            }
            (
                At::Table {
                    database,
                    table: Some(table),
                },
                At::Table {
                    database: read,
                    table: None,
                },
            ) => {
                let fold = !database.starts_with("postgres://");
                let named = |word: &String| match fold {
                    true => word.eq_ignore_ascii_case(table),
                    false => word == table,
                };
                database == read && self.words.iter().any(named)
            }
            (At::Topic(kept), At::Topic(read)) => kept == read,
            _ => false,
        })
    }
}

/// The names of `config`'s sources and tables that `query` leads to, through
/// named queries and links.
fn names(config: &Config, query: &str) -> Refs {
    let mut refs = Refs::default();
    let mut texts = vec![query.to_string()];
    let mut queries = BTreeSet::new();
    let mut links = BTreeSet::new();
    loop {
        while let Some(text) = texts.pop() {
            if let Ok(ast) = parse(&text) {
                refs.add(&ast);
            }
        }
        for (key, link) in &config.links {
            let name = key.rsplit_once('.').map_or(&**key, |(_, name)| name);
            if refs.mentions(name) && links.insert(key.clone()) {
                let mut parts = link.value.to.split('.').map(str::to_string);
                refs.names.extend(parts.next());
                refs.steps.extend(parts);
            }
        }
        let new = config
            .queries
            .iter()
            .filter(|(name, _)| refs.names.contains(*name) && queries.insert((*name).clone()));
        texts.extend(new.map(|(_, query)| query.value.clone()));
        if texts.is_empty() {
            return refs;
        }
    }
}

fn reads(workspace: &Workspace, query: &str) -> Reads {
    let config = workspace.config.as_ref().expect("views are configured");
    let refs = names(config, query);
    let sources = config
        .sources
        .iter()
        .filter(|(name, _)| refs.names.contains(*name))
        .filter_map(|(name, source)| {
            // One that cannot be told is refused when it is opened.
            let key = format!("sources.{name}");
            let target = workspace.place(&key, source.line, &source.value).ok()?;
            let written = ["location", "path"]
                .iter()
                .find_map(|name| target.options.text(name));
            Some(Read {
                written: written.map(str::to_string),
                at: at(&target)?,
            })
        })
        .collect();
    Reads {
        sources,
        words: refs.names.union(&refs.steps).cloned().collect(),
    }
}

/// The views that read what they are kept in, themselves or through the views
/// that read one another, each with what to say of it. A view may read
/// another's place.
pub fn loops(workspace: &Workspace, views: &[String]) -> BTreeMap<String, String> {
    let config = workspace.config.as_ref().expect("views are configured");
    let found: Vec<(&String, Option<At>, Reads)> = views
        .iter()
        .filter_map(|name| {
            let entry = &config.views[name];
            let key = format!("views.{name}");
            let to: &Place = &entry.value.to;
            let kept = target(workspace, &key, entry.line, to).ok()?;
            let query = query_of(config, name).ok()?;
            Some((name, at(&kept), reads(workspace, &query)))
        })
        .collect();
    let feeds = |from: usize, to: usize| {
        let place = found[from].1.as_ref();
        place.is_some_and(|place| found[to].2.read(place))
    };
    let mut loops = BTreeMap::new();
    for start in 0..found.len() {
        // The views that what this one is kept in leads to, with the one
        // before each.
        let mut before = vec![None; found.len()];
        let mut left = vec![start];
        while let Some(from) = left.pop() {
            for (to, before) in before.iter_mut().enumerate() {
                if before.is_none() && feeds(from, to) {
                    *before = Some(from);
                    left.push(to);
                }
            }
        }
        let Some(mut last) = before[start] else {
            continue;
        };
        let mut through = Vec::new();
        while last != start {
            through.push(format!("'{}'", found[last].0));
            last = before[last].expect("reached from the start");
        }
        let message = match through.is_empty() {
            true => "reads the place it is kept in".to_string(),
            false => {
                through.reverse();
                format!(
                    "reads the place it is kept in, through the views {}",
                    through.join(", ")
                )
            }
        };
        loops.insert(found[start].0.clone(), message);
    }
    loops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        let found = |p: &str, n: &str| matches(p.as_bytes(), n.as_bytes());
        assert!(found("/a/*.json", "/a/b.json"));
        assert!(!found("/a/*.json", "/a/b/c.json"));
        assert!(found("/a/**/*.json", "/a/b/c.json"));
        assert!(found("/a/**/*.json", "/a/c.json"));
        assert!(!found("/a/?.csv", "/a/bc.csv"));
    }

    #[test]
    fn servers_by_their_addresses() {
        let one = postgres("postgres://me:p/w@LocalHost/shop?sslmode=disable");
        assert_eq!(one, postgres("postgresql://you@127.0.0.1:5432/shop"));
        assert_eq!(one, postgres("host=localhost dbname=shop password=x"));
        assert_ne!(one, postgres("postgres://me@localhost:5433/shop"));
    }
}
