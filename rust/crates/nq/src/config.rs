//! `nq.yaml`: named sources, types, links, queries and sinks.

use nql::syntax::names::quoted;
use std::fmt;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use nql::syntax::parser::parse;
use serde::de::value::MapAccessDeserializer;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_saphyr::Spanned;

use crate::failure::{Failure, Result};

pub const FILE: &str = "nq.yaml";

/// A source or a sink: a location, or options by name.
#[derive(Clone, Debug)]
pub enum Place {
    Location(String),
    Options(IndexMap<String, serde_json::Value>),
}

impl<'de> Deserialize<'de> for Place {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Place, D::Error> {
        struct Either;

        impl<'de> Visitor<'de> for Either {
            type Value = Place;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a location, or options by name such as {package: git, path: .}")
            }

            fn visit_str<E>(self, location: &str) -> std::result::Result<Place, E> {
                Ok(Place::Location(location.to_string()))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<Place, A::Error> {
                IndexMap::deserialize(MapAccessDeserializer::new(map)).map(Place::Options)
            }
        }

        deserializer.deserialize_any(Either)
    }
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub to: String,
    pub on: IndexMap<String, String>,
    #[serde(default)]
    pub one: bool,
    /// Whether it takes the place of a link the source declares.
    #[serde(default)]
    pub replace: bool,
}

/// What `nq run` keeps current, and where.
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct View {
    /// The name of a query, or a query; by default the query of the view's name.
    pub query: Option<String>,
    /// A location, options, or the name of a sink.
    pub to: Place,
    /// How often a file that is written whole is written again, and with a
    /// state the least time between two commits; `commit`: each commit of a
    /// source is passed on by itself.
    pub every: Option<String>,
    /// Each row once, when it can no longer change.
    #[serde(default, rename = "final")]
    pub final_rows: bool,
    /// Where a restart goes on from, in place of the file's `state:`.
    pub state: Option<Place>,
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
    #[serde(default)]
    views: Option<IndexMap<String, Spanned<View>>>,
    #[serde(default)]
    state: Option<Spanned<Place>>,
}

/// One entry, with the line it is on.
#[derive(Debug, Clone)]
pub struct Entry<T> {
    pub line: u64,
    pub value: T,
}

#[derive(Debug, Default, Clone)]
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
    pub views: IndexMap<String, Entry<View>>,
    /// Where the views' state is kept.
    pub state: Option<Entry<Place>>,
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

/// `nq.yaml:3: …` with the line, for a file that does not read.
fn unreadable(name: &str, text: &str, error: &serde_saphyr::Error) -> Failure {
    let shown = error.without_snippet().to_string();
    let Some(location) = error.location() else {
        return Failure::source(format!("{name}: {shown}"));
    };
    // The message says where itself, which the start of ours says.
    let place = format!("line {} column {}: ", location.line(), location.column());
    let shown = shown.trim_start_matches("error: ").replace(&place, "");
    let end = format!(" at line {}, column {}", location.line(), location.column());
    let shown = shown.replace(&end, "");
    let line = usize::try_from(location.line()).unwrap_or(0);
    let source = text.lines().nth(line.saturating_sub(1)).unwrap_or_default();
    Failure::source(format!(
        "{name}:{line}: {}\n\n{line} | {source}",
        shown.trim_end()
    ))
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
        let file: Option<File> =
            serde_saphyr::from_str(&text).map_err(|error| unreadable(&name, &text, &error))?;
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
            views: entries(file.views),
            state: file.state.map(|spanned| Entry {
                line: spanned.referenced.line(),
                value: spanned.value,
            }),
        })
    }

    /// Refuses names no query can write, and one name for two things.
    /// `standard` says whether a name is a type's already.
    pub fn check(&self, standard: impl Fn(&str) -> bool) -> Result<()> {
        let named = |section: &str, name: &str, line: u64, written: &str| {
            let text = written.replace("{}", &quoted(name));
            match parse(&text) {
                Ok(_) if !name.is_empty() && name != "it" => Ok(()),
                _ => Err(self.fail(
                    line,
                    &format!("{section}.{name}"),
                    format!("no query can write the name '{name}'"),
                )),
            }
        };
        for (name, entry) in &self.sources {
            named("sources", name, entry.line, "{}")?;
        }
        for (name, entry) in &self.queries {
            named("queries", name, entry.line, "{}")?;
            if let Some(source) = self.sources.get(name) {
                let message = format!(
                    "'{name}' is a source's name too, on line {}; a name is for one of them",
                    source.line
                );
                return Err(self.fail(entry.line, &format!("queries.{name}"), message));
            }
        }
        for (name, entry) in &self.types {
            named("types", name, entry.line, "{}")?;
            if standard(name) {
                let message = format!("'{name}' is a type's name already");
                return Err(self.fail(entry.line, &format!("types.{name}"), message));
            }
        }
        for (key, entry) in &self.links {
            // After a dot, so that a keyword is a name too.
            if let Some((_, name)) = key.rsplit_once('.') {
                named("links", name, entry.line, "x.{}")?;
            }
        }
        Ok(())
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
        // `changes:-` and `changes:` are standard input or output.
        let standard = prefix.is_some() && matches!(path, "" | "-");
        if standard || !Path::new(path).is_relative() {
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
