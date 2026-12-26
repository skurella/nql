//! The types of the source, and which reader each link has.

use std::sync::Arc;

use nql::package::prelude::*;

use crate::readers::{Commits, PerKey, Table};
use crate::repo::Repo;

pub(crate) fn repository(repo: &Arc<Repo>) -> NqlType {
    let std = |name| primitive(&PrimitiveType::new(name));
    let (string, int, bytes, time) = (std("text"), std("int"), std("bytes"), std("timestamp"));
    let maybe = |ty: &NqlType| optional(ty.clone());
    let per_key = |table| PerKey::new(repo.clone(), table);

    let line = NqlType::structure(
        vec![field("number", int.clone()), field("text", string.clone())],
        false,
    );
    let file = record(
        "file",
        vec![
            field("path", string.clone()),
            field("name", string.clone()),
            field("extension", maybe(&string)),
            field("size", int.clone()),
            field("mode", string.clone()),
            field("kind", string.clone()),
            field("sha", string.clone()),
        ],
    );
    file.link(
        "text",
        maybe(&string),
        &["sha", "kind"],
        per_key(Table::Text),
    );
    file.link(
        "bytes",
        maybe(&bytes),
        &["sha", "kind"],
        per_key(Table::Bytes),
    );
    file.link("lines", list(line), &["sha", "kind"], per_key(Table::Lines));

    let change = record(
        "change",
        vec![
            field("commit_sha", string.clone()),
            field("path", string.clone()),
            field("old_path", maybe(&string)),
            field("status", string.clone()),
            field("added", maybe(&int)),
            field("deleted", maybe(&int)),
        ],
    );
    change.link(
        "file",
        optional(file.ty()),
        &["commit_sha", "path"],
        per_key(Table::ChangedFile),
    );

    let signature = NqlType::structure(
        vec![
            field("name", string.clone()),
            field("email", string.clone()),
            field("time", time),
        ],
        false,
    );
    let commit = record(
        "commit",
        vec![
            field("sha", string.clone()),
            field("short", string.clone()),
            field("summary", string.clone()),
            field("message", string.clone()),
            field("author", signature.clone()),
            field("committer", signature),
            field("parent_count", int),
        ],
    );
    commit.link(
        "parents",
        list(commit.ty()),
        &["sha"],
        per_key(Table::Parents),
    );
    commit.link(
        "files",
        list(file.ty()),
        &["sha"],
        per_key(Table::CommitFiles),
    );
    commit.link(
        "changes",
        list(change.ty()),
        &["sha"],
        per_key(Table::Changes),
    );

    let branch = record(
        "ref",
        vec![field("name", string.clone()), field("sha", string.clone())],
    );
    branch.link("commit", commit.ty(), &["sha"], per_key(Table::Commit));
    let tag = record(
        "tag",
        vec![
            field("name", string.clone()),
            field("sha", string.clone()),
            field("message", maybe(&string)),
        ],
    );
    // A tag may be of a tree or a blob.
    tag.link(
        "commit",
        optional(commit.ty()),
        &["sha"],
        per_key(Table::Commit),
    );

    let repository = record(
        "repository",
        vec![
            field("path", string.clone()),
            field("branch", maybe(&string)),
        ],
    );
    repository.link("head", optional(commit.ty()), &[], per_key(Table::Head));
    repository.link("commits", list(commit.ty()), &[], Commits(repo.clone()));
    repository.link("branches", list(branch.ty()), &[], per_key(Table::Branches));
    repository.link("tags", list(tag.ty()), &[], per_key(Table::Tags));
    repository.link("files", list(file.ty()), &[], per_key(Table::Files));
    repository.ty()
}
