//! The opened repository: the commits it was opened at, and handles to read it.

use std::collections::HashSet;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use git2::{Commit, ErrorCode, Oid, Repository};
use nql::package::prelude::*;

/// `HEAD` and `rev` are resolved once, so that all reads see one snapshot.
pub(crate) struct Repo {
    git_dir: PathBuf,
    pub(crate) name: String,
    /// The commit of `rev`; None in a repository with no commits.
    pub(crate) rev: Option<Oid>,
    pub(crate) head: Option<Oid>,
    /// Where a shallow clone ends: `git` gives these no parents, even those it
    /// happens to have, and libgit2 leaves that to its caller.
    shallow: HashSet<Oid>,
    /// Handles between reads: a `Repository` is not `Sync`, and a kept one has
    /// its packs mapped and its objects cached.
    pool: Mutex<Vec<Repository>>,
}

pub(crate) fn fail(error: git2::Error) -> PackageError {
    PackageError::new(format!("git: {}", error.message()))
}

pub(crate) fn text(bytes: &[u8]) -> Value {
    Value::Text(String::from_utf8_lossy(bytes).into())
}

/// In place of what an object holds, where a clone that left it out (a partial
/// clone) does not have it.
pub(crate) fn missing(id: Oid) -> Value {
    Value::Error(format!("git: object {id} is missing from this clone").into())
}

/// The object, or None where it is not there, as past a shallow clone's end.
pub(crate) fn present<T>(found: std::result::Result<T, git2::Error>) -> Result<Option<T>> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(error) if matches!(error.code(), ErrorCode::NotFound | ErrorCode::UnbornBranch) => {
            Ok(None)
        }
        Err(error) => Err(fail(error)),
    }
}

impl Repo {
    /// The repository around `path`, and the value of its `repository` struct.
    pub(crate) fn open(path: &Path, rev: Option<&str>) -> Result<(Repo, Value)> {
        let repository = Repository::discover(path).map_err(fail)?;
        let head = present(repository.head())?
            .map(|head| head.peel_to_commit().map(|c| c.id()))
            .transpose()
            .map_err(fail)?;
        let rev = match rev {
            None | Some("HEAD") => head,
            Some(rev) => Some(
                repository
                    .revparse_single(rev)
                    .and_then(|object| object.peel_to_commit())
                    .map_err(|e| fail(e).while_(format!("rev '{rev}'")))?
                    .id(),
            ),
        };
        // Read from HEAD itself, so that an unborn branch has its name.
        let branch = repository
            .find_reference("HEAD")
            .map_err(fail)?
            .symbolic_target_bytes()
            .map_or(Value::Null, |target| {
                text(target.strip_prefix(b"refs/heads/").unwrap_or(target))
            });
        let directory = repository.workdir().unwrap_or(repository.path());
        // Without the trailing separator libgit2 gives.
        let directory: PathBuf = directory.components().collect();
        let name = directory.to_string_lossy().into_owned();
        let shallow = match std::fs::read_to_string(repository.commondir().join("shallow")) {
            Ok(list) => list.lines().filter_map(|sha| sha.parse().ok()).collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => HashSet::new(),
            Err(error) => return Err(error.into()),
        };
        let value = Value::Struct(vec![Value::Text(name.as_str().into()), branch]);
        let repo = Repo {
            git_dir: repository.path().to_path_buf(),
            name,
            rev,
            head,
            shallow,
            pool: Mutex::new(vec![repository]),
        };
        Ok((repo, value))
    }

    /// How many parents `git` gives the commit.
    pub(crate) fn parent_count(&self, commit: &Commit<'_>) -> usize {
        if self.shallow.contains(&commit.id()) {
            0
        } else {
            commit.parent_count()
        }
    }

    /// The commit's parents that are there, in order.
    pub(crate) fn parents<'r>(&self, commit: &Commit<'r>) -> Result<Vec<Commit<'r>>> {
        (0..self.parent_count(commit))
            .filter_map(|index| present(commit.parent(index)).transpose())
            .collect()
    }

    /// The first parent, if that one is there.
    pub(crate) fn first_parent<'r>(&self, commit: &Commit<'r>) -> Result<Option<Commit<'r>>> {
        if self.parent_count(commit) == 0 {
            return Ok(None);
        }
        present(commit.parent(0))
    }

    /// A handle for one read, returned to the pool when dropped.
    pub(crate) fn handle(self: &Arc<Repo>) -> Result<Handle> {
        let kept = self.pool.lock().expect("pool").pop();
        let repository = match kept {
            Some(repository) => repository,
            None => Repository::open(&self.git_dir).map_err(fail)?,
        };
        Ok(Handle {
            repository: Some(repository),
            repo: self.clone(),
        })
    }
}

pub(crate) struct Handle {
    repository: Option<Repository>,
    pub(crate) repo: Arc<Repo>,
}

impl Deref for Handle {
    type Target = Repository;

    fn deref(&self) -> &Repository {
        self.repository.as_ref().expect("held until dropped")
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if let (Some(repository), Ok(mut pool)) = (self.repository.take(), self.repo.pool.lock()) {
            pool.push(repository);
        }
    }
}
