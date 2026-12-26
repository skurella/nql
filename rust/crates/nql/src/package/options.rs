//! The options a source or a writer is opened with: from a configuration, a
//! location such as `postgres://…`, or the command line.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde_json::Value as Json;

use super::{PackageError, Result};

/// Options by name. `location` is the one a bare location gives:
/// `nq QUERY orders.parquet` opens `{location: "orders.parquet"}`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options(BTreeMap<String, Json>);

impl Options {
    pub fn new() -> Options {
        Options::default()
    }

    pub fn at(location: &str) -> Options {
        Options::new().with("location", location)
    }

    pub fn with(mut self, name: &str, value: impl Into<Json>) -> Options {
        self.0.insert(name.to_string(), value.into());
        self
    }

    pub fn get(&self, name: &str) -> Option<&Json> {
        self.0.get(name)
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.0.get(name).and_then(Json::as_str)
    }

    pub fn remove(&mut self, name: &str) -> Option<Json> {
        self.0.remove(name)
    }

    /// These options read into the package's own struct. Give it
    /// `#[serde(deny_unknown_fields)]`, so that a misspelled option is an error
    /// that names the ones there are.
    pub fn parse<T: DeserializeOwned>(self) -> Result<T> {
        serde_json::from_value(Json::Object(self.0.into_iter().collect()))
            .map_err(|error| PackageError(format!("options: {error}")))
    }
}

impl FromIterator<(String, Json)> for Options {
    fn from_iter<I: IntoIterator<Item = (String, Json)>>(options: I) -> Options {
        Options(options.into_iter().collect())
    }
}

/// `text` with each `${NAME}` replaced by that environment variable, and
/// `${NAME:-other}` by `other` where it is not set. This is how a configuration
/// takes a password.
pub fn expand_environment(text: &str) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find('}')
            .ok_or_else(|| PackageError(format!("'${{' without '}}' in {text:?}")))?;
        let (name, default) = match after[..end].split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (&after[..end], None),
        };
        match (std::env::var(name), default) {
            (Ok(value), _) => out.push_str(&value),
            (Err(_), Some(default)) => out.push_str(default),
            (Err(_), None) => {
                return Err(PackageError(format!(
                    "environment variable {name} is not set"
                )))
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}
