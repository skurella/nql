//! A location as the user wrote it, made into a package and its options.

use std::path::Path;

use nql::package::{Facts, Manifest, Options};
use nql::session::Session;

use crate::args::is_name;
use crate::failure::{Failure, Result};

/// What to open: which package, with which options.
#[derive(Clone, Debug)]
pub struct Target {
    pub package: String,
    pub options: Options,
}

pub fn manifests(session: &Session) -> Vec<Manifest> {
    session.packages().iter().map(|p| p.manifest()).collect()
}

/// An option written as text: `true` and `false` are booleans, and the options
/// that count are numbers.
pub fn option_value(options: Options, name: &str, text: &str) -> Options {
    match text {
        "true" => options.with(name, true),
        "false" => options.with(name, false),
        _ => match text.parse::<u64>() {
            Ok(number) if matches!(name, "infer" | "row_group_rows") => options.with(name, number),
            _ => options.with(name, text),
        },
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The options a location's query string holds, and the location without
/// them. A URL keeps the parameters the package does not document, which are
/// the server's; a file's `?` is part of its name unless every name after it
/// is an option.
fn query_string(location: &str, manifest: &Manifest) -> Result<(String, Vec<(String, String)>)> {
    let Some((base, query)) = location.split_once('?') else {
        return Ok((location.to_string(), Vec::new()));
    };
    let url = location.contains("://");
    // Its own options, and the facts any source may be given.
    let documented = |name: &str| {
        let place = matches!(name, "location" | "path" | "url");
        let fact = Facts::NAMES.contains(&name);
        !place && (fact || manifest.options.iter().any(|o| o.name == name))
    };
    let mut taken = Vec::new();
    let mut kept = Vec::new();
    for part in query.split('&').filter(|p| !p.is_empty()) {
        match part.split_once('=') {
            Some((name, value)) if documented(name) => {
                taken.push((name.to_string(), percent_decode(value)))
            }
            _ => kept.push(part),
        }
    }
    if url {
        let location = match kept.is_empty() {
            true => base.to_string(),
            false => format!("{base}?{}", kept.join("&")),
        };
        return Ok((location, taken));
    }
    if kept.is_empty() {
        return Ok((base.to_string(), taken));
    }
    if Path::new(base).is_file() && !Path::new(location).exists() {
        let names: Vec<&str> = manifest
            .options
            .iter()
            .map(|o| o.name.as_str())
            .filter(|n| documented(n))
            .collect();
        return Err(Failure::source(format!(
            "package '{}' has no option '{}'; it has {}",
            manifest.name,
            kept[0].split('=').next().unwrap_or_default(),
            names.join(", ")
        )));
    }
    Ok((location.to_string(), Vec::new()))
}

/// `package:location` as its two parts.
fn prefixed<'a>(location: &'a str, manifests: &[Manifest]) -> Option<(String, &'a str)> {
    let (prefix, rest) = location.split_once(':')?;
    let named = manifests.iter().any(|m| m.name == prefix);
    (named && !rest.starts_with("//")).then(|| (prefix.to_string(), rest))
}

fn no_package(session: &Session, location: &str) -> Failure {
    let path = Path::new(location);
    let message = if location.contains("://") {
        let schemes: Vec<String> = manifests(session)
            .iter()
            .flat_map(|m| m.schemes.clone())
            .collect();
        format!(
            "no package opens '{location}'; the URL schemes are {}",
            schemes.join(", ")
        )
    } else if path.is_dir() {
        format!(
            "'{location}' is a directory with no .git: git:{location} reads a repository \
             around it, parquet:{location} its Parquet files"
        )
    } else if path.is_file() {
        format!(
            "no package opens '{location}' by its name; say how to read it, \
             as json:{location} or csv:{location}"
        )
    } else {
        format!("there is no file or directory '{location}'")
    };
    Failure::source(message)
}

/// The package and options of `location`; `package`, when a configuration
/// names it, wins.
pub fn target(
    session: &Session,
    package: Option<&str>,
    location: &str,
    extra: &[(String, String)],
) -> Result<Target> {
    let manifests = manifests(session);
    let (package, location) = match (package, prefixed(location, &manifests)) {
        (_, Some((prefix, rest))) if package.is_none_or(|p| p == prefix) => (Some(prefix), rest),
        _ => (package.map(str::to_string), location),
    };
    let package = match package {
        Some(package) => package,
        None => {
            let base = location.split_once('?').map_or(location, |(base, _)| base);
            let base = if location.contains("://") {
                location
            } else {
                base
            };
            if base == "-" {
                "json".to_string()
            } else {
                session
                    .package_of(base)
                    .or_else(|_| session.package_of(location))
                    .map_err(|_| no_package(session, location))?
            }
        }
    };
    let manifest = manifests
        .iter()
        .find(|m| m.name == package)
        .ok_or_else(|| {
            let names: Vec<&str> = manifests.iter().map(|m| m.name.as_str()).collect();
            Failure::source(format!(
                "no package '{package}'; the packages are {}",
                names.join(", ")
            ))
        })?;
    let (location, mut options) = query_string(location, manifest)?;
    options.extend(extra.iter().cloned());
    let options = options
        .iter()
        .fold(Options::at(&location), |all, (name, value)| {
            option_value(all, name, value)
        });
    Ok(Target { package, options })
}

/// A name made of `text`: its letters, digits and `_`.
fn identifier(text: &str) -> String {
    let mut name: String = text
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    if !is_name(&name) {
        name.insert(0, '_');
    }
    name
}

/// The name an unnamed input has: a file's stem, a directory's name, a
/// database's name.
pub fn stem(location: &str, manifests: &[Manifest]) -> String {
    let location = prefixed(location, manifests).map_or(location, |(_, rest)| rest);
    if location == "-" {
        return "stdin".to_string();
    }
    if let Some((_, rest)) = location.split_once("://") {
        let rest = rest.split('?').next().unwrap_or(rest);
        let last = rest.trim_end_matches('/').rsplit(['/', '@']).next();
        let last = last.unwrap_or(rest).split(':').next().unwrap_or(rest);
        return identifier(last);
    }
    let location = location.split('?').next().unwrap_or(location);
    let mut path = Path::new(location).to_path_buf();
    // `.` and `..` have the name of the directory they are.
    if path.file_name().is_none() || location == "." {
        path = path.canonicalize().unwrap_or(path);
    }
    let file = path
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or("input")
        .to_string();
    if path.is_dir() {
        return identifier(&file);
    }
    // All extensions a package knows come off: `app.ndjson.gz` is `app`.
    let lower = file.to_ascii_lowercase();
    let known = manifests
        .iter()
        .flat_map(|m| &m.extensions)
        .filter(|e| lower.ends_with(&format!(".{e}")))
        .map(|e| e.len() + 1)
        .max();
    let stem = match known {
        Some(length) => &file[..file.len() - length],
        None => Path::new(&file)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&file),
    };
    let stem = stem.trim_matches(['*', '?']);
    identifier(if stem.is_empty() { "input" } else { stem })
}
