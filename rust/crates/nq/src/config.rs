//! `nq.yaml`: named sources, types, links, queries and sinks.

use std::fmt;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::Deserialize;
use serde_saphyr::Spanned;

use crate::failure::{Failure, Result};

pub const FILE: &str = "nq.yaml";

/// A source or a sink: a location, or options by name.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Place {
    Location(String),
    Options(IndexMap<String, serde_json::Value>),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub to: String,
    pub on: IndexMap<String, String>,
    #[serde(default)]
    pub one: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    sources: Option<IndexMap<String, Spanned<Place>>>,
    #[serde(default)]
    types: Option<IndexMap<String, Spanned<String>>>,
    #[serde(default)]
    links: Option<IndexMap<String, Spanned<Link>>>,
    #[serde(default)]
    queries: Option<IndexMap<String, Spanned<String>>>,
    #[serde(default)]
    sinks: Option<IndexMap<String, Spanned<Place>>>,
}

/// One entry, with the line it is on.
#[derive(Debug)]
pub struct Entry<T> {
    pub line: u64,
    pub value: T,
}

#[derive(Debug, Default)]
pub struct Config {
    /// The directory its paths are relative to.
    pub directory: PathBuf,
    /// The file as messages name it.
    pub name: String,
    pub sources: IndexMap<String, Entry<Place>>,
    pub types: IndexMap<String, Entry<String>>,
    pub links: IndexMap<String, Entry<Link>>,
    pub queries: IndexMap<String, Entry<String>>,
    pub sinks: IndexMap<String, Entry<Place>>,
}

fn entries<T>(map: Option<IndexMap<String, Spanned<T>>>) -> IndexMap<String, Entry<T>> {
    map.unwrap_or_default()
        .into_iter()
        .map(|(key, spanned)| {
            let line = spanned.referenced.line();
            let value = spanned.value;
            (key, Entry { line, value })
        })
        .collect()
}

impl Config {
    /// `nq.yaml` in `from` or the nearest directory above it.
    pub fn discover(from: &Path) -> Option<PathBuf> {
        from.ancestors()
            .map(|directory| directory.join(FILE))
            .find(|file| file.is_file())
    }

    pub fn load(path: &Path, from: &Path) -> Result<Config> {
        // As a user would write it from where they are.
        let name = path
            .strip_prefix(from)
            .unwrap_or(path)
            .display()
            .to_string();
        let text = std::fs::read_to_string(path)
            .map_err(|error| Failure::source(format!("{name}: {error}")))?;
        let file: Option<File> = serde_saphyr::from_str(&text)
            .map_err(|error| Failure::source(format!("{name}: {error}")))?;
        let file = file.unwrap_or_default();
        let directory = path.parent().unwrap_or(Path::new("."));
        let directory = match directory.as_os_str().is_empty() {
            true => from.to_path_buf(),
            false => from.join(directory),
        };
        Ok(Config {
            directory,
            name,
            sources: entries(file.sources),
            types: entries(file.types),
            links: entries(file.links),
            queries: entries(file.queries),
            sinks: entries(file.sinks),
        })
    }

    /// A failure that says where in the file it is: `nq.yaml:4: sources.shop: …`.
    pub fn fail(&self, line: u64, key: &str, message: impl fmt::Display) -> Failure {
        Failure::source(format!("{}:{line}: {key}: {message}", self.name))
    }

    /// `location`, where it is a relative path, from the file's directory.
    pub fn resolve(&self, location: &str) -> String {
        if location == "-" || location.contains("://") || location.starts_with('~') {
            return location.to_string();
        }
        // After a `package:` prefix.
        let (prefix, path) = match location.split_once(':') {
            Some((prefix, path)) if prefix.len() > 1 && crate::args::is_name(prefix) => {
                (Some(prefix), path)
            }
            _ => (None, location),
        };
        let relative = Path::new(path).is_relative();
        if !relative {
            return location.to_string();
        }
        let joined: PathBuf = self.directory.join(path).components().collect();
        // Short, where the file is in the working directory.
        let here = std::env::current_dir().ok();
        let shown = here
            .and_then(|here| joined.strip_prefix(here).ok().map(Path::to_path_buf))
            .unwrap_or(joined);
        let mut shown = shown.display().to_string();
        if shown.is_empty() {
            shown = ".".to_string();
        }
        match prefix {
            Some(prefix) => format!("{prefix}:{shown}"),
            None => shown,
        }
    }
}
