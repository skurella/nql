//! A view follows sources that change in different ways at once (see
//! `mixing`), over queries picked by hand and generated ones; and the cases
//! that once failed.
//!
//! `NQL_SEEDS`, `NQL_FROM`, `NQL_GEN`, `NQL_GEN_SEED` and `NQL_QUERY` widen or
//! narrow a run.

mod mixing;

use std::panic::{catch_unwind, AssertUnwindSafe};

use mixing::generate::generated;
use mixing::list::{check_current, MIXED};
use mixing::*;
use nql::change::{apply, Held, Key as Id};
use nql::maintain::{Finality, Growth, Passed, SourceChange, SourceId, View, ViewOptions};
use nql::package::prelude::*;

#[test]
fn listed_queries() {
    check_current(&MIXED.iter().map(|q| q.to_string()).collect::<Vec<_>>(), 15);
}

#[test]
fn generated_queries() {
    check_current(&generated(400, false), 6);
}

#[test]
fn generated_queries_taken_as_columns() {
    check_current(&generated(400, true), 6);
}

/// A row of the time `secs` with an id and a `v`.
fn plain(id: i64, secs: i64, v: i64) -> Value {
    Value::Struct(vec![
        Value::Int(id),
        Value::Timestamp(at(secs)),
        Value::Int(v),
        Value::Null,
        // The same number, with a digit more where the id is odd.
        decimal(
            if id % 2 == 1 {
                10 * v as i128
            } else {
                v as i128
            },
            (id % 2) as u32,
        ),
        Value::Float(v as f64),
        Value::Text("x".into()),
        Value::List(vec![Value::Int(v)]),
    ])
}

// --- By hand -----------------------------------------------------------------

/// One step's rows of `a`: (partition, id, time, v, d).
type Rows_<'t> = &'t [(usize, i64, i64, i64, (i128, u32))];

/// `query` over `a`, of so many partitions, compared after each step; `load`:
/// made anew from its save after each.
fn step_by_step(
    query: &str,
    parts: i64,
    load: bool,
    steps: &[Rows_],
) -> std::result::Result<(), String> {
    stepped(query, parts, (load, false), steps)
}

/// And `whole`: the view is asked for its whole value too.
fn stepped(
    query: &str,
    parts: i64,
    (load, whole): (bool, bool),
    steps: &[Rows_],
) -> std::result::Result<(), String> {
    let mut world = World::new(&[
        ("a", SourceKind::Log { parts, late: 1000 }),
        ("s", SourceKind::Still),
    ]);
    let built = world.build(query)?;
    let options = ViewOptions {
        whole,
        moves: None,
        every_node: false,
    };
    let new = |world: &World| View::new(&built.plan, built.root, &world.catalog, options).unwrap();
    let mut view = new(&world);
    view.note_changes();
    let source = view.sources().find(|s| name_of(s) == "a").unwrap().id;
    let mut saved = Saved::new();
    let mut result = Held::Value(Value::Null);
    for (step, rows) in steps.iter().enumerate() {
        let sent = rows.iter().map(|&(part, id, secs, v, d)| {
            let Value::Struct(mut fields) = plain(id, secs, v) else {
                unreachable!()
            };
            fields[4] = decimal(d.0, d.1);
            (part, Value::Struct(fields))
        });
        let mut changes = world.holds[0].append(sent.collect());
        if step == 0 && changes.is_empty() {
            changes.push(TableChange::Append {
                part: 0,
                rows: Vec::new(),
            });
        }
        let changes = changes
            .into_iter()
            .map(|c| (source, SourceChange::Table(c)))
            .collect();
        let took = catch_unwind(AssertUnwindSafe(|| view.step(changes)));
        let given = took.map_err(|panic| {
            let text = panic.downcast_ref::<String>().cloned();
            let text = text.or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
            format!("step {step} panics: {}", text.unwrap_or_default())
        })?;
        let given = given.map_err(|e| e.0)?;
        if let Some(change) = &given.change {
            result = apply(&result, change).map_err(|e| e.to_string())?;
        }
        let single = world.single(&built);
        let fine = match (&single, &given.error) {
            (Ok(single), None) => same(&result.to_value(), single),
            (Err(_), Some(_)) => true,
            _ => false,
        };
        if !fine {
            return Err(format!(
                "step {step}: view {} {:?}, single {:?}",
                shown(&result.to_value()),
                given.error,
                single.map(|v| shown(&v))
            ));
        }
        if load {
            save(&mut saved, view.changes());
            view = new(&world);
            view.load(stored(&saved)).unwrap();
            view.note_changes();
        }
    }
    Ok(())
}

const ONE: (i128, u32) = (1, 0);

#[test]
fn a_batch_of_two_partitions_out_of_order() {
    let steps: &[Rows_] = &[&[
        (1, 1, 0, 7, (10, 1)),
        (0, 2, 0, 8, ONE),
        (0, 3, 0, 7, (100, 2)),
    ]];
    let took = step_by_step("group(a, by: {v}).{v, n: count(value)}", 2, false, steps);
    assert_eq!(took, Ok(()));
    let took = step_by_step("group(a, by: {d}).{d, n: count(value)}", 2, false, steps);
    assert_eq!(took, Ok(()));
}

#[test]
fn rows_after_a_single_one_that_is_an_error() {
    let steps: &[Rows_] = &[
        &[(0, 1, 0, 1, ONE), (0, 2, 0, 2, ONE)],
        &[(0, 3, 0, 0, ONE)],
        &[(0, 4, 0, 1, ONE), (0, 5, 0, 2, ONE)],
    ];
    for query in ["a[10 // v != 3].id", "sum(a[10 // v != 3].v)"] {
        assert_eq!(step_by_step(query, 1, false, steps), Ok(()), "{query}");
    }
}

#[test]
fn an_error_the_result_does_not_show_after_a_restart() {
    let steps: &[Rows_] = &[&[(0, 1, 0, 0, ONE)], &[(0, 2, 0, 2, ONE)]];
    let query = "count(group(a, by: {}).{x: any(value[10 // v != 3].(v = 1))})";
    assert_eq!(step_by_step(query, 1, false, steps), Ok(()));
    assert_eq!(step_by_step(query, 1, true, steps), Ok(()));
}

#[test]
fn the_first_error_beside_a_count_per_row() {
    let steps: &[Rows_] = &[
        &[(0, 1, 0, 2, ONE)],
        &[(0, 2, 0, 1, ONE), (0, 3, 0, 0, ONE)],
    ];
    let mut wrong = Vec::new();
    for query in [
        "group(a[(10 // v) > 1], by: {id}).{id, n: sum(value[count(xs) = 1].v)}",
        "{x: sum(a[count(xs) = 1][(10 // v) > 1].v), y: sort(a.d)}",
        "group(a[(10 // v) > 1], by: {id}).{id, n: count(value[count(xs) = 1])}",
        "group(a[(10 // v) > 1].{id, n: count(xs)}, by: {id}).{id, n: sum(value.n)}",
        "{x: count(a[count(xs) = 1][(10 // v) > 1]), y: a.id}",
    ] {
        for how in [(false, false), (true, false), (false, true), (true, true)] {
            if let Err(e) = stepped(query, 1, how, steps) {
                wrong.push(format!("{query} (load, whole) {how:?}: {e}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_filter_inside_a_group_and_equal_decimals() {
    // 1.0 of the partition 1, its row the second of its group, then 1 of the
    // partition 0, which is before it.
    let steps: &[Rows_] = &[
        &[(0, 0, 0, 7, (9, 0)), (1, 5, 0, 7, (10, 1))],
        &[(0, 6, 0, 7, ONE), (0, 7, 0, 8, ONE)],
    ];
    let took = step_by_step(
        "group(a, by: {v}).{v, m: max(value[id > 4].d)}",
        2,
        false,
        steps,
    );
    // `id > 4` is no equality, so it keeps an order and takes no columns.
    assert_eq!(took, Ok(()));
    let took = step_by_step(
        "group(a, by: {v}).{v, m: max(value[id != 0].d)}",
        2,
        false,
        steps,
    );
    assert_eq!(took, Ok(()));
}

#[test]
fn distinct_of_a_session() {
    let steps: &[Rows_] = &[
        &[(0, 1, 0, 1, ONE), (0, 2, 1, 1, ONE)],
        &[(0, 3, 2, 2, ONE)],
    ];
    for query in [
        "sessions(a, at: ts, gap: \"5 seconds\").{start, x: distinct(value.v)}",
        "sessions(a, at: ts, gap: \"5 seconds\").{start, x: union_all(value.v, value.id)}",
    ] {
        assert_eq!(step_by_step(query, 1, false, steps), Ok(()), "{query}");
    }
}

/// A row that makes the inner list of its group an error goes to another group,
/// which takes the place of the one that is gone.
#[test]
fn an_error_that_moves_to_another_group() {
    let kinds = [("u", SourceKind::Table)];
    let mut world = World::new(&kinds);
    let query = "flatten(group(u, by: {v}).(value[10 // id > 1].{id}))";
    let built = world.build(query).unwrap();
    let options = ViewOptions {
        whole: false,
        moves: None,
        every_node: false,
    };
    let mut view = View::new(&built.plan, built.root, &world.catalog, options).unwrap();
    let source = view.sources().next().unwrap().id;
    let mut result = Held::Value(Value::Null);
    let steps = [
        vec![RowChange::Insert(plain(0, 0, 2))],
        vec![RowChange::Update {
            before: Some(plain(0, 0, 2)),
            after: plain(0, 0, 1),
            unchanged: Vec::new(),
        }],
        vec![RowChange::Insert(plain(4, 0, 3))],
    ];
    for (step, rows) in steps.into_iter().enumerate() {
        for change in &rows {
            let (RowChange::Insert(row) | RowChange::Update { after: row, .. }) = change else {
                unreachable!()
            };
            let Value::Struct(fields) = row else {
                unreachable!()
            };
            world.holds[0]
                .rows
                .insert(Id::of_value(&fields[0]), row.clone());
        }
        let given = view
            .step(vec![(source, SourceChange::Table(TableChange::Rows(rows)))])
            .unwrap();
        if let Some(change) = &given.change {
            result = apply(&result, change).unwrap();
        }
        let single = world.single(&built);
        assert_eq!(
            given.error.is_some(),
            single.is_err(),
            "step {step}: single {single:?}"
        );
        if let Ok(single) = single {
            assert_eq!(result.to_value(), single, "step {step}");
        }
    }
}

/// What a view of `query` over two logs keeps after `steps` steps, and what
/// `explain` says of it.
fn kept_after(query: &str, steps: usize) -> (usize, Vec<Growth>) {
    let log = SourceKind::Log {
        parts: 1,
        late: 100_000,
    };
    let mut world = World::new(&[("a", log), ("b", log), ("s", SourceKind::Still)]);
    let built = world.build(query).unwrap();
    let options = ViewOptions {
        whole: false,
        moves: None,
        every_node: false,
    };
    let mut view = View::new(&built.plan, built.root, &world.catalog, options).unwrap();
    let sources: Vec<(SourceId, String)> =
        view.sources().map(|s| (s.id, s.name.to_string())).collect();
    let mut rng = Rng::new(5);
    world.starts(&mut rng);
    for step in 0..steps {
        let mut changes = Vec::new();
        for (id, name) in &sources {
            let hold = world.holds.iter_mut().find(|h| h.name == name).unwrap();
            if step == 0 {
                let none = TableChange::Append {
                    part: 0,
                    rows: Vec::new(),
                };
                changes.push((*id, SourceChange::Table(none)));
                if hold.kind == SourceKind::Still {
                    let first = Held::new(hold.now(), &hold.ty);
                    *changes.last_mut().unwrap() = (*id, SourceChange::Value(first));
                }
            }
            let change = hold.change(&mut rng, step as i64 * 10);
            changes.extend(change.into_iter().map(|change| (*id, change)));
        }
        view.step(changes).unwrap();
    }
    let entries = view.kept().iter().map(|(_, entries, _)| entries).sum();
    let growths = view
        .explain()
        .keeps
        .iter()
        .map(|h| h.growth.clone())
        .collect();
    (entries, growths)
}

/// A bound that is a field of its row never moves, so a filter by it keeps no
/// order of its elements: the entries are of the order of the rows, not of
/// their pairs.
#[test]
fn a_match_bounded_by_its_rows_time_keeps_no_pairs() {
    let query = "a.{o: id, t: ts, m: b[id = o and ts <= t].v}";
    let (few, _) = kept_after(query, 60);
    let (many, _) = kept_after(query, 240);
    assert!(many < 6 * few, "{few} then {many}");
}

#[test]
fn explain_says_what_is_kept() {
    // A match keeps the rows it looks in, which grow with them.
    let (_, growths) = kept_after("s.{o: id, n: count(a[id = o])}", 60);
    let grows = growths.iter().any(|g| !matches!(g, Growth::Bounded(_)));
    assert!(grows, "{growths:?}");
    // A filter by a number keeps nothing, and takes rows as columns.
    for query in ["a[v > 1]", "a[v <= 3].id"] {
        let (entries, growths) = kept_after(query, 60);
        assert_eq!((entries, growths.len()), (0, 0), "{query}: {growths:?}");
    }
}

/// With windows further apart than they are long, a row between two is in none,
/// and was not late.
#[test]
fn a_row_in_no_window_is_not_left_out() {
    let log = SourceKind::Log { parts: 1, late: 0 };
    let mut world = World::new(&[("a", log), ("s", SourceKind::Still)]);
    let query = r#"group(flatten(a.(windows(ts, "10 seconds", "1 minute").{w: it, v: v})), by: {w}).{w, n: count(value)}"#;
    let built = world.build(query).unwrap();
    let options = ViewOptions {
        whole: false,
        moves: None,
        every_node: false,
    };
    let view = View::new(&built.plan, built.root, &world.catalog, options).unwrap();
    let Finality::Watermark(until) = view.finality() else {
        panic!("rows that wait");
    };
    let mut closing = View::closing(&built.plan, built.root, &world.catalog, until).unwrap();
    let source = closing.sources().next().unwrap().id;
    for secs in [0, 30, 45, 65] {
        let rows = world.holds[0].append(vec![(0, plain(secs, secs, 1))]);
        let changes = rows.into_iter().map(|c| (source, SourceChange::Table(c)));
        closing
            .step(changes.collect(), Passed::Time(at(secs)))
            .unwrap();
    }
    assert_eq!(closing.late(), 0);
}

/// The groups of sessions stay while their closed rows leave, and a key stays
/// written as the first member there was had it: 7.0, then 7.
#[test]
fn sessions_of_a_key_written_in_two_ways() {
    let log = SourceKind::Log { parts: 1, late: 0 };
    let mut world = World::new(&[("a", log), ("s", SourceKind::Still)]);
    let query = r#"flatten(group(a, by: {d}).(sessions(value, at: ts, gap: "5 seconds").{d, start, n: count(value)}))"#;
    let built = world.build(query).unwrap();
    let options = ViewOptions {
        whole: false,
        moves: None,
        every_node: false,
    };
    let view = View::new(&built.plan, built.root, &world.catalog, options).unwrap();
    let Finality::Watermark(until) = view.finality() else {
        panic!("rows that wait");
    };
    let mut closing = View::closing(&built.plan, built.root, &world.catalog, until).unwrap();
    let source = closing.sources().next().unwrap().id;
    let mut given = Held::Value(Value::Null);
    let steps = [(1, 0), (2, 3), (4, 30), (6, 50)];
    for (step, &(id, secs)) in steps.iter().enumerate() {
        let rows = world.holds[0].append(vec![(0, plain(id, secs, 7))]);
        let changes = rows.into_iter().map(|c| (source, SourceChange::Table(c)));
        let passed = match step + 1 == steps.len() {
            true => Passed::Everything,
            false => Passed::Time(at(secs)),
        };
        if let Some(change) = closing.step(changes.collect(), passed).unwrap() {
            given = apply(&given, &change).unwrap();
        }
    }
    let single = world.single(&built).unwrap();
    let given = given.to_value();
    assert!(
        same(&given, &single),
        "{} but {}",
        shown(&given),
        shown(&single)
    );
}

/// A row that makes a group's list an error, over a value computed of each of
/// its elements.
#[test]
fn an_error_in_a_group_over_an_aggregate_of_each_element() {
    let steps: &[Rows_] = &[&[(0, 1, 0, 2, ONE)], &[(0, 0, 0, 2, ONE)]];
    let mut wrong = Vec::new();
    for query in [
        "group(a, by: {v}).{v, n: any(value[count(xs) = 1 and (10 // id) > 3].(count(xs) > 1))}",
        "group(a, by: {v}).{v, n: sum(value[count(xs) = 1 and (10 // id) > 3].(count(xs)))}",
        "group(group(a, by: {v}).{v, n: any(value[count(xs) = 1 and (10 // id) > 3].(count(xs) > 1))}, by: {}).{m: value.v}",
        // The same over a match, whose donors are kept by key.
        "group(a, by: {v}).{v, n: value[count(xs) = 1 and (10 // id) > 3].{o: id, m: a[id = o].v}}",
    ] {
        for how in [(false, false), (true, false), (false, true), (true, true)] {
            if let Err(e) = stepped(query, 1, how, steps) {
                wrong.push(format!("{query} (load, whole) {how:?}: {e}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
