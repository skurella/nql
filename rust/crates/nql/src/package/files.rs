//! The files a location names, for packages that read files.

use std::path::PathBuf;

use super::{path_of, PackageError, Result};

/// Whether `location` is read as a glob: nothing has this very name, and it has
/// a `*`, `?` or `[`.
pub fn is_glob(location: &str) -> bool {
    location.contains(['*', '?', '[']) && !path_of(location).exists()
}

/// Whether `location` names files rather than one: a directory or a glob. What
/// they hold is then one list, however many there are.
pub fn is_many(location: &str) -> bool {
    path_of(location).is_dir() || is_glob(location)
}

/// The files `location` names, `~` expanded: the file itself, there or not;
/// those of a directory that end in one of `extensions`, without the hidden
/// ones and those that start with `_`; or those a glob matches, which leaves out
/// hidden files as a shell does. In the order of their names. `kind` says in an
/// error what a directory has none of.
pub fn find(location: &str, kind: &str, extensions: &[&str]) -> Result<Vec<PathBuf>> {
    let path = path_of(location);
    let failed = |error: &dyn std::fmt::Display| PackageError::new(format!("{location}: {error}"));
    let mut files = Vec::new();
    if path.is_dir() {
        for entry in std::fs::read_dir(&path).map_err(|e| failed(&e))? {
            let file = entry.map_err(|e| failed(&e))?.path();
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let name = name.to_ascii_lowercase();
            let ours = extensions.iter().any(|extension| {
                let stem = name.strip_suffix(extension);
                stem.is_some_and(|stem| stem.ends_with('.'))
            });
            if ours && !name.starts_with(['.', '_']) && file.is_file() {
                files.push(file);
            }
        }
        if files.is_empty() {
            return Err(failed(&format!("no {kind} files")));
        }
    } else if is_glob(location) {
        let options = glob::MatchOptions {
            require_literal_leading_dot: true,
            ..glob::MatchOptions::new()
        };
        let pattern = path.to_string_lossy();
        for file in glob::glob_with(&pattern, options).map_err(|e| failed(&e))? {
            let file = file.map_err(|e| failed(&e))?;
            if file.is_file() {
                files.push(file);
            }
        }
        if files.is_empty() {
            return Err(failed(&"no file matches"));
        }
    } else {
        return Ok(vec![path]);
    }
    files.sort();
    Ok(files)
}
