//! Whether the work of keeping a query current grows with the change or with
//! the data: each query over 1k, 10k, 100k and 1M rows, the CPU time of a
//! change of one row and of 100, of the first step and of a single run, and
//! what the view keeps.
//!
//! `cargo run --release -p nql --example maintain_growth -- [case...]`, where
//! a case is a part of a name below; none: all of them. It prints markdown.

use std::time::Duration;

use nql::change::Key;
use nql::exec::Executor;
use nql::maintain::{Moves, SourceChange, View, ViewOptions};
use nql::optimize::{lifted_out, matches};
use nql::package::prelude::*;
use nql::package::testing::Tables;
use nql::package::{RowChange, TableChange};
use nql::plan::builder::Builder;
use nql::plan::catalog::SchemaCatalog;
use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;

const SIZES: [i64; 4] = [1_000, 10_000, 100_000, 1_000_000];
/// Changes of one row timed, unless they take longer than `BUDGET`.
const CHANGES: usize = 200;
const BATCH: usize = 100;
const BATCHES: usize = 5;
const BUDGET: Duration = Duration::from_secs(2);

/// The CPU time this thread has used: the machine is shared, and waiting for
/// a core is no part of the work.
fn cpu() -> Duration {
    #[repr(C)]
    struct Timespec {
        secs: i64,
        nanos: i64,
    }
    extern "C" {
        fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
    }
    const THREAD: i32 = 3;
    let mut time = Timespec { secs: 0, nanos: 0 };
    // SAFETY: `time` is the struct the call writes.
    let failed = unsafe { clock_gettime(THREAD, &mut time) };
    assert_eq!(failed, 0, "no thread clock");
    Duration::new(time.secs as u64, time.nanos as u32)
}

fn timed<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let start = cpu();
    let value = work();
    (value, cpu() - start)
}

/// One row's change.
enum Delta {
    /// Of a keyed table.
    Row(RowChange),
    /// A row at the end of a log, at this index.
    Append(i64, Value),
}

/// Makes the `i`th change of its kind.
type Make = Box<dyn Fn(i64) -> Delta>;

struct Case {
    catalog: SchemaCatalog,
    query: &'static str,
    /// The rows of each log, which the first step takes as a follow does;
    /// none: the sources are keyed tables, which say themselves how they move.
    logs: Logs,
    /// Each kind of change: its name, the source it is of and its changes.
    changes: Vec<(&'static str, &'static str, Make)>,
}

fn int(n: i64) -> Value {
    Value::Int(n)
}

fn text(t: impl Into<String>) -> Value {
    Value::Text(t.into().into())
}

fn row(values: Vec<Value>) -> Value {
    Value::Struct(values)
}

fn time(secs: i64) -> Value {
    Value::Timestamp(Timestamp {
        secs: 1_700_000_000 + secs,
        nanos: 0,
    })
}

fn ty(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}

fn shape(fields: &[(&str, &str)]) -> NqlType {
    let fields = fields.iter().map(|&(name, of)| field(name, ty(of)));
    NqlType::structure(fields.collect(), false)
}

/// The rows of logs, by their names.
type Logs = Vec<(&'static str, Vec<Value>)>;

/// A catalog of logs: lists that only grow.
fn logs(lists: Vec<(&'static str, NqlType, Vec<Value>)>) -> (SchemaCatalog, Logs) {
    let mut catalog = SchemaCatalog::new();
    let mut held = Vec::new();
    for (name, of, rows) in lists {
        catalog.register(name, list(of), Value::List(rows.clone()));
        held.push((name, rows));
    }
    (catalog, held)
}

/// Orders of an id, a total (the id), one of `keys` keys and a name.
fn order(id: i64, total: i64, key: i64) -> Value {
    row(vec![int(id), int(total), int(key), text(format!("n{id}"))])
}

fn orders(n: i64, keys: i64) -> SchemaCatalog {
    let of = shape(&[
        ("id", "int"),
        ("total", "int"),
        ("k", "int"),
        ("name", "text"),
    ]);
    let tables = Tables::new();
    let rows = (0..n).map(|id| order(id, id, id % keys)).collect();
    let mut catalog = SchemaCatalog::new();
    catalog.register_source("orders", tables.table("orders", of, &["id"], rows));
    catalog
}

/// Some order of `n`, another for each `i`.
fn some(i: i64, n: i64) -> i64 {
    i * 7919 % n
}

fn update(after: Value) -> Delta {
    Delta::Row(RowChange::Update {
        before: None,
        after,
        unchanged: Vec::new(),
    })
}

fn total_changes(n: i64, keys: i64) -> Make {
    Box::new(move |i| {
        let id = some(i, n);
        update(order(id, (i * 101 + 7) % n, id % keys))
    })
}

/// An order of a customer, and a customer.
fn purchase(id: i64, customer: i64, total: i64) -> Value {
    row(vec![int(id), int(customer), int(total)])
}

fn customer(id: i64, name: &str) -> Value {
    row(vec![int(id), text(name)])
}

/// `customers` customers with `n` orders, which they share evenly.
fn customers(n: i64, customers: i64) -> SchemaCatalog {
    let of_customer = record(
        "customer",
        vec![field("id", ty("int")), field("name", ty("text"))],
    );
    let of_order = record(
        "order",
        vec![
            field("id", ty("int")),
            field("customer_id", ty("int")),
            field("total", ty("int")),
        ],
    );
    let tables = Tables::new();
    let rows = (0..n)
        .map(|id| purchase(id, id % customers, id % 100))
        .collect();
    let orders = tables.table("orders", of_order.ty(), &["id"], rows);
    let rows = (0..customers)
        .map(|id| customer(id, &format!("customer {id}")))
        .collect();
    let source = tables.table("customers", of_customer.ty(), &["id"], rows);
    of_customer.relate(
        "orders",
        orders.ty.clone(),
        &orders,
        &[("id", "customer_id")],
    );
    let mut catalog = SchemaCatalog::new();
    catalog.register_source("customers", source);
    catalog
}

fn event(i: i64, gaps: bool) -> Value {
    // One a second, and with `gaps` a minute's pause after each 100.
    let at = if gaps { i + i / 100 * 60 } else { i };
    row(vec![time(at), int(i % 1000)])
}

fn events(n: i64, gaps: bool) -> (SchemaCatalog, Logs) {
    let of = shape(&[("ts", "timestamp"), ("v", "int")]);
    let rows = (0..n).map(|i| event(i, gaps)).collect();
    logs(vec![("events", of, rows)])
}

fn appended(n: i64, gaps: bool) -> Make {
    Box::new(move |i| Delta::Append(n + i, event(n + i, gaps)))
}

/// Events of 1000 users in turn, each user's one every 10 s, with a pause of
/// 100 s after every 10 of them.
fn user_event(i: i64) -> Value {
    let turn = i / 1000;
    let at = turn * 10 + turn / 10 * 100;
    row(vec![time(at), int(i % 1000)])
}

fn user_events(n: i64) -> (SchemaCatalog, Logs) {
    let of = shape(&[("ts", "timestamp"), ("user", "int")]);
    let rows = (0..n).map(user_event).collect();
    logs(vec![("events", of, rows)])
}

/// A row of one of two logs, one every 10 s, of three keys.
fn keyed_event(i: i64) -> Value {
    row(vec![int(i), time(10 * i), int(i % 3)])
}

fn payment(i: i64, orders: i64) -> Value {
    row(vec![int(i), int(some(i, orders)), int(i % 50)])
}

/// What a case is over `n` rows.
type Over = Box<dyn Fn(i64) -> Case>;

/// The cases, by name.
fn cases() -> Vec<(&'static str, Over)> {
    let keyed = |query, catalog, changes| Case {
        catalog,
        query,
        logs: Vec::new(),
        changes,
    };
    let log = |query, (catalog, logs), changes| Case {
        catalog,
        query,
        logs,
        changes,
    };
    let filter = "orders[total > 10].{id, double: total * 2}";
    let grouped = "group(orders, by: {k}).{k, n: count(value), t: sum(value.total)}";
    vec![
        (
            "filter, keyed",
            Box::new(move |n| {
                keyed(
                    filter,
                    orders(n, 100),
                    vec![("total changed", "orders", total_changes(n, 100))],
                )
            }),
        ),
        (
            "filter, log",
            Box::new(move |n| {
                let of = shape(&[("id", "int"), ("total", "int")]);
                let rows = (0..n).map(|i| row(vec![int(i), int(i)])).collect();
                let new: Make =
                    Box::new(move |i| Delta::Append(n + i, row(vec![int(n + i), int(i)])));
                log(
                    filter,
                    logs(vec![("orders", of, rows)]),
                    vec![("appended", "orders", new)],
                )
            }),
        ),
        (
            "nested customers",
            Box::new(move |n| {
                let of = n / 10;
                let new: Make = Box::new(move |i| {
                    Delta::Row(RowChange::Insert(purchase(n + i, some(i, of), 5)))
                });
                let moved: Make = Box::new(move |i| {
                    let id = some(i, n);
                    update(purchase(id, (id + 1 + i) % of, id % 100))
                });
                let renamed: Make =
                    Box::new(move |i| update(customer(some(i, of), &format!("new {i}"))));
                keyed(
                    "customers.{name, total: sum(orders.total), n: count(orders), orders: orders.{id, total}}",
                    customers(n, of),
                    vec![
                        ("order inserted", "orders", new),
                        ("order moved", "orders", moved),
                        ("customer renamed", "customers", renamed),
                    ],
                )
            }),
        ),
        (
            "one big document",
            Box::new(move |n| {
                let deep: Make = Box::new(move |i| update(purchase(some(i, n), 0, i % 90)));
                keyed(
                    "customers.{name, orders: orders.{id, total}}",
                    customers(n, 1),
                    vec![("one order's total", "orders", deep)],
                )
            }),
        ),
        (
            "group, 100 groups",
            Box::new(move |n| {
                keyed(
                    grouped,
                    orders(n, 100),
                    vec![("total changed", "orders", total_changes(n, 100))],
                )
            }),
        ),
        (
            "group, n/10 groups",
            Box::new(move |n| {
                let changes = total_changes(n, n / 10);
                keyed(
                    grouped,
                    orders(n, n / 10),
                    vec![("total changed", "orders", changes)],
                )
            }),
        ),
        (
            "top 10",
            Box::new(move |n| {
                let leaves: Make =
                    Box::new(move |i| update(order(n - 1 - i, -i, (n - 1 - i) % 100)));
                keyed(
                    "sort(orders, by: {t: desc(total)})[:10]",
                    orders(n, 100),
                    vec![("a top row leaves", "orders", leaves)],
                )
            }),
        ),
        (
            "max",
            Box::new(move |n| {
                let gone: Make = Box::new(move |i| {
                    let id = n - 1 - i;
                    Delta::Row(RowChange::Delete(order(id, id, id % 100)))
                });
                keyed(
                    "max(orders.total)",
                    orders(n, 100),
                    vec![("maximum deleted", "orders", gone)],
                )
            }),
        ),
        (
            "distinct",
            Box::new(move |n| {
                let new: Make = Box::new(move |i| {
                    let id = some(i, n);
                    update(order(id, id, i % 150))
                });
                keyed(
                    "distinct(orders.k)",
                    orders(n, 100),
                    vec![("key changed", "orders", new)],
                )
            }),
        ),
        (
            "share of total",
            Box::new(move |n| {
                keyed(
                    "orders.{id, share: total / sum(orders.total)}",
                    orders(n, 100),
                    vec![("total changed", "orders", total_changes(n, 100))],
                )
            }),
        ),
        (
            "per-minute window, log",
            Box::new(move |n| {
                log(
                    r#"group(events, by: {m: truncate(ts, "1 minute")}).{m, n: count(value), s: sum(value.v)}"#,
                    events(n, false),
                    vec![("event appended", "events", appended(n, false))],
                )
            }),
        ),
        (
            "join of two logs",
            Box::new(move |n| {
                let of_order = shape(&[("id", "int")]);
                let of_payment = shape(&[("pid", "int"), ("order_id", "int"), ("amount", "int")]);
                let orders = (0..n).map(|i| row(vec![int(i)])).collect();
                let payments = (0..n).map(|i| payment(i, n)).collect();
                let paid: Make = Box::new(move |i| Delta::Append(n + i, payment(n + i, n)));
                let ordered: Make = Box::new(move |i| Delta::Append(n + i, row(vec![int(n + i)])));
                log(
                    "orders.{id, paid: sum(payments[order_id = id].amount)}",
                    logs(vec![
                        ("orders", of_order, orders),
                        ("payments", of_payment, payments),
                    ]),
                    vec![
                        ("payment appended", "payments", paid),
                        ("order appended", "orders", ordered),
                    ],
                )
            }),
        ),
        (
            "join of two logs in a time, 3 keys",
            Box::new(move |n| {
                let of = shape(&[("id", "int"), ("ts", "timestamp"), ("k", "int")]);
                let rows: Vec<Value> = (0..n).map(keyed_event).collect();
                let new =
                    move || -> Make { Box::new(move |i| Delta::Append(n + i, keyed_event(n + i))) };
                log(
                    "orders.{id, t: ts, o: k, x: count(payments[k = o and ts < add_seconds(t, -60) and ts > add_seconds(t, -120)])}",
                    logs(vec![("orders", of.clone(), rows.clone()), ("payments", of, rows)]),
                    vec![("payment appended", "payments", new()), ("order appended", "orders", new())],
                )
            }),
        ),
        (
            "join() of a group's texts",
            Box::new(move |n| {
                let renamed: Make = Box::new(move |i| {
                    let id = some(i, n);
                    let changed = row(vec![int(id), int(id), int(id % 100), text(format!("m{i}"))]);
                    update(changed)
                });
                keyed(
                    r#"group(orders, by: {k}).{k, names: join(value.name, ",")}"#,
                    orders(n, 100),
                    vec![("name changed", "orders", renamed)],
                )
            }),
        ),
        (
            "sessions per user, log",
            Box::new(move |n| {
                let new: Make = Box::new(move |i| Delta::Append(n + i, user_event(n + i)));
                log(
                    r#"flatten(group(events, by: {user}).(sessions(value, at: ts, gap: "30 seconds").{user, start, n: count(value)}))"#,
                    user_events(n),
                    vec![("event appended", "events", new)],
                )
            }),
        ),
        (
            "sessions, log",
            Box::new(move |n| {
                log(
                    r#"sessions(events, at: ts, gap: "30 seconds").{start, n: count(value)}"#,
                    events(n, true),
                    vec![("event appended", "events", appended(n, true))],
                )
            }),
        ),
    ]
}

/// The change of a source that `count` changes make, from the `from`th on.
fn batch(make: &Make, from: i64, count: usize) -> SourceChange {
    let mut changed = Vec::new();
    let mut appended = Vec::new();
    for i in from..from + count as i64 {
        match make(i) {
            Delta::Row(change) => changed.push(change),
            Delta::Append(at, value) => appended.push((Key::index(at as usize), value)),
        }
    }
    SourceChange::Table(match appended.is_empty() {
        true => TableChange::Rows(changed),
        false => TableChange::Append {
            part: 0,
            rows: appended,
        },
    })
}

/// The times of one kind of change.
struct Timed {
    first: Duration,
    median: Duration,
    worst: Duration,
    batch: Duration,
}

struct Measured {
    changes: Vec<(&'static str, Timed)>,
    first_step: Duration,
    single_run: Duration,
    entries: usize,
    bytes: usize,
}

fn measure(case: Case) -> Measured {
    let Case {
        catalog,
        query,
        logs,
        changes,
    } = case;
    let ast = nql::syntax::parser::parse(query).expect("parses");
    let functions = nql::stdlib::function_catalog();
    let types = nql::stdlib::types::type_catalog();
    let built = Builder::new(&catalog, &functions, &types)
        .build(&ast)
        .expect("builds");

    // A single run, as a session does it: repeated work once, filters by
    // equality as matches.
    let lifted = lifted_out(&built.plan, built.root);
    let run = matches(&lifted.plan, lifted.root);
    let (result, single_run) = timed(|| Executor::new(&catalog).execute(&run.plan, run.root));
    drop(result.expect("runs"));

    let options = ViewOptions {
        whole: false,
        moves: (!logs.is_empty()).then_some(Moves::Grows),
        every_node: false,
    };
    let mut view = View::new(&built.plan, built.root, &catalog, options).expect("a view");
    let id = |view: &View, source: &str| {
        let found = view
            .sources()
            .find(|s| s.name == source || s.feed.is_some_and(|feed| feed.table == source));
        found.expect("a source").id
    };
    let ids: Vec<_> = changes
        .iter()
        .map(|&(_, source, _)| id(&view, source))
        .collect();
    let mut start = Vec::new();
    for (source, rows) in logs {
        let source = id(&view, source);
        let rows = rows.into_iter().enumerate();
        let rows = rows.map(|(at, row)| (Key::index(at), row)).collect();
        let none = SourceChange::Table(TableChange::Rows(Vec::new()));
        let held = SourceChange::Table(TableChange::Append { part: 0, rows });
        start.extend([(source, none), (source, held)]);
    }
    let (given, first_step) = timed(|| view.step(start).expect("the first step"));
    assert!(given.error.is_none(), "{query}: {:?}", given.error);
    drop(given);

    let mut measured = Vec::new();
    for ((name, _, make), source) in changes.into_iter().zip(ids) {
        let mut next = 0;
        let mut step = |view: &mut View, count: usize| {
            let change = batch(&make, next, count);
            next += count as i64;
            let (given, took) = timed(|| view.step(vec![(source, change)]).expect("a step"));
            assert!(given.error.is_none(), "{query}: {:?}", given.error);
            took
        };
        // The first change of a source can lay out what later ones look up.
        let first = step(&mut view, 1);
        let mut each = Vec::new();
        let mut spent = Duration::ZERO;
        while each.len() < CHANGES && (spent < BUDGET || each.len() < 5) {
            let took = step(&mut view, 1);
            spent += took;
            each.push(took);
        }
        let mut batches = Vec::new();
        let mut spent = Duration::ZERO;
        while batches.len() < BATCHES && (spent < BUDGET || batches.is_empty()) {
            let took = step(&mut view, BATCH);
            spent += took;
            batches.push(took);
        }
        each.sort_unstable();
        batches.sort_unstable();
        let timed = Timed {
            first,
            median: each[each.len() / 2],
            worst: each[each.len() - 1],
            batch: batches[batches.len() / 2],
        };
        measured.push((name, timed));
    }

    let kept = view.kept();
    Measured {
        changes: measured,
        first_step,
        single_run,
        entries: kept.iter().map(|(_, entries, _)| entries).sum(),
        bytes: kept.iter().map(|(_, _, bytes)| bytes).sum(),
    }
}

fn micros(time: Duration) -> String {
    let micros = time.as_secs_f64() * 1e6;
    match micros < 100.0 {
        true => format!("{micros:.1}"),
        false => format!("{micros:.0}"),
    }
}

fn millis(time: Duration) -> String {
    let millis = time.as_secs_f64() * 1e3;
    match millis < 10.0 {
        true => format!("{millis:.2}"),
        false => format!("{millis:.0}"),
    }
}

fn table(title: &str, rows: &[(String, Vec<String>)]) {
    println!("\n## {title}\n");
    println!("| case | 1k | 10k | 100k | 1M |");
    println!("|---|---|---|---|---|");
    for (name, cells) in rows {
        println!("| {name} | {} |", cells.join(" | "));
    }
}

fn main() {
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    let [mut median, mut batched, mut first, mut steps, mut memory] =
        std::array::from_fn(|_| Vec::<(String, Vec<String>)>::new());
    for (name, case) in cases() {
        if !wanted.is_empty() && !wanted.iter().any(|w| name.contains(w.as_str())) {
            continue;
        }
        let measured: Vec<Measured> = SIZES
            .iter()
            .map(|&n| {
                eprintln!("{name}, {n} rows");
                measure(case(n))
            })
            .collect();
        for (at, (change, _)) in measured[0].changes.iter().enumerate() {
            let name = format!("{name}: {change}");
            let cells = |cell: &dyn Fn(&Timed) -> String| {
                let cells = measured.iter().map(|m| cell(&m.changes[at].1));
                (name.clone(), cells.collect())
            };
            median.push(cells(&|t| {
                format!("{} / {}", micros(t.median), micros(t.worst))
            }));
            batched.push(cells(&|t| micros(t.batch)));
            first.push(cells(&|t| micros(t.first)));
        }
        let cells = |cell: &dyn Fn(&Measured) -> String| {
            (name.to_string(), measured.iter().map(cell).collect())
        };
        steps.push(cells(&|m| {
            format!("{} / {}", millis(m.first_step), millis(m.single_run))
        }));
        memory.push(cells(&|m| {
            format!("{} / {:.1}", m.entries, m.bytes as f64 / 1e6)
        }));
    }
    table("µs of one changed row, median / worst", &median);
    table("µs of one step of 100 changed rows", &batched);
    table("µs of the first change after the first step", &first);
    table("ms of the first step / of a single run", &steps);
    table("kept: entries / MB", &memory);
}
