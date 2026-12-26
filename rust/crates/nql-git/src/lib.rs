//! A git repository as an NQL source: one struct, `repository`, whose tables
//! are links into the object database. Read only.

mod readers;
mod renames;
mod repo;
mod types;

use std::sync::Arc;

use nql::package::path_of;
use nql::package::prelude::*;
use serde::Deserialize;

use crate::repo::Repo;

pub fn package() -> Git {
    Git
}

pub struct Git;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GitOptions {
    location: Option<String>,
    path: Option<String>,
    rev: Option<String>,
}

impl Package for Git {
    fn manifest(&self) -> Manifest {
        Manifest::new("git", "A git repository: commits, refs and files")
            .schemes(&["git"])
            .option("location", "a directory in the repository, or git:DIR")
            .option("path", "the same as location")
            .option(
                "rev",
                "where commits and files are read from (default HEAD)",
            )
    }

    /// A directory that holds `.git`, or a bare repository.
    fn recognizes(&self, location: &str) -> bool {
        let directory = path_of(location);
        let bare = directory.join("HEAD").is_file() && directory.join("objects").is_dir();
        directory.join(".git").exists() || bare
    }

    fn open(&self, options: Options, _context: &Context) -> Result<Source> {
        let options: GitOptions = options.parse()?;
        let location = match (&options.location, &options.path) {
            (Some(location), None) => location.strip_prefix("git:").unwrap_or(location),
            (None, Some(path)) => path,
            (Some(_), Some(_)) => {
                return Err(PackageError::new("options: both 'location' and 'path'"))
            }
            (None, None) => return Err(PackageError::new("options: no 'location' or 'path'")),
        };
        let repo = Repo::open(&path_of(location), options.rev.as_deref())
            .map_err(|error| error.while_(format!("opening the git repository at {location}")))?;
        let ty = types::repository(&Arc::new(repo.0));
        Ok(Source::value(ty, repo.1))
    }
}
