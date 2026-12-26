//! A repository through a session: what is pushed to it.

use std::process::Command;

use nql::package::prelude::*;
use nql::session::Session;

#[test]
fn a_slice_reads_as_many_commits() {
    let dir = std::env::temp_dir().join(format!("nql-git-session-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |arguments: &[&str]| {
        let status = Command::new("git")
            .args(["-c", "user.name=a", "-c", "user.email=a@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(arguments)
            .current_dir(&dir)
            .status()
            .unwrap();
        assert!(status.success(), "git {arguments:?}");
    };
    git(&["init", "-q"]);
    for n in 0..8 {
        git(&["commit", "-q", "--allow-empty", "-m", &format!("c{n}")]);
    }
    let mut session = Session::new().with(nql_git::package());
    session
        .open_location(None, &format!("git:{}", dir.display()), Options::new())
        .unwrap_or_else(|error| panic!("{error}"));
    for (query, pushed, count) in [
        ("commits[:5].summary", "skipping 0, at most 5", 5),
        ("commits[2:4].summary", "skipping 2, at most 2", 2),
    ] {
        let prepared = session.prepare(query).unwrap();
        assert!(
            prepared.explain().contains(pushed),
            "{}",
            prepared.explain()
        );
        let Value::List(rows) = prepared.run().unwrap() else {
            panic!("a list");
        };
        assert_eq!(rows.len(), count);
    }
    // A filter stays in the plan; the history is read a batch at a time and
    // no further than the slice needs.
    let prepared = session
        .prepare("commits[summary != \"c7\"][:1].summary")
        .unwrap();
    assert!(prepared.batches().streams());
    assert_eq!(
        prepared.run().unwrap(),
        Value::List(vec![Value::Text("c6".into())])
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
