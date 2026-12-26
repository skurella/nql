//! This checkout, read and compared with `git`.

mod common;

use std::collections::HashSet;
use std::path::Path;

use common::*;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// Commits of every ref until there are `wanted`, each ref's log checked.
fn history(wanted: usize) -> Rows {
    let refs = git(root(), &["for-each-ref", "--format=%(refname)"]);
    let mut seen = HashSet::new();
    let mut all: Option<Rows> = None;
    for rev in std::iter::once("HEAD").chain(refs.lines()) {
        let commits = repository(root(), Some(rev)).flat("commits");
        if seen.len() < wanted {
            let new = commits.filter(|row| seen.insert(format!("{row:?}")));
            if new.len() > 0 {
                check_log(root(), rev, &commits);
                match &mut all {
                    Some(all) => all.rows.extend(new.rows),
                    None => all = Some(new),
                }
            }
        }
    }
    let mut all = all.expect("a commit");
    all.rows.truncate(wanted);
    all
}

#[test]
fn log_changes_and_files_are_gits() {
    let commits = history(400);
    check_changes(root(), &commits);
    check_files(root(), &commits);
}

#[test]
fn contents_and_refs_are_gits() {
    let repository = repository(root(), None);
    let files = repository.flat("files");
    check_contents(root(), &files);
    let format = "--format=%(refname:short) %(objectname)";
    let branches = repository.flat("branches");
    let found: Vec<String> = branches
        .texts("name")
        .iter()
        .zip(branches.texts("sha"))
        .map(|(name, sha)| format!("{name} {sha}"))
        .collect();
    let expected = git(root(), &["for-each-ref", format, "refs/heads"]);
    assert_eq!(found, expected.lines().collect::<Vec<_>>());
    assert_eq!(branches.flat("commit").texts("sha"), branches.texts("sha"));
    assert_eq!(
        repository.flat("head").texts("sha"),
        [git(root(), &["rev-parse", "HEAD"]).trim()]
    );
}
