//! `*` over a record keeps its links readable.

use std::sync::{Arc, Mutex};

use nql::exec::format_result_json;
use nql::package::prelude::*;
use nql::package::{primitive, Key};
use nql::session::Session;

use Value::Int;

fn int() -> NqlType {
    primitive(&PrimitiveType::new("int"))
}

/// The reports of each employee: 1 manages 2 and 3, 3 manages 4.
struct Reports(Arc<Mutex<Vec<(i64, i64)>>>);

impl Reader for Reports {
    fn read(&self, keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        let mut rows = Vec::new();
        for (i, key) in keys.iter().enumerate() {
            let [Int(manager)] = key[..] else {
                panic!("a key {key:?}");
            };
            for &(id, by) in self.0.lock().unwrap().iter() {
                if by == manager {
                    rows.push((i, Value::Struct(vec![Int(id)])));
                }
            }
        }
        Ok(Batches::keyed(rows))
    }

    fn describe(&self, _request: &Request) -> String {
        "reports".to_string()
    }
}

fn session() -> Session {
    let employee = record("employee", vec![field("id", int())]);
    let reports = Arc::new(Mutex::new(vec![(2, 1), (3, 1), (4, 3)]));
    employee.link("reports", list(employee.ty()), &["id"], Reports(reports));
    let ty = list(employee.ty());
    let mut session = Session::new();
    let rows = vec![Value::Struct(vec![Int(1)])];
    session.bind("employees", Source::value(ty, Value::List(rows)));
    session
}

fn run(query: &str) -> String {
    match session().prepare(query) {
        Err(error) => format!("error: {}", error.message),
        Ok(prepared) => {
            let value = prepared.run().expect("the query runs");
            let text = format_result_json(&value, prepared.ty());
            text.lines().map(str::trim_start).collect()
        }
    }
}

#[test]
fn a_struct_that_expands_a_record_reads_its_links() {
    for (query, expected) in [
        ("employees.{*, depth: 0}.(reports.id)", "[[2,3]]"),
        (
            "recurse(employees.{*, depth: 0}, e => e.reports.{*, depth: e.depth + 1})",
            r#"[{"depth": 0,"id": 1},{"depth": 1,"id": 2},{"depth": 1,"id": 3},{"depth": 2,"id": 4}]"#,
        ),
        // A field written with the link's name wins, and a key field written
        // over leaves the link out.
        ("employees.{*, reports: 0}.(reports)", "[0]"),
        (
            "employees.{id: 3, *}.(reports)",
            "error: name 'reports' not in scope",
        ),
        // Links are not in the output.
        ("employees.{*}", r#"[{"id": 1}]"#),
    ] {
        assert_eq!(run(query), expected, "{query}");
    }
}
