//! The readers: one streams the history, the other reads each key of a link.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use git2::{
    Blob, Commit, Delta, DiffFile, DiffOptions, ObjectType, Oid, Patch, Repository, Signature, Tree,
};
use nql::package::prelude::*;
use nql::package::{Limit, BATCH_ROWS};
use nql::types::time::Timestamp;

use crate::renames::{renames, Side};
use crate::repo::{fail, missing, present, text, Handle, Repo};

const SUBMODULE: i32 = 0o160000;

/// `value`'s result where the plan uses the field, else null.
fn used(request: &Request, field: &str, value: impl FnOnce() -> Value) -> Value {
    if request.uses(field) {
        value()
    } else {
        Value::Null
    }
}

fn cancelled(run: &Run) -> Result<()> {
    if run.is_cancelled() {
        return Err(PackageError::cancelled());
    }
    Ok(())
}

/// Only the fields used, and a limit where the reader streams.
fn accepts(request: &Request, limit: bool) -> Accept {
    let plain = request.by.is_empty()
        && request.filter.is_empty()
        && request.order.is_empty()
        && request.aggregate.is_none()
        && (limit || request.limit.is_none());
    if plain {
        Accept::Exactly
    } else {
        Accept::No
    }
}

// --- Commits -----------------------------------------------------------------

fn signature(signature: Signature<'_>) -> Value {
    Value::Struct(vec![
        text(signature.name_bytes()),
        text(signature.email_bytes()),
        Value::Timestamp(Timestamp {
            secs: signature.when().seconds(),
            nanos: 0,
        }),
    ])
}

fn commit_row(repo: &Repo, commit: &Commit<'_>, request: &Request) -> Result<Value> {
    let short = if request.uses("short") {
        text(&commit.as_object().short_id().map_err(fail)?)
    } else {
        Value::Null
    };
    Ok(Value::Struct(vec![
        used(request, "sha", || text(commit.id().to_string().as_bytes())),
        short,
        used(request, "summary", || {
            text(commit.summary_bytes().unwrap_or_default())
        }),
        used(request, "message", || text(commit.message_bytes())),
        used(request, "author", || signature(commit.author())),
        used(request, "committer", || signature(commit.committer())),
        used(request, "parent_count", || {
            Value::Int(repo.parent_count(commit) as i64)
        }),
    ]))
}

/// The history in `git log`'s default order: of the commits reached and not yet
/// given, the latest by commit time, of equals the first reached. libgit2's
/// sorted walks read the whole history first; this one reads as it goes.
struct Walk {
    repository: Handle,
    queue: BinaryHeap<(i64, Reverse<usize>, Oid)>,
    seen: HashSet<Oid>,
}

impl Walk {
    fn new(repository: Handle, start: Option<Oid>) -> Result<Walk> {
        let mut walk = Walk {
            repository,
            queue: BinaryHeap::new(),
            seen: HashSet::new(),
        };
        if let Some(start) = start {
            let time = walk
                .repository
                .find_commit(start)
                .map_err(fail)?
                .time()
                .seconds();
            walk.seen.insert(start);
            walk.queue.push((time, Reverse(0), start));
        }
        Ok(walk)
    }

    /// The next commit, its parents queued.
    fn step(&mut self) -> Result<Option<Oid>> {
        let Some((_, _, id)) = self.queue.pop() else {
            return Ok(None);
        };
        let commit = self.repository.find_commit(id).map_err(fail)?;
        for parent in self.repository.repo.parents(&commit)? {
            if self.seen.insert(parent.id()) {
                let order = Reverse(self.seen.len());
                self.queue
                    .push((parent.time().seconds(), order, parent.id()));
            }
        }
        Ok(Some(id))
    }
}

pub(crate) struct Commits(pub(crate) Arc<Repo>);

impl Reader for Commits {
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        if keys.is_empty() {
            return Ok(Batches::of_rows(Vec::new()));
        }
        let mut walk = Walk::new(self.0.handle()?, self.0.rev)?;
        let Limit { skip, take } = request.limit.unwrap_or(Limit {
            skip: 0,
            take: None,
        });
        let mut left = take.unwrap_or(u64::MAX);
        for _ in 0..skip {
            cancelled(run)?;
            if walk.step()?.is_none() {
                break;
            }
        }
        let (request, run) = (request.clone(), run.clone());
        Ok(Batches::from_rows(std::iter::from_fn(move || {
            if left == 0 {
                return None;
            }
            left -= 1;
            let row = cancelled(&run).and_then(|()| {
                let Some(id) = walk.step()? else {
                    return Ok(None);
                };
                let commit = walk.repository.find_commit(id).map_err(fail)?;
                commit_row(&walk.repository.repo, &commit, &request).map(Some)
            });
            row.transpose()
        })))
    }

    fn accept(&self, request: &Request) -> Accept {
        accepts(request, true)
    }

    fn describe(&self, request: &Request) -> String {
        let limit = match request.limit {
            Some(Limit {
                skip,
                take: Some(take),
            }) => format!(", skipping {skip}, at most {take}"),
            Some(Limit { skip, take: None }) => format!(", skipping {skip}"),
            None => String::new(),
        };
        format!("git log of {}{limit}", self.0.name)
    }
}

// --- Links -------------------------------------------------------------------

/// What a link reads for one key.
#[derive(Clone, Copy)]
pub(crate) enum Table {
    Head,
    Branches,
    Tags,
    /// The files of `rev`.
    Files,
    /// By a commit's sha.
    Commit,
    Parents,
    CommitFiles,
    Changes,
    /// By a commit's sha and a path.
    ChangedFile,
    /// By a blob's sha and the file's kind.
    Text,
    Bytes,
    Lines,
}

/// What one read keeps so as not to read an object twice.
#[derive(Default)]
struct Cache {
    sizes: HashMap<Oid, i64>,
}

fn key_oid(value: &Value) -> Result<Oid> {
    match value {
        Value::Text(sha) => Oid::from_str(sha).map_err(fail),
        other => Err(PackageError::new(format!("git: {other:?} is not a sha"))),
    }
}

/// The blob; None where the repository does not have it.
fn blob(repository: &Repository, id: Oid) -> Result<Option<Blob<'_>>> {
    present(repository.find_blob(id))
}

fn file_row(
    repository: &Repository,
    cache: &mut Cache,
    request: &Request,
    path: &str,
    id: Oid,
    mode: i32,
) -> Result<Value> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
            text(extension.as_bytes())
        }
        _ => Value::Null,
    };
    let kind = match mode {
        SUBMODULE => "submodule",
        0o120000 => "symlink",
        0o100755 => "executable",
        _ => "file",
    };
    let size = if !request.uses("size") {
        Value::Null
    } else if mode == SUBMODULE {
        Value::Int(0)
    } else if let Some(size) = cache.sizes.get(&id) {
        Value::Int(*size)
    } else {
        let odb = repository.odb().map_err(fail)?;
        if odb.exists(id) {
            let size = odb.read_header(id).map_err(fail)?.0 as i64;
            cache.sizes.insert(id, size);
            Value::Int(size)
        } else {
            missing(id)
        }
    };
    Ok(Value::Struct(vec![
        text(path.as_bytes()),
        text(name.as_bytes()),
        extension,
        size,
        used(request, "mode", || text(format!("{mode:06o}").as_bytes())),
        text(kind.as_bytes()),
        used(request, "sha", || text(id.to_string().as_bytes())),
    ]))
}

/// Every file under `tree`, in `git ls-tree -r`'s order.
fn files(
    repository: &Repository,
    cache: &mut Cache,
    request: &Request,
    tree: &Tree<'_>,
    directory: &str,
    rows: &mut Vec<Value>,
) -> Result<()> {
    for entry in tree.iter() {
        let path = format!("{directory}{}", String::from_utf8_lossy(entry.name_bytes()));
        if entry.kind() == Some(ObjectType::Tree) {
            let subtree = repository.find_tree(entry.id()).map_err(fail)?;
            let directory = format!("{path}/");
            files(repository, cache, request, &subtree, &directory, rows)?;
        } else {
            let row = file_row(
                repository,
                cache,
                request,
                &path,
                entry.id(),
                entry.filemode(),
            )?;
            rows.push(row);
        }
    }
    Ok(())
}

/// The entry at a path as rows give it, so with what was not UTF-8 replaced.
fn entry_at(repository: &Repository, tree: &Tree<'_>, path: &str) -> Result<Option<(Oid, i32)>> {
    let (name, rest) = match path.split_once('/') {
        Some((name, rest)) => (name, Some(rest)),
        None => (path, None),
    };
    let found = tree
        .iter()
        .find(|entry| String::from_utf8_lossy(entry.name_bytes()) == name)
        .map(|entry| (entry.id(), entry.filemode()));
    match (found, rest) {
        (Some((id, _)), Some(rest)) => {
            let subtree = repository.find_tree(id).map_err(fail)?;
            entry_at(repository, &subtree, rest)
        }
        (found, _) => Ok(found),
    }
}

fn side<'d>(file: DiffFile<'d>) -> Side<'d> {
    Side {
        path: file.path_bytes().unwrap_or_default(),
        id: file.id(),
        mode: u32::from(file.mode()),
    }
}

/// The changes of a commit against its first parent, renames found, by path.
fn changes(
    repo: &Repo,
    repository: &Repository,
    request: &Request,
    sha: &Value,
    rows: &mut Vec<Value>,
) -> Result<()> {
    let commit = repository.find_commit(key_oid(sha)?).map_err(fail)?;
    // None for a root, and where a shallow clone ends.
    let old = repo
        .first_parent(&commit)?
        .map(|parent| parent.tree())
        .transpose()
        .map_err(fail)?;
    let new = commit.tree().map_err(fail)?;
    let mut options = DiffOptions::new();
    options
        .include_typechange(true)
        .indent_heuristic(true)
        .context_lines(0);
    let diff = repository
        .diff_tree_to_tree(old.as_ref(), Some(&new), Some(&mut options))
        .map_err(fail)?;

    // The deleted and the added files, to pair as renames.
    let (mut deleted, mut added) = (Vec::new(), Vec::new());
    for delta in diff.deltas() {
        match delta.status() {
            Delta::Deleted => deleted.push(side(delta.old_file())),
            Delta::Added => added.push(side(delta.new_file())),
            _ => {}
        }
    }
    let from = match renames(repository, &deleted, &added)? {
        Ok(from) => from,
        // How many changes there are depends on what was renamed.
        Err(id) => {
            rows.push(missing(id));
            return Ok(());
        }
    };
    let mut renamed_from = HashMap::new();
    let mut moved = HashSet::new();
    for (to, from) in added.iter().zip(from) {
        if let Some(from) = from {
            renamed_from.insert(to.path, &deleted[from]);
            moved.insert(deleted[from].path);
        }
    }

    let count = request.uses("added") || request.uses("deleted");
    let odb = repository.odb().map_err(fail)?;
    let mut found = Vec::new();
    for (index, delta) in diff.deltas().enumerate() {
        let file = match delta.status() {
            Delta::Deleted => delta.old_file(),
            _ => delta.new_file(),
        };
        let path = file.path_bytes().unwrap_or_default();
        if delta.status() == Delta::Deleted && moved.contains(path) {
            continue;
        }
        let old = renamed_from.get(path);
        let status = match delta.status() {
            _ if old.is_some() => "renamed",
            Delta::Added => "added",
            Delta::Deleted => "deleted",
            Delta::Typechange => "type",
            _ => "modified",
        };
        // The two contents, where libgit2's own patch is of other ones: of a
        // rename it was not asked to find, and of a type change none at all.
        let contents = match old {
            Some(old) => Some((old.id, file.id())),
            None if delta.status() == Delta::Typechange => Some((delta.old_file().id(), file.id())),
            None => None,
        };
        // The contents a count would read that the clone does not have. A
        // submodule has none to have.
        let before = match old {
            Some(old) => (old.id, old.mode),
            None => (delta.old_file().id(), u32::from(delta.old_file().mode())),
        };
        let after = (delta.new_file().id(), u32::from(delta.new_file().mode()));
        let lost = [before, after]
            .into_iter()
            .find(|&(id, mode)| mode != SUBMODULE as u32 && !id.is_zero() && !odb.exists(id))
            .map(|(id, _)| id);
        let (added, deleted) = match (contents, lost) {
            _ if !count => (Value::Null, Value::Null),
            // The same object: nothing to compare.
            _ if before.0 == after.0 && (contents.is_some() || lost.is_some()) => {
                (Value::Int(0), Value::Int(0))
            }
            (_, Some(id)) => (missing(id), missing(id)),
            (None, None) => line_counts(Patch::from_diff(&diff, index).map_err(fail)?)?,
            (Some((before, after)), None) => {
                match (blob(repository, before)?, blob(repository, after)?) {
                    (Some(before), Some(after)) => {
                        let patch =
                            Patch::from_blobs(&before, None, &after, None, Some(&mut options))
                                .map_err(fail)?;
                        line_counts(Some(patch))?
                    }
                    // A submodule on one side.
                    _ => line_counts(Patch::from_diff(&diff, index).map_err(fail)?)?,
                }
            }
        };
        let row = Value::Struct(vec![
            sha.clone(),
            text(path),
            old.map_or(Value::Null, |old| text(old.path)),
            text(status.as_bytes()),
            added,
            deleted,
        ]);
        found.push((path, row));
    }
    found.sort_by(|a, b| a.0.cmp(b.0));
    rows.extend(found.into_iter().map(|(_, row)| row));
    Ok(())
}

/// The lines added and deleted; null for a binary file.
fn line_counts(patch: Option<Patch<'_>>) -> Result<(Value, Value)> {
    Ok(match patch {
        Some(patch) if patch.delta().flags().is_binary() => (Value::Null, Value::Null),
        Some(patch) => {
            let (_, added, deleted) = patch.line_stats().map_err(fail)?;
            (Value::Int(added as i64), Value::Int(deleted as i64))
        }
        None => (Value::Int(0), Value::Int(0)),
    })
}

/// The refs under `prefix`, by name, each with its name after it.
fn refs<'r>(
    repository: &'r Repository,
    prefix: &[u8],
) -> Result<Vec<(Vec<u8>, git2::Reference<'r>)>> {
    let mut found = Vec::new();
    for reference in repository.references().map_err(fail)? {
        let reference = reference.map_err(fail)?;
        if let Some(name) = reference.name_bytes().strip_prefix(prefix) {
            found.push((name.to_vec(), reference));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

impl Table {
    fn rows(
        self,
        repo: &Repo,
        repository: &Repository,
        cache: &mut Cache,
        key: &[Value],
        request: &Request,
    ) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        let find = |sha: &Value| repository.find_commit(key_oid(sha)?).map_err(fail);
        match self {
            Table::Head => {
                if let Some(head) = repo.head {
                    let commit = repository.find_commit(head).map_err(fail)?;
                    rows.push(commit_row(repo, &commit, request)?);
                }
            }
            Table::Branches => {
                for (name, reference) in refs(repository, b"refs/heads/")? {
                    let commit = reference.peel_to_commit().map_err(fail)?;
                    let sha = commit.id().to_string();
                    rows.push(Value::Struct(vec![text(&name), text(sha.as_bytes())]));
                }
            }
            Table::Tags => {
                for (name, reference) in refs(repository, b"refs/tags/")? {
                    let direct = reference.resolve().map_err(fail)?;
                    let id = direct.target().expect("a resolved ref has a target");
                    // Only an annotated tag is an object of its own.
                    let message = repository
                        .find_tag(id)
                        .ok()
                        .and_then(|tag| tag.message_bytes().map(text));
                    let target = reference.peel(ObjectType::Any).map_err(fail)?;
                    let target = match target.into_tag() {
                        Ok(tag) => tag.as_object().peel(ObjectType::Any).map_err(fail)?,
                        Err(object) => object,
                    };
                    rows.push(Value::Struct(vec![
                        text(&name),
                        text(target.id().to_string().as_bytes()),
                        message.unwrap_or(Value::Null),
                    ]));
                }
            }
            Table::Files => {
                if let Some(rev) = repo.rev {
                    let commit = repository.find_commit(rev).map_err(fail)?;
                    let tree = commit.tree().map_err(fail)?;
                    files(repository, cache, request, &tree, "", &mut rows)?;
                }
            }
            Table::Commit => {
                // Not there for a tag of a tree or a blob.
                if let Some(commit) = present(repository.find_commit(key_oid(&key[0])?))? {
                    rows.push(commit_row(repo, &commit, request)?);
                }
            }
            Table::Parents => {
                let commit = find(&key[0])?;
                for parent in repo.parents(&commit)? {
                    rows.push(commit_row(repo, &parent, request)?);
                }
            }
            Table::CommitFiles => {
                let tree = find(&key[0])?.tree().map_err(fail)?;
                files(repository, cache, request, &tree, "", &mut rows)?;
            }
            Table::Changes => changes(repo, repository, request, &key[0], &mut rows)?,
            Table::ChangedFile => {
                let tree = find(&key[0])?.tree().map_err(fail)?;
                let Value::Text(path) = &key[1] else {
                    return Err(PackageError::new("git: a path is not text"));
                };
                if let Some((id, mode)) = entry_at(repository, &tree, path)? {
                    rows.push(file_row(repository, cache, request, path, id, mode)?);
                }
            }
            Table::Text | Table::Bytes | Table::Lines => {
                // A submodule's sha is of a commit in another repository.
                if matches!(&key[1], Value::Text(kind) if &**kind == "submodule") {
                    return Ok(rows);
                }
                let id = key_oid(&key[0])?;
                match blob(repository, id)? {
                    Some(blob) => self.content(&blob, &mut rows),
                    None => rows.push(missing(id)),
                }
            }
        }
        Ok(rows)
    }

    /// The rows of a blob's `text`, `bytes` or `lines`.
    fn content(self, blob: &Blob<'_>, rows: &mut Vec<Value>) {
        if let Table::Bytes = self {
            rows.push(Value::Bytes(blob.content().into()));
            return;
        }
        let Ok(content) = std::str::from_utf8(blob.content()) else {
            return;
        };
        if let Table::Text = self {
            rows.push(Value::Text(content.into()));
            return;
        }
        rows.extend(content.lines().zip(1..).map(|(line, number)| {
            Value::Struct(vec![Value::Int(number), Value::Text(line.into())])
        }));
    }

    fn what(self) -> &'static str {
        match self {
            Table::Head => "HEAD",
            Table::Branches => "branches",
            Table::Tags => "tags",
            Table::Files => "files",
            Table::Commit => "commits by sha",
            Table::Parents => "parents",
            Table::CommitFiles => "files of commits",
            Table::Changes => "changes of commits",
            Table::ChangedFile => "changed files",
            Table::Text => "text of blobs",
            Table::Bytes => "bytes of blobs",
            Table::Lines => "lines of blobs",
        }
    }
}

pub(crate) struct PerKey {
    repo: Arc<Repo>,
    table: Table,
}

impl PerKey {
    pub(crate) fn new(repo: Arc<Repo>, table: Table) -> PerKey {
        PerKey { repo, table }
    }
}

impl Reader for PerKey {
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        let (repo, table) = (self.repo.clone(), self.table);
        let repository = repo.handle()?;
        let mut cache = Cache::default();
        let mut keys: VecDeque<(usize, Key)> = keys.iter().cloned().enumerate().collect();
        let (request, run) = (request.clone(), run.clone());
        // Keys are read as batches are asked for, whole keys to a batch.
        Ok(Batches::new(std::iter::from_fn(move || {
            let mut batch = Vec::new();
            while batch.len() < BATCH_ROWS {
                let Some((index, key)) = keys.pop_front() else {
                    break;
                };
                let rows = cancelled(&run)
                    .and_then(|()| table.rows(&repo, &repository, &mut cache, &key, &request));
                match rows {
                    Ok(rows) => batch.extend(rows.into_iter().map(|row| (index, row))),
                    Err(error) => {
                        keys.clear();
                        return Some(Err(error));
                    }
                }
            }
            if batch.is_empty() {
                None
            } else {
                Some(Ok(Batch::keyed(batch)))
            }
        })))
    }

    fn accept(&self, request: &Request) -> Accept {
        accepts(request, false)
    }

    fn describe(&self, _request: &Request) -> String {
        format!("git {} of {}", self.table.what(), self.repo.name)
    }
}
