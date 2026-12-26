//! What a view keeps over a log that only grows: the number of entries in its
//! tables and source rows stays where the query allows, however many rows come.

use nql::change::{apply, Entry, Held, Key, ListChange, Rows};
use nql::exec::Executor;
use nql::maintain::{approximately, Moves, SourceChange, View, ViewOptions};
use nql::plan::builder::Builder;
use nql::plan::catalog::SchemaCatalog;
use nql::stdlib::corpus::load_catalog_text;
use nql::types::value::Value;

/// A log of rows of an id, a level of three and a number.
fn catalog(rows: &str) -> SchemaCatalog {
    let field = |name: &str, ty: &str| {
        format!(r#"{{"name":"{name}","type":{{"kind":{{"primitive":"{ty}"}},"optional":false}}}}"#)
    };
    let fields = [
        field("id", "int"),
        field("level", "text"),
        field("ms", "int"),
    ];
    let fields = fields.join(",");
    let mut catalog = load_catalog_text(&format!(
        r#"[{{"name":"it","type":{{"kind":{{"list":{{"alignment":"it","item":
            {{"kind":{{"struct":[{fields}]}},"optional":false}}}}}},"optional":false}},
            "value":[{rows}]}}]"#
    ));
    catalog.set_input("it");
    catalog
}

fn row(id: i64) -> [Value; 3] {
    let level = ["info", "warn", "error"][(id % 3) as usize];
    [
        Value::Int(id),
        Value::Text(level.into()),
        Value::Int(id * 37 % 101),
    ]
}

/// Queries whose rows are taken as columns, with no walk.
const COLUMNS: &[&str] = &[
    "it",
    "it.{id, ms}",
    "it[level = \"error\"].{id, double: ms * 2}",
    "count(it)",
    "{n: count(it), s: sum(it.ms), lo: min(it.ms), hi: max(it.ms), m: avg(it.ms)}",
    "count(it[level = \"error\"])",
    "group(it, by: {level}).{level, n: count(value), t: sum(value.ms), m: max(value.ms)}",
    "group(it, by: {level}, into: {n: count(it), t: sum(ms)})",
    "group(it, by: {level}).{k: level, share: sum(value.ms) / count(value)}",
];

/// The entries kept after `rows` rows have come, `at_once` in each step. The
/// result is checked against the executor at the end.
fn kept(query: &str, rows: i64, at_once: i64) -> usize {
    let empty = catalog("");
    let ast = nql::syntax::parser::parse(query).expect("parses");
    let functions = nql::stdlib::function_catalog();
    let types = nql::stdlib::types::type_catalog();
    let built = Builder::new(&empty, &functions, &types)
        .build(&ast)
        .expect("builds");
    let options = ViewOptions {
        whole: false,
        moves: Some(Moves::Grows),
        every_node: false,
    };
    let mut view = View::new(&built.plan, built.root, &empty, options).expect("a view");
    if COLUMNS.contains(&query) {
        assert!(view.takes_columns(), "{query} takes no columns");
    }
    let source = view.sources().next().expect("a source").id;

    let start = vec![(
        source,
        SourceChange::Value(Held::List(Rows::from_keyed([]))),
    )];
    let mut result = Held::Value(Value::Null);
    let take = |result: &mut Held, view: &mut View, changes| {
        let given = view.step(changes).expect("a step");
        assert!(given.error.is_none());
        if let Some(change) = given.change {
            *result = apply(result, &change).expect("the change applies");
        }
    };
    take(&mut result, &mut view, start);
    let mut all = Vec::new();
    for first in (0..rows).step_by(at_once as usize) {
        let entries = (first..rows.min(first + at_once)).map(|id| {
            all.push(row(id));
            let value = row(id).map(Held::Value);
            let entry = Entry::Insert {
                place: None,
                value: Held::Struct(value.to_vec().into()),
            };
            (Key::index(id as usize), entry)
        });
        let change = ListChange::build(entries.collect()).expect("rows");
        let changes = vec![(source, SourceChange::Change(change))];
        take(&mut result, &mut view, changes);
    }

    let mut now = empty.clone();
    let ty = now.get_type("it").expect("the log").clone();
    let value = Value::List(
        all.into_iter()
            .map(|row| Value::Struct(row.into()))
            .collect(),
    );
    now.register("it", ty, value);
    let expected = Executor::new(&now)
        .execute(&built.plan, built.root)
        .expect("runs");
    assert!(
        approximately(&result.to_value(), &expected),
        "{query}: {:?} where {expected:?}",
        result.to_value()
    );
    if std::env::var("NQL_KEPT").is_ok() {
        for (node, entries, bytes) in view.kept() {
            println!(
                "{query}: {entries} entries, {bytes} bytes in {:?}",
                built.plan.kind(node)
            );
        }
    }
    view.kept().iter().map(|(_, entries, _)| entries).sum()
}

#[test]
fn filters_and_projections_keep_nothing() {
    for query in [
        "it",
        "it.{id, ms}",
        "it[level = \"error\"].{id, double: ms * 2}",
        "it[ms > 50][level != \"info\"].id",
        "it.ms",
        "union_all(it[ms > 50].id, it[ms <= 50].id)[:0]",
    ] {
        assert_eq!(kept(query, 3000, 7), 0, "{query}");
    }
}

#[test]
fn what_is_kept_does_not_grow_with_the_log() {
    for query in [
        "count(it)",
        "{n: count(it), s: sum(it.ms), lo: min(it.ms), hi: max(it.ms), m: avg(it.ms)}",
        "count(it[level = \"error\"])",
        "group(it, by: {level})",
        "group(it, by: {level}).{level, n: count(value), t: sum(value.ms), m: max(value.ms)}",
        "group(it, by: {level}, into: {n: count(it), t: sum(ms)})",
        "group(it, by: {level}).{k: level, share: sum(value.ms) / count(value)}",
        "it[:5].id",
        "it[-5:].{id, ms}",
        "it[ms > 50][:3].id",
        "distinct(it.level)",
        "union(it.level, it.level)",
        "count(distinct(it.ms))",
        "sort(it, by: {ms})[:3].id",
        "(sort(it, by: {ms: desc(ms)}).id)[:2]",
        "sort(it, by: {ms})",
        "group(it, by: {level}).{level, top: sort(value, by: {ms: desc(ms)})[:2].id}",
    ] {
        let few = kept(query, 600, 7);
        let many = kept(query, 6000, 7);
        assert_eq!(few, many, "{query}");
        assert!(many < 1000, "{query}: {many}");
    }
}

#[test]
fn what_is_given_whole_is_kept() {
    let query = "sort(it, by: {ms})[1:3].id";
    assert!(kept(query, 600, 7) >= 600, "{query}");
}

#[test]
fn batches_of_any_size_give_the_same() {
    // Each result is checked against the executor.
    for &query in COLUMNS {
        for (rows, at_once) in [(5, 1), (20, 2), (2500, 1000)] {
            kept(query, rows, at_once);
        }
    }
}

/// A first step that is given nothing reads what the source holds, also where
/// later rows are taken as columns.
#[test]
fn a_first_step_with_no_changes_reads_the_source() {
    let held = catalog(r#"{"id":1,"level":"info","ms":5},{"id":2,"level":"warn","ms":9}"#);
    let functions = nql::stdlib::function_catalog();
    let types = nql::stdlib::types::type_catalog();
    for query in COLUMNS {
        let ast = nql::syntax::parser::parse(query).expect("parses");
        let built = Builder::new(&held, &functions, &types)
            .build(&ast)
            .expect("builds");
        let options = ViewOptions {
            whole: false,
            moves: Some(Moves::Grows),
            every_node: false,
        };
        let mut view = View::new(&built.plan, built.root, &held, options).expect("a view");
        let given = view.step(Vec::new()).expect("the first step");
        let change = given.change.expect("the value");
        let result = apply(&Held::Value(Value::Null), &change).expect("the change applies");
        let expected = Executor::new(&held)
            .execute(&built.plan, built.root)
            .expect("runs");
        assert!(
            approximately(&result.to_value(), &expected),
            "{query}: {:?}",
            result.to_value()
        );
    }
}
