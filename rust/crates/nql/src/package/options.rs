//! The options a source or a writer is opened with: from a configuration, a
//! location such as `postgres://…`, or the command line.

use std::collections::BTreeMap;

use serde::de::{DeserializeOwned, Deserializer};
use serde::Deserialize;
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

/// Reads an option that takes a list of names, also written as one text:
/// `key=id` in a location, or `a,b`. For `#[serde(deserialize_with)]`.
pub fn one_or_many<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Written {
        One(String),
        Many(Vec<String>),
    }
    Ok(match Written::deserialize(deserializer)? {
        Written::One(text) => text
            .split(',')
            .map(|name| name.trim().to_string())
            .collect(),
        Written::Many(names) => names,
    })
}

/// `text` with each `${NAME}` replaced by that environment variable, and
/// `${NAME:-other}` by `other` where it is not set. This is how a configuration
/// takes a password. Where the variable is the user, the password or a query
/// value of a URL written around it, it is percent-encoded, so that a `@` or a
/// `/` in it stays part of it.
pub fn expand_environment(text: &str) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find('}')
            .ok_or_else(|| PackageError(format!("'${{' without '}}' in {:?}", redact(text))))?;
        let (name, default) = match after[..end].split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (&after[..end], None),
        };
        let value = match (std::env::var(name), default) {
            (Ok(value), _) => value,
            (Err(_), Some(default)) => default.to_string(),
            (Err(_), None) => {
                return Err(PackageError(format!(
                    "environment variable {name} is not set"
                )))
            }
        };
        rest = &after[end + 1..];
        match inside_a_url(&out, rest) {
            true => percent_encode(&value, &mut out),
            false => out.push_str(&value),
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// Whether what stands between `before` and `after` is in a URL's user or
/// password, or a value of its query.
fn inside_a_url(before: &str, after: &str) -> bool {
    let Some((_, url)) = before.split_once("://") else {
        return false;
    };
    // Past the host: a query's value.
    if url.contains(['/', '?']) {
        return url.contains('?') && url.ends_with('=');
    }
    // The `@` that ends the user and password is still to come.
    let written = after.split(['/', '?']).next().unwrap_or("");
    let mut plain = String::new();
    let mut rest = written;
    while let Some((head, tail)) = rest.split_once("${") {
        plain.push_str(head);
        rest = tail.split_once('}').map_or("", |(_, tail)| tail);
    }
    plain.push_str(rest);
    plain.contains('@')
}

fn percent_encode(value: &str, out: &mut String) {
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
}

/// `text`, such as a message or a location, with the passwords of the URLs and
/// connection strings in it replaced by `***`. Use it wherever a location a
/// user wrote is shown.
pub fn redact(text: &str) -> String {
    let mut out = text.to_string();
    // `scheme://user:password@host`.
    let mut from = 0;
    while let Some(found) = out[from..].find("://") {
        let start = from + found + 3;
        let ends =
            |stop: fn(char) -> bool| out[start..].find(stop).map_or(out.len(), |i| start + i);
        // A password may hold anything but, here, a quote or a line's end; a
        // space only where no `@` comes before one.
        let word = ends(|c| c.is_whitespace() || c == '\'' || c == '"');
        let quoted = ends(|c| c == '\'' || c == '"' || c == '\n');
        let at = out[start..word]
            .rfind('@')
            .or_else(|| out[start..quoted].rfind('@'))
            .map(|at| start + at);
        if let Some(at) = at {
            if let Some(colon) = out[start..at].find(':') {
                let password = start + colon + 1..at;
                // `host:80/a@b` has no user.
                let port = out[password.clone()]
                    .split_once('/')
                    .is_some_and(|(first, _)| {
                        !first.is_empty() && first.bytes().all(|b| b.is_ascii_digit())
                    });
                if !port && !password.is_empty() {
                    out.replace_range(password, "***");
                }
            }
        }
        from = start;
    }
    // `?password=…` of a URL, and `password=…` of a connection string.
    if out.contains("://") || out.contains("host=") || out.contains("dbname=") {
        let mut from = 0;
        while let Some(found) = out[from..].find("password=") {
            let start = from + found + "password=".len();
            let end = out[start..]
                .find(|c: char| c.is_whitespace() || matches!(c, '&' | '\'' | '"'))
                .map_or(out.len(), |i| start + i);
            if end > start {
                out.replace_range(start..end, "***");
            }
            from = start;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_not_shown() {
        for (written, shown) in [
            ("postgres://u:pw@h/db", "postgres://u:***@h/db"),
            (
                "no package opens 'mysql://u:p@/#w@h/db'",
                "no package opens 'mysql://u:***@h/db'",
            ),
            (
                "a://h/db?password=x&sslmode=y",
                "a://h/db?password=***&sslmode=y",
            ),
            ("host=h password=x dbname=d", "host=h password=*** dbname=d"),
            ("postgres://u@h/db", "postgres://u@h/db"),
            ("http://h:80/a@b", "http://h:80/a@b"),
            ("t[password=\"x\"]", "t[password=\"x\"]"),
        ] {
            assert_eq!(redact(written), shown);
        }
    }

    #[test]
    fn variables_of_a_urls_user_and_password_are_encoded() {
        std::env::set_var("NQL_TEST_SECRET", "a@b/c#d");
        std::env::set_var("NQL_TEST_HOST", "h:5432");
        let expand = |text| expand_environment(text).unwrap();
        assert_eq!(
            expand(
                "postgres://u:${NQL_TEST_SECRET}@${NQL_TEST_HOST}/d?password=${NQL_TEST_SECRET}"
            ),
            "postgres://u:a%40b%2Fc%23d@h:5432/d?password=a%40b%2Fc%23d"
        );
        assert_eq!(
            expand("postgres://${NQL_TEST_HOST}/d"),
            "postgres://h:5432/d"
        );
        assert_eq!(expand("${NQL_TEST_SECRET}"), "a@b/c#d");
    }
}
