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
            .map_err(|error| PackageError::new(format!("options: {error}")))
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
        let end = after.find('}').ok_or_else(|| {
            PackageError::new(format!("'${{' without '}}' in {:?}", redact(text)))
        })?;
        let (name, default) = match after[..end].split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (&after[..end], None),
        };
        let value = match (std::env::var(name), default) {
            (Ok(value), _) => value,
            (Err(_), Some(default)) => default.to_string(),
            (Err(_), None) => {
                return Err(PackageError::new(format!(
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

/// `text`, such as a message, a location or a source's options, with the
/// passwords of the URLs and connection strings in it and the values of the
/// options that hold secrets replaced by `***`. Use it wherever what a user
/// wrote is shown or kept.
pub fn redact(text: &str) -> String {
    redact_options(&redact_urls(text))
}

/// Whether an option of this name holds a password, a secret, a token or key
/// material.
fn holds_secret(name: &str) -> bool {
    const WITHIN: [&str; 5] = ["password", "passwd", "secret", "token", "jaas"];
    const KEYS: [&str; 10] = [
        "ssl.key.",
        "key.pem",
        "key_pem",
        "private_key",
        "private.key",
        "api_key",
        "api.key",
        "apikey",
        "access_key",
        "access.key",
    ];
    let name = name.to_ascii_lowercase();
    WITHIN.iter().chain(&KEYS).any(|part| name.contains(part))
}

/// The values of options that hold secrets: `"name":"value"` as JSON writes
/// them, `name=value` in a location and `name: value` as a configuration has
/// it. A `${NAME}` is no secret.
fn redact_options(text: &str) -> String {
    let in_location = ["://", "host=", "dbname="].iter().any(|m| text.contains(m));
    let is_name = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (at, sign) in text.match_indices([':', '=']) {
        if at < copied {
            continue;
        }
        // The name before the sign, which JSON has in quotes.
        let quoted = text[..at].ends_with('"');
        let end = if quoted { at - 1 } else { at };
        let start = text[..end].rfind(|c| !is_name(c)).map_or(0, |i| {
            i + text[i..].chars().next().map_or(1, char::len_utf8)
        });
        let name = &text[start..end];
        if !holds_secret(name) || (quoted && !text[..start].ends_with('"')) {
            continue;
        }
        // Elsewhere the two signs are a query's and a type's own.
        let line = &text[text[..start].rfind('\n').map_or(0, |i| i + 1)..];
        let line = &line[..line.find('\n').unwrap_or(line.len())];
        let indented = text[..start].rsplit('\n').next().is_some_and(|before| {
            before
                .chars()
                .all(|c| c.is_whitespace() || c.is_ascii_digit() || "|-│>".contains(c))
        });
        let dotted = name.contains('.');
        let written = match sign {
            "=" => in_location || dotted,
            _ => quoted || dotted || indented || line.contains("package:"),
        };
        if !written {
            continue;
        }
        let mut from = at + 1;
        from += text[from..].len() - text[from..].trim_start_matches(' ').len();
        let quote = text[from..]
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\''));
        let (from, length) = match quote {
            Some(quote) => {
                let inside = &text[from + 1..];
                let mut escaped = false;
                let end = inside.find(|c| {
                    let found = c == quote && !escaped;
                    escaped = c == '\\' && !escaped;
                    found
                });
                (from + 1, end.unwrap_or(inside.len()))
            }
            None => {
                let ends = |c: char| match sign {
                    "=" => c.is_whitespace() || "&'\",;)".contains(c),
                    _ => "\n,}'\"".contains(c),
                };
                let value = &text[from..];
                if value.starts_with(['{', '[']) && !value.starts_with("{$") {
                    continue;
                }
                (from, value.find(ends).unwrap_or(value.len()))
            }
        };
        let value = &text[from..from + length];
        if value.is_empty() || value.starts_with("${") || value == "***" {
            continue;
        }
        out.push_str(&text[copied..from]);
        out.push_str("***");
        copied = from + length;
    }
    out.push_str(&text[copied..]);
    out
}

fn redact_urls(text: &str) -> String {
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
            (
                r#"{"package":"kafka","config":{"sasl.username":"me","sasl.password":"hun\"t,2"}}"#,
                r#"{"package":"kafka","config":{"sasl.username":"me","sasl.password":"***"}}"#,
            ),
            (
                r#"{"client_secret":"x","key":["id"]}"#,
                r#"{"client_secret":"***","key":["id"]}"#,
            ),
            ("config 'ssl.key.pem': no", "config 'ssl.key.pem': no"),
            (
                "  8 |     password: hunter2\n  9 |",
                "  8 |     password: ***\n  9 |",
            ),
            (
                "config: {sasl.password: hunter2}",
                "config: {sasl.password: ***}",
            ),
            (
                "sasl.password=hunter2 and more",
                "sasl.password=*** and more",
            ),
            ("token: ${TOKEN}", "token: ${TOKEN}"),
            (
                "s3://b?access_key=AKIA&region=x",
                "s3://b?access_key=***&region=x",
            ),
            (
                "struct(id: int, password: text)",
                "struct(id: int, password: text)",
            ),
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
