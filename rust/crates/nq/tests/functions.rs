//! Every function `nq functions` lists says what it does, and its example runs.

use std::process::Command;

fn nq(arguments: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_nq"))
        .args(arguments)
        .args(["--no-config"])
        .output()
        .expect("nq runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    (output.status.success(), text)
}

#[test]
fn every_function_has_an_example_that_runs() {
    let session = nql::session::Session::new();
    let mut wrong = Vec::new();
    for (name, function) in &session.functions().functions {
        let Some(doc) = function.doc() else {
            wrong.push(format!("{name}: no doc"));
            continue;
        };
        let (ran, _) = nq(&[doc.example]);
        if !ran {
            wrong.push(format!("{name}: {} fails", doc.example));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
