//! A filter of a match where few keys are shared by many rows: a single run
//! takes the pairs in runs, and a view reads and keeps only those within the
//! filter's bounds.

use nql::change::{Change, Key};
use nql::exec::Executor;
use nql::maintain::{Moves, SourceChange, View, ViewOptions};
use nql::optimize::matches;
use nql::package::prelude::*;
use nql::package::TableChange;
use nql::plan::builder::{Builder, Built};
use nql::plan::catalog::SchemaCatalog;
use nql::types::time::Timestamp;

fn time(secs: i64) -> Value {
    Value::Timestamp(Timestamp {
        secs: 1_700_000_000 + secs,
        nanos: 0,
    })
}

fn row(i: i64) -> Value {
    Value::Struct(vec![Value::Int(i), time(10 * i), Value::Int(i % 3)])
}

/// `orders` and `pays` of `n` rows, one each 10 s, of three keys.
fn catalog(n: i64) -> SchemaCatalog {
    let of = |name| field(name, primitive(&PrimitiveType::new("int")));
    let ts = field("ts", primitive(&PrimitiveType::new("timestamp")));
    let of = NqlType::structure(vec![of("id"), ts, of("k")], false);
    let mut catalog = SchemaCatalog::new();
    for name in ["orders", "pays"] {
        let rows = (0..n).map(row).collect();
        catalog.register(name, list(of.clone()), Value::List(rows));
    }
    catalog
}

fn built(catalog: &SchemaCatalog, query: &str) -> Built {
    let ast = nql::syntax::parser::parse(query).expect("parses");
    let functions = nql::stdlib::function_catalog();
    let types = nql::stdlib::types::type_catalog();
    Builder::new(catalog, &functions, &types)
        .build(&ast)
        .expect("builds")
}

const BOUNDED: &str = "orders.{id, t: ts, o: k, x: count(pays[k = o and ts < add_seconds(t, -60) \
                       and ts > add_seconds(t, -120)])}";

#[test]
fn a_run_in_parts_gives_what_the_whole_filter_does() {
    // 900 by 900 rows of three keys are 270,000 pairs: several runs.
    let catalog = catalog(900);
    for query in [
        BOUNDED,
        "orders.{id, o: k, x: pays[k = o and id != 5].id}",
        "orders.{id, o: k, x: count(pays[k = o and id > o])}",
        "orders.{id, o: k, i: id, x: count(pays[k = o and id != i and 10 // (id - i) > 0])}",
    ] {
        let built = built(&catalog, query);
        let plain = Executor::new(&catalog).execute(&built.plan, built.root);
        let matched = matches(&built.plan, built.root);
        let runs = Executor::new(&catalog).execute(&matched.plan, matched.root);
        assert_eq!(runs.is_ok(), plain.is_ok(), "{query}");
        assert_eq!(runs.ok(), plain.ok(), "{query}");
    }
}

/// The entries a view keeps once `n` rows of each log have come.
fn kept(n: i64) -> usize {
    let empty = catalog(0);
    let built = built(&empty, BOUNDED);
    let options = ViewOptions {
        whole: false,
        moves: Some(Moves::Grows),
        every_node: false,
    };
    let mut view = View::new(&built.plan, built.root, &empty, options).expect("a view");
    let sources: Vec<_> = view.sources().map(|s| s.id).collect();
    for first in (0..n).step_by(100) {
        let rows = (first..first + 100).map(|i| (Key::index(i as usize), row(i)));
        let rows: Vec<_> = rows.collect();
        let changes = sources.iter().map(|&source| {
            let append = TableChange::Append {
                part: 0,
                rows: rows.clone(),
            };
            (source, SourceChange::Table(append))
        });
        let given = view.step(changes.collect()).expect("a step");
        assert!(given.error.is_none());
        if first == 0 {
            assert!(matches!(given.change, Some(Change::Set(_))));
        }
    }
    view.kept().iter().map(|(_, entries, _)| entries).sum()
}

#[test]
fn a_bounded_match_keeps_entries_of_the_rows_not_of_their_pairs() {
    let (few, many) = (kept(500), kept(2000));
    // Four times the rows: the pairs of a key would be sixteen times as many.
    assert!(many < 5 * few, "{few} then {many}");
    assert!(many < 20 * 2000, "{many}");
}
